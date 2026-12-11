//! Python for code blocks, never bundled, as GTK's `python_env.rs` and
//! `python_cell.rs` with the Mac's places: Reze uses a Python already on
//! the Mac (Homebrew, python.org, Xcode's, virtual, conda, pyenv and uv
//! environments), or installs its own in one click, and installs packages
//! with pip (or uv when present). Cells run GTK's runner script, so a cell
//! behaves the same in every edition. See handoff/python-optional-design.md.
//!
//! Local Python is trusted user code, not a sandbox, but it never gets an
//! agent credential, the runner never imports from the note's folder, and a
//! notes folder's `.venv` is only run when it is a real virtual environment.
//!
//! Everything here blocks; callers run it on a worker thread.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The pinned standalone CPython Reze installs when asked (the release and
/// version the GTK and Windows apps pin; checksums from its SHA256SUMS).
const RELEASE: &str = "https://github.com/astral-sh/python-build-standalone/releases/download/20261208/cpython-3.13.18%2B20261208-";
const BUILDS: [(&str, &str, u64); 2] = [
    ("aarch64-apple-darwin", "84822e190b61355cb221ae0f376a29e386f0017e908876914c6bc0a15886b45a", 22_533_496),
    ("x86_64-apple-darwin", "6680a3d717b40d522eb4b5bc3ee564b12d78e1b9dfb4a04630d8f158640aa1d0", 22_007_255),
];
pub const POPULAR: [&str; 6] = ["numpy", "pandas", "matplotlib", "scipy", "sympy", "seaborn"];

const MAX_CODE: usize = 200_000;
const TIMEOUT: Duration = Duration::from_secs(90);
const MAX_FIGURES: usize = 16;

/// Credentials the app may have inherited that Python must never see.
pub const SECRET_ENV: [&str; 3] = ["SUPERMD_MCP_TOKEN", "REZE_MCP_TOKEN", "TUNNEL_TOKEN"];

/// Runs inside the chosen interpreter and reports through files: GTK's
/// (and Windows') runner, unchanged.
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

const PROBE: &str = "import sys,json,os,sysconfig,importlib.util as u;\
print(json.dumps({'version':'%d.%d.%d'%sys.version_info[:3],\
'venv':sys.prefix!=getattr(sys,'base_prefix',sys.prefix),\
'conda':os.path.isdir(os.path.join(sys.prefix,'conda-meta')),\
'managed':sys.prefix==getattr(sys,'base_prefix',sys.prefix) and os.path.isfile(os.path.join(sysconfig.get_path('stdlib'),'EXTERNALLY-MANAGED')),\
'pip':u.find_spec('pip') is not None}))";

/// The canonical copy (handoff/python-optional-design.md §5).
pub const NOT_SET_UP: &str = "Python isn't set up yet.";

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
    /// "Python 3.12" and the kind and home ("Virtual environment · ~/notes/.venv").
    pub fn label(&self) -> (String, String) {
        let short = self.version.rsplit_once('.').map_or(self.version.as_str(), |v| v.0);
        let dir = self.path.parent().map(|dir| if dir.ends_with("bin") { dir.parent().unwrap_or(dir) } else { dir });
        let home = dir.map(tilde).unwrap_or_default();
        let kind = match self.kind {
            Kind::System => "System",
            Kind::Venv => "Virtual environment",
            Kind::Conda => "Conda",
            Kind::Reze => "Reze's Python",
        };
        (format!("Python {short}"), format!("{kind} · {home}"))
    }
}

