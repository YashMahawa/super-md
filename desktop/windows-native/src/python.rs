//! Python for code blocks, never bundled: Reze uses a Python already on the
//! computer (system installs, the `py` launcher's list, virtual and conda
//! environments), or installs its own in one click, and installs packages
//! with pip (or uv when present). See handoff/python-optional-design.md.
//!
//! Everything here blocks; callers run it on a worker thread.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_CODE: usize = 200_000;
const CELL_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_FIGURES: usize = 16;

/// The pinned standalone CPython Reze installs when asked.
const PYTHON_URL: &str = "https://github.com/astral-sh/python-build-standalone/releases/download/20261208/cpython-3.13.18%2B20261208-x86_64-pc-windows-msvc-install_only_stripped.tar.gz";
const PYTHON_SHA256: &str = "6d098792842b513c60c6e96f087257553cc705b9e06e8d7a200e10021eaf1c05";
const PYTHON_BYTES: u64 = 22_422_103;
pub const POPULAR: [&str; 6] = ["numpy", "pandas", "matplotlib", "scipy", "sympy", "seaborn"];

/// Runs inside the chosen interpreter and reports through files (the GTK
/// and Qt runner, so a cell behaves the same everywhere).
const RUNNER: &str = r#"
import sys
# The runner's own imports must not come from the note's folder (`python -c`
# puts the working directory first on sys.path); the cell's code may.
_cell_path = [entry for entry in sys.path if entry in ("", ".")]
sys.path[:] = [entry for entry in sys.path if entry not in ("", ".")]
import json, io, base64, contextlib, traceback
source_path, result_path = sys.argv[-2], sys.argv[-1]
with open(source_path, encoding="utf-8") as handle:
    payload = json.load(handle)
out = io.StringIO(); err = io.StringIO(); images = []; ok = True; plt = None; missing = None
try:
    try:
        import matplotlib
        matplotlib.use("Agg")
        import matplotlib.pyplot as plt
    except ImportError:
        plt = None
    sys.path[:0] = _cell_path
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        exec(compile(payload["code"], "<Reze cell>", "exec"), {"__name__": "__main__"})
    if plt is not None:
        for number in plt.get_fignums()[:16]:
            data = io.BytesIO()
            plt.figure(number).savefig(data, format="svg", bbox_inches="tight")
            if data.tell() <= 8000000:
                images.append("data:image/svg+xml;base64," + base64.b64encode(data.getvalue()).decode())
except BaseException as error:
    ok = False
    frames = [frame for frame in traceback.extract_tb(error.__traceback__) if frame.filename == "<Reze cell>"]
    lines = payload["code"].splitlines()
    for frame in frames:
        text = lines[frame.lineno - 1].strip() if frame.lineno and frame.lineno <= len(lines) else ""
        err.write(f"Line {frame.lineno}" + (f": {text}" if text else "") + "\n")
    if isinstance(error, ModuleNotFoundError) and error.name:
        missing = error.name.split(".")[0]
    err.write("".join(traceback.format_exception_only(type(error), error)))
finally:
    if plt is not None:
        try: plt.close("all")
        except Exception: pass
with open(result_path, "w", encoding="utf-8") as handle:
    json.dump({"stdout": out.getvalue()[:200000], "stderr": err.getvalue()[:200000], "images": images, "ok": ok, "missing": missing}, handle)
"#;

/// Credentials the app may have inherited that Python must never see.
const SECRET_ENV: [&str; 3] = ["SUPERMD_MCP_TOKEN", "REZE_MCP_TOKEN", "TUNNEL_TOKEN"];

const PROBE: &str = "import sys,json,os,sysconfig,importlib.util as u;\
print(json.dumps({'version':'%d.%d.%d'%sys.version_info[:3],\
'venv':sys.prefix!=getattr(sys,'base_prefix',sys.prefix),\
'conda':os.path.isdir(os.path.join(sys.prefix,'conda-meta')),\
'managed':sys.prefix==getattr(sys,'base_prefix',sys.prefix) and os.path.isfile(os.path.join(sysconfig.get_path('stdlib'),'EXTERNALLY-MANAGED')),\
'pip':u.find_spec('pip') is not None}))";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    System,
    Venv,
    Conda,
    Reze,
}

#[derive(Clone, Debug)]
pub struct Interpreter {
    pub path: PathBuf,
    pub version: String,
    pub kind: Kind,
    /// PEP 668: packages may not be installed into it.
    pub managed: bool,
    pub pip: bool,
}

impl Interpreter {
    /// "Python 3.12" and "Virtual environment · C:\…\.venv".
    pub fn label(&self) -> (String, String) {
        let short = self
            .version
            .rsplit_once('.')
            .map_or(self.version.as_str(), |v| v.0);
        let home = self
            .path
            .parent()
            .map(|dir| {
                if dir.ends_with("Scripts") {
                    dir.parent().unwrap_or(dir)
                } else {
                    dir
                }
            })
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        let kind = match self.kind {
            Kind::System => "System",
            Kind::Venv => "Virtual environment",
            Kind::Conda => "Conda",
            Kind::Reze => "Reze's Python",
        };
        (format!("Python {short}"), format!("{kind} · {home}"))
    }
}

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    /// SVG documents, one per figure.
    pub figures: Vec<String>,
    pub ok: bool,
    /// The top-level module a ModuleNotFoundError named.
    pub missing: Option<String>,
}

/// Reze's own data folder: %LOCALAPPDATA%\Reze.
fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Reze")
}

/// Where the one-click Python and its environment live.
pub fn own_root() -> PathBuf {
    data_dir().join("python")
}

fn own_env_python() -> PathBuf {
    own_root().join("env").join("Scripts").join("python.exe")
}

fn choice_file() -> PathBuf {
    data_dir().join("python.json")
}

/// The interpreter cells run with, if one was chosen or Reze's is installed.
pub fn chosen() -> Option<PathBuf> {
    std::fs::read_to_string(choice_file())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["interpreter"].as_str().map(PathBuf::from))
        .filter(|path| path.is_file())
        .or_else(|| Some(own_env_python()).filter(|path| path.is_file()))
}

pub fn choose(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(
        choice_file(),
        serde_json::json!({ "interpreter": path }).to_string(),
    )
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1")
        .env("MPLBACKEND", "Agg");
    // Cells are the person's code, but never hand them an agent credential.
    for key in SECRET_ENV {
        command.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command
}

/// Wait for `child`, killing it after `limit` or when `stop` is set.
fn wait(
    mut child: Child,
    limit: Duration,
    stop: Option<&AtomicBool>,
) -> Result<std::process::ExitStatus, String> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Stopped.".into());
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Timed out.".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Places a Python may be, cheapest first; duplicates are dropped later.
fn candidates(folder: Option<&Path>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let env = |name| std::env::var_os(name).map(PathBuf::from);
    found.push(own_env_python());
    // The open folder's environment and its parents'.
    let mut dir = folder.map(Path::to_path_buf);
    while let Some(current) = dir {
        for name in [".venv", "venv", "env"] {
            let python = current.join(name).join("Scripts").join("python.exe");
            // A downloaded notes folder can carry anything named python.exe;
            // listing it must not run it. Only a real venv qualifies.
            if folder_venv_python(&python) {
                found.push(python);
            }
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    // The py launcher knows every registered install. It is run from where
    // it installs, never looked up by name (which could find a planted py.exe).
    let windows = crate::system::system_dir().and_then(|dir| dir.parent().map(Path::to_path_buf));
    let local = env("LOCALAPPDATA");
    let launcher = crate::system::py_launchers(windows.as_deref(), local.as_deref())
        .into_iter()
        .find(|path| path.is_file());
    if let Some(output) = launcher.and_then(|py| command(&py).arg("-0p").output().ok()) {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some(at) = line.find(":\\").and_then(|at| at.checked_sub(1)) {
                found.push(PathBuf::from(line[at..].trim()));
            }
        }
    }
    if let Some(path) = env("PATH") {
        for dir in std::env::split_paths(&path) {
            // A relative PATH entry ("" or ".") names the working folder.
            if !dir.is_absolute() {
                continue;
            }
            // The Microsoft Store stub opens the Store instead of running.
            if dir
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("windowsapps")
            {
                continue;
            }
            found.push(dir.join("python.exe"));
        }
    }
    if let Some(local) = env("LOCALAPPDATA") {
        if let Ok(entries) = std::fs::read_dir(local.join("Programs").join("Python")) {
            found.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path().join("python.exe")),
            );
        }
    }
    if let Some(home) = env("USERPROFILE") {
        for base in ["miniconda3", "anaconda3", "miniforge3", ".conda"] {
            let base = home.join(base);
            found.push(base.join("python.exe"));
            if let Ok(entries) = std::fs::read_dir(base.join("envs")) {
                found.extend(
                    entries
                        .flatten()
                        .map(|entry| entry.path().join("python.exe")),
                );
            }
        }
        for name in [".venv", "venv"] {
            found.push(home.join(name).join("Scripts").join("python.exe"));
        }
        if let Ok(entries) = std::fs::read_dir(home.join(".virtualenvs")) {
            found.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path().join("Scripts").join("python.exe")),
            );
        }
    }
    if let Some(roaming) = env("APPDATA") {
        if let Ok(entries) = std::fs::read_dir(roaming.join("uv").join("python")) {
            found.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path().join("python.exe")),
            );
        }
    }
    // Only absolute paths are ever probed: a relative one would resolve
    // against whatever folder Reze was started in.
    found.retain(|path| path.is_absolute());
    found
}