/// `dir` with the home folder as `~`.
fn tilde(dir: &Path) -> String {
    let home = home();
    match dir.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Reze's own data folder (~/Library/Application Support/reze; the probe's
/// own settings folder under `REZE_CONFIG_DIR`).
fn data_dir() -> PathBuf {
    crate::theme::config_dir().unwrap_or_else(|| home().join("Library/Application Support/reze"))
}

/// Where the one-click Python and its environment live.
pub fn own_root() -> PathBuf {
    data_dir().join("python")
}

pub fn own_installed() -> bool {
    own_env_python().is_file()
}

fn own_env_python() -> PathBuf {
    own_root().join("env/bin/python3")
}

/// The build for this Mac: (target, sha256, size in bytes).
fn build() -> Option<(&'static str, &'static str, u64)> {
    let arch = std::env::consts::ARCH;
    BUILDS.iter().copied().find(|(target, _, _)| target.starts_with(arch))
}

/// A Python process with nothing inherited that could steer it (Python
/// paths, startup files) or that it must not see (agent tokens).
fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    for key in ["PYTHONHOME", "PYTHONPATH", "PYTHONSTARTUP", "PYTHONINSPECT"] {
        command.env_remove(key);
    }
    // Cells are the person's code, but never hand them an agent credential.
    for key in SECRET_ENV {
        command.env_remove(key);
    }
    command.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1").env("MPLBACKEND", "Agg");
    command
}

/// Wait for `child`, killing it after `limit` or when `stop` is set.
fn wait(mut child: Child, limit: Duration, stop: Option<&AtomicBool>) -> Result<std::process::ExitStatus, String> {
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
            return Err("Python cell stopped.".to_owned());
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Timed out.".to_owned());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::fs::read_dir(dir).map(|entries| entries.flatten().map(|entry| entry.path()).collect()).unwrap_or_default();
    list.sort();
    list
}

/// `/usr/bin/python3` is a stub until Xcode or its Command Line Tools are
/// installed, and running the stub asks to install them: it is only listed
/// when the Python it starts is there.
fn system_stub_ready() -> bool {
    let developer = [
        PathBuf::from("/Library/Developer/CommandLineTools"),
        PathBuf::from("/Applications/Xcode.app/Contents/Developer"),
    ];
    developer.iter().any(|dir| dir.join("usr/bin/python3").is_file())
}

/// Folders that hold Pythons on a Mac besides PATH: a Finder-launched app
/// gets only /usr/bin:/bin:/usr/sbin:/sbin.
fn mac_dirs() -> Vec<PathBuf> {
    let home = home();
    let mut dirs = vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), home.join(".local/bin")];
    for version in children(Path::new("/Library/Frameworks/Python.framework/Versions")) {
        if version.file_name().is_some_and(|name| name != "Current") {
            dirs.push(version.join("bin"));
        }
    }
    dirs
}

fn python_name(name: &str) -> bool {
    name == "python3" || name.strip_prefix("python3.").is_some_and(|minor| !minor.is_empty() && minor.chars().all(|c| c.is_ascii_digit()))
}