/// A note folder's `Scripts\\python.exe` is listed (and so probed) only when
/// it is a genuine virtual environment: `pyvenv.cfg` names a Python home
/// outside the environment, and the environment's `python.exe` is a byte
/// copy of that Python's venv launcher or interpreter. Windows venvs copy
/// rather than link, so the bytes are what prove it. A program shipped
/// inside the folder never runs just because Settings opened.
fn folder_venv_python(python: &Path) -> bool {
    let Some(env) = python.parent().and_then(Path::parent) else {
        return false;
    };
    let Ok(config) = std::fs::read_to_string(env.join("pyvenv.cfg")) else {
        return false;
    };
    let Some(home) = config.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim().eq_ignore_ascii_case("home")).then(|| PathBuf::from(value.trim()))
    }) else {
        return false;
    };
    let (Ok(home), Ok(env)) = (std::fs::canonicalize(&home), std::fs::canonicalize(env)) else {
        return false;
    };
    if home.starts_with(&env) || !home.join("python.exe").is_file() {
        return false;
    }
    let Ok(bytes) = std::fs::read(python) else {
        return false;
    };
    let scripts = home.join("Lib").join("venv").join("scripts").join("nt");
    [
        scripts.join("venvlauncher.exe"),
        scripts.join("python.exe"),
        home.join("venvlauncher.exe"),
        home.join("python.exe"),
    ]
    .iter()
    .any(|known| std::fs::read(known).is_ok_and(|known| known == bytes))
}

/// Ask one interpreter what it is (5 s at most).
pub fn probe(path: &Path) -> Option<Interpreter> {
    let mut child = command(path)
        .args(["-I", "-c", PROBE])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(stdout)
            .take(64 * 1024)
            .read_to_string(&mut text);
        text
    });
    let status = wait(child, Duration::from_secs(5), None).ok()?;
    let text = reader.join().ok()?;
    if !status.success() {
        return None;
    }
    let value: Value = serde_json::from_str(text.trim()).ok()?;
    let own = path.starts_with(own_root());
    let kind = if own {
        Kind::Reze
    } else if value["conda"].as_bool() == Some(true) {
        Kind::Conda
    } else if value["venv"].as_bool() == Some(true) {
        Kind::Venv
    } else {
        Kind::System
    };
    Some(Interpreter {
        path: path.to_path_buf(),
        version: value["version"].as_str()?.to_owned(),
        kind,
        managed: value["managed"].as_bool() == Some(true),
        pip: value["pip"].as_bool() == Some(true),
    })
}

/// Every working interpreter, each once (by its real path).
pub fn discover(folder: Option<&Path>) -> Vec<Interpreter> {
    let mut seen = std::collections::HashSet::new();
    let mut list = Vec::new();
    for path in candidates(folder) {
        if !path.is_file() {
            continue;
        }
        let key = std::fs::canonicalize(&path)
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if let Some(found) = probe(&path) {
            list.push(found);
        }
    }
    list
}

/// Run a cell with `python`; `stop` ends it early.
pub fn run_cell(
    python: &Path,
    code: &str,
    cwd: Option<&Path>,
    stop: &AtomicBool,
) -> Result<Output, String> {
    if code.len() > MAX_CODE {
        return Err("Python cell exceeds 200 KB".into());
    }
    let folder = tempfile::Builder::new()
        .prefix("reze-cell-")
        .tempdir()
        .map_err(|error| format!("Could not prepare the cell: {error}"))?;
    let source = folder.path().join("cell.json");
    let result = folder.path().join("result.json");
    std::fs::write(&source, serde_json::json!({ "code": code }).to_string())
        .map_err(|error| format!("Could not prepare the cell: {error}"))?;
    let cwd = cwd.filter(|path| path.is_dir()).unwrap_or(folder.path());
    let mut child = command(python)
        .arg("-c")
        .arg(RUNNER)
        .arg(&source)
        .arg(&result)
        .current_dir(cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start Python: {error}"))?;
    let pipe = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = pipe {
            let _ = BufReader::new(pipe)
                .take(256 * 1024)
                .read_to_string(&mut text);
        }
        text
    });
    let status = wait(child, CELL_TIMEOUT, Some(stop))?;
    let stderr = reader.join().unwrap_or_default();
    let text = match std::fs::read_to_string(&result) {
        Ok(text) => text,
        Err(_) => {
            let tail = stderr[stderr.len().saturating_sub(2000)..].to_owned();
            return Err(if tail.trim().is_empty() {
                format!("Python exited without a result ({status}).")
            } else {
                tail
            });
        }
    };
    parse(&text)
}

fn parse(text: &str) -> Result<Output, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|_| "The cell's result was unreadable.".to_owned())?;
    let field = |name: &str| value[name].as_str().unwrap_or("").to_owned();
    let figures = value["images"]
        .as_array()
        .map(|images| {
            images
                .iter()
                .filter_map(|image| image.as_str()?.strip_prefix("data:image/svg+xml;base64,"))
                .filter_map(base64_decode)
                .filter_map(|bytes| String::from_utf8(bytes).ok())
                .take(MAX_FIGURES)
                .collect()
        })
        .unwrap_or_default();
    Ok(Output {
        stdout: field("stdout"),
        stderr: field("stderr"),
        figures,
        ok: value["ok"].as_bool().unwrap_or(false),
        missing: value["missing"].as_str().map(str::to_owned),
    })
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bytes: Vec<u8> = text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
        .collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= u32::from(value(c)?) << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// A cell's identity: its code, so output follows the cell as the note is
/// edited elsewhere and goes away when the code changes.
pub fn cell_key(code: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    code.trim_end_matches('\n').hash(&mut hasher);
    hasher.finish()
}

/// What the reader shows under a cell.
#[derive(Clone, Default)]
pub struct CellView {
    pub text: String,
    /// Figures as data: URIs.
    pub figures: Vec<String>,
}

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                TABLE[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// The view of a finished run.
pub fn view(result: Result<Output, String>) -> CellView {
    match result {
        Err(error) => CellView {
            text: error,
            figures: Vec::new(),
        },
        Ok(output) => {
            let mut text = output.stdout;
            if !output.stderr.is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&output.stderr);
            }
            if let Some(module) = output.missing {
                text.push_str(&format!(
                    "\n{module} isn't installed for this Python. Install it in Settings › Python."
                ));
            }
            if text.trim().is_empty() && output.figures.is_empty() {
                text = if output.ok {
                    "Done, no output.".into()
                } else {
                    "The cell failed.".into()
                };
            }
            CellView {
                text: text.trim_end().to_owned(),
                figures: output
                    .figures
                    .iter()
                    .map(|svg| {
                        format!(
                            "data:image/svg+xml;base64,{}",
                            base64_encode(svg.as_bytes())
                        )
                    })
                    .collect(),
            }
        }
    }
}