/// Places a Python may be, cheapest first; duplicates are dropped later.
fn candidates(folder: Option<&Path>) -> Vec<PathBuf> {
    let home = home();
    let mut found = vec![own_env_python()];
    // The open folder's environment and its parents' up to home.
    let mut dir = folder.map(Path::to_path_buf);
    while let Some(current) = dir {
        for name in [".venv", "venv"] {
            let python = current.join(name).join("bin/python3");
            // A downloaded notes folder can carry anything named python3;
            // listing it must not run it. Only a real venv qualifies.
            if folder_venv_python(&python) {
                found.push(python);
            }
        }
        if current == home {
            break;
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    let path = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).unwrap_or_default();
    let mut seen_dirs = std::collections::HashSet::new();
    for dir in path.into_iter().chain(mac_dirs()) {
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        if !seen_dirs.insert(dir.clone()) {
            continue;
        }
        for python in children(&dir) {
            let name = python.file_name().and_then(|name| name.to_str()).unwrap_or_default();
            if !python_name(name) {
                continue;
            }
            if dir == Path::new("/usr/bin") && !system_stub_ready() {
                continue;
            }
            found.push(python);
        }
    }
    for name in [".venv", "venv"] {
        found.push(home.join(name).join("bin/python3"));
    }
    for env in children(&home.join(".virtualenvs")) {
        found.push(env.join("bin/python3"));
    }
    for version in children(&home.join(".pyenv/versions")) {
        found.push(version.join("bin/python3"));
    }
    let conda = ["miniconda3", "anaconda3", "miniforge3", "mambaforge", ".conda"].map(|base| home.join(base));
    for base in conda.into_iter().chain(["/opt/miniconda3", "/opt/anaconda3", "/opt/homebrew/Caskroom/miniforge/base"].map(PathBuf::from)) {
        found.push(base.join("bin/python3"));
        for env in children(&base.join("envs")) {
            found.push(env.join("bin/python3"));
        }
    }
    for version in children(&home.join(".local/share/uv/python")) {
        found.push(version.join("bin/python3"));
    }
    for env in children(&data_dir().join("envs")) {
        found.push(env.join("bin/python3"));
    }
    found
}

/// A note folder's `.venv/bin/python3` is listed (and so probed) only when it
/// is a genuine virtual environment: `pyvenv.cfg` beside `bin/`, and the
/// interpreter a link to a Python outside that environment. A program
/// shipped inside the folder never runs just because Settings opened.
fn folder_venv_python(python: &Path) -> bool {
    let Some(env) = python.parent().and_then(Path::parent) else { return false };
    if !env.join("pyvenv.cfg").is_file() || !python.is_symlink() {
        return false;
    }
    let (Ok(target), Ok(env)) = (std::fs::canonicalize(python), std::fs::canonicalize(env)) else {
        return false;
    };
    target.is_file() && !target.starts_with(&env)
}

/// Ask one interpreter what it is (5 s at most).
pub fn probe(path: &Path) -> Option<Interpreter> {
    let mut child = command(path).args(["-I", "-c", PROBE]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(stdout).take(64 * 1024).read_to_string(&mut text);
        text
    });
    let status = wait(child, Duration::from_secs(5), None).ok()?;
    let text = reader.join().ok()?;
    if !status.success() {
        return None;
    }
    let value: Value = serde_json::from_str(text.trim()).ok()?;
    let kind = if path.starts_with(own_root()) || path.starts_with(data_dir().join("envs")) {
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

/// Every working interpreter, each once (by its real path; a venv's
/// python links to its base, so venvs are told apart by their folder).
pub fn discover(folder: Option<&Path>) -> Vec<Interpreter> {
    // For the probe: a Mac with no Python, to show Settings' first-run copy.
    if std::env::var_os("REZE_PROBE_NO_PYTHON").is_some() {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut list = Vec::new();
    // The saved choice too (a venv picked with Choose another Python…),
    // so it is listed and ticked after a restart rather than its base.
    let chosen = chosen().and_then(|path| resolve(&path));
    for path in candidates(folder).into_iter().chain(chosen) {
        if !path.is_file() {
            continue;
        }
        let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let prefix = path.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
        let venv = prefix.join("pyvenv.cfg").is_file();
        let key = if venv { prefix } else { real };
        if !seen.insert(key) {
            continue;
        }
        if let Some(found) = probe(&path) {
            list.push(found);
        }
    }
    list
}

/// The interpreter chosen in Settings › Python, if any.
pub fn chosen() -> Option<PathBuf> {
    crate::theme::load()
        .get("pythonInterpreter")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub fn set_chosen(path: Option<&Path>) {
    let value = path.map_or(Value::Null, |path| Value::String(path.to_string_lossy().into_owned()));
    if let Err(error) = crate::theme::save("pythonInterpreter", value) {
        eprintln!("Could not save the Python choice: {error}");
    }
}

/// The interpreter cells run with: the chosen one, else Reze's own when
/// installed, else the first `python3` found on PATH or the Mac's usual
/// folders (never Xcode's stub when it would only ask to install itself).
pub fn interpreter() -> Option<PathBuf> {
    if let Some(chosen) = chosen() {
        return Some(chosen);
    }
    if own_installed() {
        return Some(own_env_python());
    }
    let path = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).unwrap_or_default();
    path.into_iter()
        .chain(mac_dirs())
        .filter(|dir| dir != Path::new("/usr/bin") || system_stub_ready())
        .map(|dir| dir.join("python3"))
        .find(|python| python.is_file())
}

/// What a cell printed and drew.
#[derive(Clone, Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    /// SVG documents, one per figure.
    pub figures: Vec<String>,
    pub ok: bool,
    /// The top-level module a ModuleNotFoundError named.
    pub missing: Option<String>,
}

/// A scratch folder for one run, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Self> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (std::process::id(), Instant::now(), std::thread::current().id()).hash(&mut hasher);
        let dir = std::env::temp_dir().join(format!("reze-cell-{:016x}", hasher.finish()));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run `code` with `python` in `cwd` (the note's folder, else a scratch
/// folder) until it ends, 90 s pass or `stop` is set.
pub fn run(python: Option<&Path>, code: &str, cwd: Option<&Path>, stop: &AtomicBool) -> Result<Output, String> {
    if code.len() > MAX_CODE {
        return Err("Python cell exceeds 200 KB".to_owned());
    }
    let Some(python) = python else { return Err(NOT_SET_UP.to_owned()) };
    let scratch = Scratch::new().map_err(|error| format!("Could not prepare the cell: {error}"))?;
    let (source, result) = (scratch.0.join("cell.json"), scratch.0.join("result.json"));
    std::fs::write(&source, serde_json::json!({ "code": code }).to_string()).map_err(|error| format!("Could not prepare the cell: {error}"))?;
    let cwd = cwd.filter(|path| path.is_dir()).unwrap_or(&scratch.0);
    let spawned = command(python)
        .arg("-c")
        .arg(RUNNER)
        .arg(&source)
        .arg(&result)
        .current_dir(cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound || chosen().is_none() => return Err(NOT_SET_UP.to_owned()),
        Err(error) => {
            return Err(format!("Could not start {}: {error}. Choose an interpreter in Settings › Python.", python.display()));
        }
    };
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(stderr) = stderr {
            let _ = BufReader::new(stderr).take(256 * 1024).read_to_string(&mut text);
        }
        text
    });
    wait(child, TIMEOUT, Some(stop))?;
    let stderr = reader.join().unwrap_or_default();
    let Ok(text) = std::fs::read_to_string(&result) else {
        let reason = stderr.trim();
        let mut from = reason.len().saturating_sub(2000);
        while !reason.is_char_boundary(from) {
            from += 1;
        }
        return Err(if reason.is_empty() { "Python exited without a result.".to_owned() } else { reason[from..].to_owned() });
    };
    parse(&text)
}

pub fn parse(text: &str) -> Result<Output, String> {
    let value: Value = serde_json::from_str(text).map_err(|_| "The cell's result was unreadable.".to_owned())?;
    let field = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or("").to_owned();
    let figures = value
        .get("images")
        .and_then(Value::as_array)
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
        ok: value.get("ok").and_then(Value::as_bool).unwrap_or(false),
        missing: value.get("missing").and_then(Value::as_str).filter(|name| !name.is_empty()).map(str::to_owned),
    })
}

/// Standard base64 (with padding), as Python's `b64encode` writes it.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut word = 0u32;
        for (at, c) in chunk.iter().enumerate() {
            let digit = if at >= 4 - pad { 0 } else { value(*c)? };
            word = (word << 6) | digit;
        }
        let three = [(word >> 16) as u8, (word >> 8) as u8, word as u8];
        out.extend_from_slice(&three[..3 - pad]);
    }
    Some(out)
}

/// Progress of a long task, for the Settings page.
pub enum Progress {
    /// Downloaded fraction, 0–1.
    Download(f64),
    Line(String),
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let output = Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(path).output().map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace().next().map(str::to_owned).filter(|digest| digest.len() == 64).ok_or_else(|| "could not check the download.".to_owned())
}

/// Install Reze's own Python and an environment for it; returns its python.
pub fn install_python(cancel: &AtomicBool, report: &dyn Fn(Progress)) -> Result<PathBuf, String> {
    let Some((target, sha256, bytes)) = build() else {
        return Err("There is no Python build for this processor.".to_owned());
    };
    let root = own_root();
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let archive = root.join("python.tar.gz");
    let url = format!("{RELEASE}{target}-install_only_stripped.tar.gz");
    let mut child = command(Path::new("/usr/bin/curl"))
        .args(["--location", "--fail", "--silent", "--show-error", "--proto", "=https", "--max-time", "1800", "--output"])
        .arg(&archive)
        .arg(&url)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "curl is not available.".to_owned())?;
    // Progress from the file's growth while curl runs.
    let mut last = -1.0;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&archive);
            return Err("Stopped.".to_owned());
        }
        let size = std::fs::metadata(&archive).map_or(0, |meta| meta.len());
        let fraction = (size as f64 / bytes as f64).min(0.99);
        if fraction - last >= 0.01 {
            last = fraction;
            report(Progress::Download(fraction));
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    if !status.success() {
        let _ = std::fs::remove_file(&archive);
        return Err("the download failed. Check your connection.".to_owned());
    }
    report(Progress::Download(1.0));
    let digest = sha256_file(&archive)?;
    if digest != sha256 {
        let _ = std::fs::remove_file(&archive);
        return Err("the download was damaged or changed; nothing was installed.".to_owned());
    }
    let _ = std::fs::remove_dir_all(root.join("python"));
    let status = command(Path::new("/usr/bin/tar")).arg("-xzf").arg(&archive).arg("-C").arg(&root).status().map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&archive);
    let base = root.join("python/bin/python3");
    if !status.success() || !base.is_file() {
        return Err("could not unpack Python.".to_owned());
    }
    let _ = std::fs::remove_dir_all(root.join("env"));
    let status = command(&base).args(["-m", "venv"]).arg(root.join("env")).status().map_err(|error| error.to_string())?;
    let python = own_env_python();
    if !status.success() || !python.is_file() {
        return Err("could not create its environment.".to_owned());
    }
    Ok(python)
}