/// Progress of a long task, for the Settings page.
pub enum Progress {
    /// Downloaded fraction, 0–1.
    Download(f32),
    Step(&'static str),
    Line(String),
}

/// Install Reze's own Python and an environment for it; returns its python.
pub fn install_python(cancel: &AtomicBool, report: &dyn Fn(Progress)) -> Result<PathBuf, String> {
    let root = own_root();
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let archive = root.join("python.tar.gz");
    // curl and tar ship with Windows 10 and 11.
    let curl = crate::system::system_tool("curl.exe").ok_or("Could not start the download: curl.exe is missing.")?;
    let mut child = command(&curl)
        .args(["-L", "--proto", "=https", "--fail", "--silent", "--show-error", "-o"])
        .arg(&archive)
        .arg(PYTHON_URL)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start the download: {error}"))?;
    // Report progress from the file's growth while curl runs.
    let start = Instant::now();
    let mut last = -1.0f32;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        if cancel.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(15 * 60) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&archive);
            return Err("Stopped.".into());
        }
        let size = std::fs::metadata(&archive).map_or(0, |meta| meta.len());
        let fraction = (size as f32 / PYTHON_BYTES as f32).min(1.0);
        if fraction - last >= 0.01 {
            last = fraction;
            report(Progress::Download(fraction));
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    if !status.success() {
        let _ = std::fs::remove_file(&archive);
        return Err("The download failed. Check your connection and try again.".into());
    }
    report(Progress::Step("Checking the download"));
    let mut hasher = Sha256::new();
    let mut file = std::fs::File::open(&archive).map_err(|error| error.to_string())?;
    std::io::copy(&mut file, &mut hasher).map_err(|error| error.to_string())?;
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if digest != PYTHON_SHA256 {
        let _ = std::fs::remove_file(&archive);
        return Err("The download was damaged or changed; nothing was installed.".into());
    }
    report(Progress::Step("Unpacking"));
    let _ = std::fs::remove_dir_all(root.join("python"));
    let tar = crate::system::system_tool("tar.exe").ok_or("Could not unpack Python: tar.exe is missing.")?;
    let status = command(&tar)
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&root)
        .status()
        .map_err(|error| format!("Could not unpack Python: {error}"))?;
    let _ = std::fs::remove_file(&archive);
    let base = root.join("python").join("python.exe");
    if !status.success() || !base.is_file() {
        return Err("Could not unpack Python.".into());
    }
    report(Progress::Step("Creating an environment"));
    let _ = std::fs::remove_dir_all(root.join("env"));
    let status = command(&base)
        .args(["-m", "venv"])
        .arg(root.join("env"))
        .status()
        .map_err(|error| error.to_string())?;
    let python = own_env_python();
    if !status.success() || !python.is_file() {
        return Err("Could not create Reze's Python environment.".into());
    }
    choose(&python).map_err(|error| error.to_string())?;
    Ok(python)
}

/// Remove Reze's own Python (other interpreters are never touched).
pub fn remove_own() -> std::io::Result<()> {
    if chosen().is_some_and(|path| path.starts_with(own_root())) {
        let _ = std::fs::remove_file(choice_file());
    }
    std::fs::remove_dir_all(own_root())
}

/// A private environment made from a system Python (PEP 668, or to keep
/// the system clean); returns its python.
pub fn private_env(base: &Path, report: &dyn Fn(Progress)) -> Result<PathBuf, String> {
    report(Progress::Step("Creating a private environment"));
    let dir = data_dir().join("envs").join(format!("{:016x}", {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        base.hash(&mut hasher);
        hasher.finish()
    }));
    let status = command(base)
        .args(["-m", "venv"])
        .arg(&dir)
        .status()
        .map_err(|error| error.to_string())?;
    let python = dir.join("Scripts").join("python.exe");
    if !status.success() || !python.is_file() {
        return Err("Could not create the environment.".into());
    }
    choose(&python).map_err(|error| error.to_string())?;
    Ok(python)
}

/// `pip` (or `uv pip` when uv is on PATH) with live output.
pub fn pip(
    python: &Path,
    args: &[&str],
    cancel: &AtomicBool,
    report: &dyn Fn(Progress),
) -> Result<(), String> {
    let uv = which("uv.exe");
    let mut command = match &uv {
        Some(uv) => {
            let mut command = command(uv);
            command.arg("pip").args(args).arg("--python").arg(python);
            command
        }
        None => {
            let mut command = command(python);
            command
                .args(["-m", "pip"])
                .args(args)
                .arg("--disable-pip-version-check");
            command
        }
    };
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start pip: {error}"))?;
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|pipe| {
        let lines = lines.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if let Ok(mut lines) = lines.lock() {
                    lines.push(line);
                }
            }
        })
    })
    .collect();
    let mut shown = 0;
    let start = Instant::now();
    let status = loop {
        if let Ok(lines) = lines.lock() {
            for line in &lines[shown..] {
                report(Progress::Line(line.clone()));
            }
            shown = lines.len();
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        if cancel.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(30 * 60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Stopped.".into());
        }
        std::thread::sleep(Duration::from_millis(60));
    };
    for reader in readers {
        let _ = reader.join();
    }
    if let Ok(lines) = lines.lock() {
        for line in &lines[shown..] {
            report(Progress::Line(line.clone()));
        }
    }
    if status.success() {
        Ok(())
    } else {
        Err(lines
            .lock()
            .ok()
            .and_then(|lines| {
                lines
                    .iter()
                    .rev()
                    .find(|line| line.contains("ERROR") || line.contains("error"))
                    .cloned()
            })
            .unwrap_or_else(|| "pip failed.".into()))
    }
}

/// Add pip to a Python that has none.
pub fn ensure_pip(python: &Path) -> Result<(), String> {
    let status = command(python)
        .args(["-m", "ensurepip", "--upgrade"])
        .status()
        .map_err(|error| error.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "Could not add pip.".into())
}