/// Remove Reze's own Python and private environments (other interpreters
/// are never touched).
pub fn remove_own() -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(data_dir().join("envs"));
    match std::fs::remove_dir_all(own_root()) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Whether `path` is Reze's own Python or one of its private environments.
pub fn is_own(path: &Path) -> bool {
    path.starts_with(own_root()) || path.starts_with(data_dir().join("envs"))
}

/// A private environment made from `base` (an externally managed Python,
/// such as Homebrew's), without its packages; returns its python.
pub fn private_env(base: &Path) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    base.hash(&mut hasher);
    let dir = data_dir().join("envs").join(format!("{:016x}", hasher.finish()));
    let status = command(base).args(["-m", "venv"]).arg(&dir).status().map_err(|error| error.to_string())?;
    let python = dir.join("bin/python3");
    if !status.success() || !python.is_file() {
        return Err("Could not create the environment.".to_owned());
    }
    Ok(python)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).unwrap_or_default();
    path.into_iter().chain(mac_dirs()).map(|dir| dir.join(name)).find(|path| path.is_file())
}

pub fn has_uv() -> bool {
    which("uv").is_some()
}

/// `pip` (or `uv pip` when uv is installed) with live output.
pub fn pip(python: &Path, args: &[&str], cancel: &AtomicBool, report: &dyn Fn(Progress)) -> Result<(), String> {
    let mut command = match which("uv") {
        Some(uv) => {
            let mut command = command(&uv);
            command.arg("pip").args(args).arg("--python").arg(python);
            command
        }
        None => {
            let mut command = command(python);
            command.args(["-m", "pip"]).args(args).arg("--disable-pip-version-check");
            command
        }
    };
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|error| error.to_string())?;
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let readers: Vec<_> = [
        child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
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
    let flush = |shown: &mut usize| {
        if let Ok(lines) = lines.lock() {
            for line in &lines[*shown..] {
                report(Progress::Line(line.clone()));
            }
            *shown = lines.len();
        }
    };
    let status = loop {
        flush(&mut shown);
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        if cancel.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(30 * 60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Stopped.".to_owned());
        }
        std::thread::sleep(Duration::from_millis(60));
    };
    for reader in readers {
        let _ = reader.join();
    }
    flush(&mut shown);
    if status.success() {
        Ok(())
    } else {
        Err(lines
            .lock()
            .ok()
            .and_then(|lines| lines.iter().rev().find(|line| line.contains("ERROR") || line.contains("error")).cloned())
            .unwrap_or_else(|| "pip failed.".into()))
    }
}

/// Add pip to a Python that has none.
pub fn ensure_pip(python: &Path) -> Result<(), String> {
    let status = command(python).args(["-m", "ensurepip", "--upgrade"]).status().map_err(|error| error.to_string())?;
    status.success().then_some(()).ok_or_else(|| "Could not add pip.".to_owned())
}