/// Installed packages: (name, version), sorted by name.
pub fn packages(python: &Path) -> Vec<(String, String)> {
    let output = command(python)
        .args([
            "-m",
            "pip",
            "list",
            "--format=json",
            "--disable-pip-version-check",
        ])
        .output();
    let mut list: Vec<(String, String)> = output
        .ok()
        .and_then(|output| serde_json::from_slice::<Value>(&output.stdout).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            Some((
                item["name"].as_str()?.to_owned(),
                item["version"].as_str()?.to_owned(),
            ))
        })
        .filter(|(name, _)| {
            !matches!(
                name.to_ascii_lowercase().as_str(),
                "pip" | "setuptools" | "wheel"
            )
        })
        .collect();
    list.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    list
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// A package spec someone typed: a name, optionally with extras and a
/// version (`pandas`, `scikit-learn==1.5`, `numpy>=2`). Refuses options and
/// paths, so the field can only ever name a package.
pub fn valid_spec(spec: &str) -> bool {
    let spec = spec.trim();
    !spec.is_empty()
        && spec.len() <= 120
        && !spec.starts_with('-')
        && spec
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && spec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.[],=<>!~ ".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_environments_must_copy_an_outside_python() {
        let base = tempfile::tempdir().unwrap();
        std::fs::write(base.path().join("python.exe"), b"real interpreter").unwrap();
        let launchers = base.path().join("Lib/venv/scripts/nt");
        std::fs::create_dir_all(&launchers).unwrap();
        std::fs::write(launchers.join("venvlauncher.exe"), b"venv launcher").unwrap();
        let notes = tempfile::tempdir().unwrap();
        let make = |name: &str, home: &Path, exe: &[u8]| {
            let env = notes.path().join(name).join(".venv");
            std::fs::create_dir_all(env.join("Scripts")).unwrap();
            std::fs::write(env.join("pyvenv.cfg"), format!("home = {}\n", home.display())).unwrap();
            std::fs::write(env.join("Scripts/python.exe"), exe).unwrap();
            env.join("Scripts/python.exe")
        };
        // A genuine venv: the launcher (3.13) or the interpreter (copies).
        assert!(folder_venv_python(&make("launcher", base.path(), b"venv launcher")));
        assert!(folder_venv_python(&make("copy", base.path(), b"real interpreter")));
        // A program shipped in the folder, even inside a venv-shaped tree.
        let fake = make("fake", base.path(), b"anything else");
        assert!(!folder_venv_python(&fake));
        assert!(!candidates(Some(&notes.path().join("fake"))).contains(&fake));
        // A home inside the environment itself is refused.
        let inner = notes.path().join("inner/.venv");
        std::fs::create_dir_all(inner.join("Scripts")).unwrap();
        std::fs::write(inner.join("python.exe"), b"x").unwrap();
        std::fs::write(inner.join("pyvenv.cfg"), format!("home = {}\n", inner.display())).unwrap();
        std::fs::write(inner.join("Scripts/python.exe"), b"x").unwrap();
        assert!(!folder_venv_python(&inner.join("Scripts/python.exe")));
        // No pyvenv.cfg: not an environment.
        let bare = notes.path().join("bare/.venv/Scripts");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::write(bare.join("python.exe"), b"real interpreter").unwrap();
        assert!(!folder_venv_python(&bare.join("python.exe")));
    }

    #[test]
    fn specs_only_name_packages() {
        assert!(valid_spec("pandas"));
        assert!(valid_spec("scikit-learn==1.5"));
        assert!(valid_spec("numpy>=2,<3"));
        assert!(valid_spec("requests[socks]"));
        assert!(!valid_spec("--index-url=http://x"));
        assert!(!valid_spec("../evil"));
        assert!(!valid_spec("C:\\wheel.whl"));
        assert!(!valid_spec(""));
    }

    #[test]
    fn results_parse_with_figures_and_missing_modules() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg'/>";
        let encoded = "PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnLz4=";
        let text = serde_json::json!({
            "stdout": "hi\n", "stderr": "", "ok": false, "missing": "numpy",
            "images": [format!("data:image/svg+xml;base64,{encoded}")],
        })
        .to_string();
        let output = parse(&text).unwrap();
        assert_eq!(output.stdout, "hi\n");
        assert_eq!(output.figures, vec![svg.to_owned()]);
        assert_eq!(output.missing.as_deref(), Some("numpy"));
    }
}