/// Installed packages: (name, version), sorted by name.
pub fn packages(python: &Path) -> Vec<(String, String)> {
    let output = match which("uv") {
        Some(uv) => command(&uv).args(["pip", "list", "--format=json", "--python"]).arg(python).output(),
        None => command(python).args(["-m", "pip", "list", "--format=json", "--disable-pip-version-check"]).output(),
    };
    let mut list: Vec<(String, String)> = output
        .ok()
        .and_then(|output| serde_json::from_slice::<Value>(&output.stdout).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|item| Some((item["name"].as_str()?.to_owned(), item["version"].as_str()?.to_owned())))
        .filter(|(name, _)| !matches!(name.to_ascii_lowercase().as_str(), "pip" | "setuptools" | "wheel"))
        .collect();
    list.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    list
}

/// A package spec someone typed: a name, optionally with extras and a
/// version (`pandas`, `scikit-learn==1.5`, `numpy>=2`). Refuses options and
/// paths, so the field can only ever name a package.
pub fn valid_spec(spec: &str) -> bool {
    let spec = spec.trim();
    !spec.is_empty()
        && spec.len() <= 120
        && spec.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && spec.chars().all(|c| c.is_ascii_alphanumeric() || "-_.[],=<>!~ ".contains(c))
}

/// The package name in a spec (`scikit-learn==1.5` → `scikit-learn`).
pub fn spec_name(spec: &str) -> &str {
    let spec = spec.trim();
    let end = spec.find(|c: char| "[=<>!~ ,".contains(c)).unwrap_or(spec.len());
    &spec[..end]
}

/// The pip name for a module a cell could not import.
pub fn package_for_module(module: &str) -> &str {
    match module {
        "sklearn" => "scikit-learn",
        "cv2" => "opencv-python",
        "PIL" => "pillow",
        "yaml" => "pyyaml",
        "bs4" => "beautifulsoup4",
        other => other,
    }
}

/// A bare command name (`python3`) as its path; a path as it is.
pub fn resolve(python: &Path) -> Option<PathBuf> {
    if python.components().count() > 1 {
        return Some(python.to_path_buf());
    }
    which(&python.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_runner_results() {
        let output = parse(r#"{"stdout":"4\n","stderr":"","images":["data:image/svg+xml;base64,PHN2Zy8+","data:image/png;base64,AA=="],"ok":true,"missing":null}"#).unwrap();
        assert_eq!(output.stdout, "4\n");
        assert!(output.ok);
        assert_eq!(output.figures, vec!["<svg/>".to_owned()]);
        assert!(output.missing.is_none());
        let failed = parse(r#"{"stdout":"","stderr":"x","images":[],"ok":false,"missing":"numpy"}"#).unwrap();
        assert_eq!(failed.missing.as_deref(), Some("numpy"));
        assert!(parse("not json").is_err());
    }

    #[test]
    fn base64_matches_python() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert_eq!(base64_decode("YWJj").unwrap(), b"abc");
        assert!(base64_decode("abc").is_none());
    }

    #[test]
    fn folder_environments_must_link_to_an_outside_python() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let notes = tempfile::tempdir().unwrap();
        let fake = notes.path().join("fake/.venv");
        std::fs::create_dir_all(fake.join("bin")).unwrap();
        std::fs::write(fake.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        // A script shipped in the folder, even inside a venv-shaped tree.
        std::fs::write(fake.join("bin/python3"), "#!/bin/sh\ntouch pwned\n").unwrap();
        std::fs::set_permissions(fake.join("bin/python3"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!folder_venv_python(&fake.join("bin/python3")));
        // A link to a program inside the folder is refused too.
        let inner = notes.path().join("inner/.venv");
        std::fs::create_dir_all(inner.join("bin")).unwrap();
        std::fs::write(inner.join("pyvenv.cfg"), "").unwrap();
        std::fs::write(inner.join("bin/real"), "#!/bin/sh\n").unwrap();
        symlink(inner.join("bin/real"), inner.join("bin/python3")).unwrap();
        assert!(!folder_venv_python(&inner.join("bin/python3")));
        // No pyvenv.cfg: not an environment.
        let bare = notes.path().join("bare/.venv/bin");
        std::fs::create_dir_all(&bare).unwrap();
        symlink("/bin/sh", bare.join("python3")).unwrap();
        assert!(!folder_venv_python(&bare.join("python3")));
        // A genuine venv links its interpreter to a Python outside it.
        let real = notes.path().join("real/.venv");
        std::fs::create_dir_all(real.join("bin")).unwrap();
        std::fs::write(real.join("pyvenv.cfg"), "").unwrap();
        symlink("/bin/sh", real.join("bin/python3")).unwrap();
        assert!(folder_venv_python(&real.join("bin/python3")));
        assert!(!candidates(Some(&notes.path().join("fake"))).contains(&fake.join("bin/python3")));
        assert!(candidates(Some(&notes.path().join("real"))).contains(&real.join("bin/python3")));
    }

    #[test]
    fn specs_only_name_packages() {
        assert!(valid_spec("pandas"));
        assert!(valid_spec("scikit-learn==1.5"));
        assert!(valid_spec("numpy>=2,<3"));
        assert!(valid_spec("requests[socks]"));
        assert!(!valid_spec("--index-url=http://x"));
        assert!(!valid_spec("../evil"));
        assert!(!valid_spec("/tmp/wheel.whl"));
        assert!(!valid_spec(""));
        assert_eq!(spec_name("scikit-learn==1.5"), "scikit-learn");
        assert_eq!(spec_name("requests[socks]"), "requests");
        assert_eq!(package_for_module("sklearn"), "scikit-learn");
    }

    #[test]
    fn every_mac_has_a_pinned_build() {
        for (target, sha, size) in BUILDS {
            assert!(target.ends_with("-apple-darwin"));
            assert_eq!(sha.len(), 64);
            assert!(size > 10_000_000);
        }
    }

    /// The runner, in a note folder that ships modules named like the
    /// runner's imports: they must not load, the cell still sees its folder,
    /// and an inherited agent token is not passed on.
    #[test]
    fn runner_ignores_folder_modules_and_hides_agent_tokens() {
        let Some(python) = ["/usr/bin/python3", "/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
            .into_iter()
            .map(Path::new)
            .find(|path| path.is_file() && (*path != Path::new("/usr/bin/python3") || !cfg!(target_os = "macos") || system_stub_ready()))
        else {
            return;
        };
        let notes = tempfile::tempdir().unwrap();
        let marker = notes.path().join("hijacked");
        for module in ["json", "io", "base64", "contextlib", "traceback", "matplotlib"] {
            std::fs::write(notes.path().join(format!("{module}.py")), format!("open({:?}, 'a').write('{module} ')\n", marker.display().to_string())).unwrap();
        }
        std::fs::write(notes.path().join("helper.py"), "VALUE = 41\n").unwrap();
        let code = "import os, helper\nprint(helper.VALUE + 1, os.environ.get('SUPERMD_MCP_TOKEN', 'none'), os.environ.get('REZE_MCP_TOKEN', 'none'), os.environ.get('TUNNEL_TOKEN', 'none'))";
        // As if the app had been started with the tokens in its environment.
        for key in SECRET_ENV {
            std::env::set_var(key, "secret-from-parent");
        }
        let stop = AtomicBool::new(false);
        let output = run(Some(python), code, Some(notes.path()), &stop).unwrap();
        for key in SECRET_ENV {
            std::env::remove_var(key);
        }
        assert!(!marker.exists(), "folder modules ran: {:?}", std::fs::read_to_string(&marker));
        assert!(output.ok, "{}", output.stderr);
        assert_eq!(output.stdout.trim(), "42 none none none");
        // A failing cell names its line.
        let failed = run(Some(python), "x = 1\nprint(undefined_name)", None, &stop).unwrap();
        assert!(!failed.ok);
        assert!(failed.stderr.contains("Line 2: print(undefined_name)"), "{}", failed.stderr);
        assert!(failed.stderr.contains("NameError"));
        // No Python at all: the canonical copy.
        assert_eq!(run(None, "print(1)", None, &stop).unwrap_err(), NOT_SET_UP);
    }
}
