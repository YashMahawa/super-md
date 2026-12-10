//! Python for code blocks, never bundled: Reze uses a Python already on the
//! computer (system installs, virtual, conda, pyenv and uv environments),
//! or installs its own in one click, and installs packages with pip (or uv
//! when present). The Windows app's `python.rs` with Linux paths; see
//! handoff/python-optional-design.md.
//!
//! Everything here blocks; callers run it on a worker thread.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The pinned standalone CPython Reze installs when asked.
const RELEASE: &str = "https://github.com/astral-sh/python-build-standalone/releases/download/20261208/cpython-3.13.18%2B20261208-";
const BUILDS: [(&str, &str, u64); 2] = [
    ("x86_64-unknown-linux-gnu", "7bbc44ee15a9fc40f164506682064d1014695a9cbec99e3c1cba7ae7e37a2f4b", 31_121_343),
    ("aarch64-unknown-linux-gnu", "a430cb35e503b93af0722a968e98e04eeb708b088de08b5c9961efe345cd7083", 26_821_183),
];
pub(crate) const POPULAR: [&str; 6] = ["numpy", "pandas", "matplotlib", "scipy", "sympy", "seaborn"];

const PROBE: &str = "import sys,json,os,sysconfig,importlib.util as u;\
print(json.dumps({'version':'%d.%d.%d'%sys.version_info[:3],\
'venv':sys.prefix!=getattr(sys,'base_prefix',sys.prefix),\
'conda':os.path.isdir(os.path.join(sys.prefix,'conda-meta')),\
'managed':sys.prefix==getattr(sys,'base_prefix',sys.prefix) and os.path.isfile(os.path.join(sysconfig.get_path('stdlib'),'EXTERNALLY-MANAGED')),\
'pip':u.find_spec('pip') is not None}))";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    System,
    Venv,
    Conda,
    Reze,
}

#[derive(Clone, Debug)]
pub(crate) struct Interpreter {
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
        let home = dir.map(|dir| tilde(dir)).unwrap_or_default();
        let kind = match self.kind {
            Kind::System => crate::i18n::tr("System"),
            Kind::Venv => crate::i18n::tr("Virtual environment"),
            Kind::Conda => "Conda",
            Kind::Reze => crate::i18n::tr("Reze's Python"),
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

/// Reze's own data folder: ~/.local/share/reze.
fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".local/share"))
        .join("reze")
}

/// Where the one-click Python and its environment live.
pub(crate) fn own_root() -> PathBuf {
    data_dir().join("python")
}

pub(crate) fn own_installed() -> bool {
    own_env_python().is_file()
}

fn own_env_python() -> PathBuf {
    own_root().join("env/bin/python3")
}

/// The build for this machine: (target, sha256, approximate size).
fn build() -> Option<(&'static str, &'static str, u64)> {
    let arch = std::env::consts::ARCH;
    BUILDS.iter().copied().find(|(target, _, _)| target.starts_with(arch))
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .env_remove(crate::python_cell::SECRET_ENV[0])
        .env_remove(crate::python_cell::SECRET_ENV[1])
        .env_remove(crate::python_cell::SECRET_ENV[2])
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1")
        .env("MPLBACKEND", "Agg");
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
            return Err(crate::i18n::tr("Stopped.").to_owned());
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::i18n::tr("Timed out.").to_owned());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::fs::read_dir(dir).map(|entries| entries.flatten().map(|entry| entry.path()).collect()).unwrap_or_default();
    list.sort();
    list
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
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            // /usr/sbin → /usr/bin on merged systems: show the usual path.
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            for path in children(&dir) {
                let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                if name == "python3"
                    || name.strip_prefix("python3.").is_some_and(|minor| !minor.is_empty() && minor.chars().all(|c| c.is_ascii_digit()))
                {
                    found.push(path);
                }
            }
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
    for base in ["miniconda3", "anaconda3", "miniforge3", "mambaforge", ".conda"] {
        let base = home.join(base);
        found.push(base.join("bin/python3"));
        for env in children(&base.join("envs")) {
            found.push(env.join("bin/python3"));
        }
    }
    for version in children(&data_dir().parent().unwrap_or(&home).join("uv/python")) {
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
pub(crate) fn probe(path: &Path) -> Option<Interpreter> {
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
pub(crate) fn discover(folder: Option<&Path>) -> Vec<Interpreter> {
    let mut seen = std::collections::HashSet::new();
    let mut list = Vec::new();
    for path in candidates(folder) {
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

/// Progress of a long task, for the Settings page.
pub(crate) enum Progress {
    /// Downloaded fraction, 0–1.
    Download(f64),
    Line(String),
}

/// Install Reze's own Python and an environment for it; returns its python.
pub(crate) fn install_python(cancel: &AtomicBool, report: &dyn Fn(Progress)) -> Result<PathBuf, String> {
    let tr = crate::i18n::tr;
    let Some((target, sha256, bytes)) = build() else {
        return Err(tr("There is no Python build for this processor.").to_owned());
    };
    let root = own_root();
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let archive = root.join("python.tar.gz");
    let url = format!("{RELEASE}{target}-install_only_stripped.tar.gz");
    let mut child = command(Path::new("curl"))
        .args(["--location", "--fail", "--silent", "--show-error", "--proto", "=https", "--max-time", "1800", "--output"])
        .arg(&archive)
        .arg(&url)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| tr("curl is not available.").to_owned())?;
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
            return Err(tr("Stopped.").to_owned());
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
        return Err(tr("the download failed. Check your connection.").to_owned());
    }
    report(Progress::Download(1.0));
    let digest = crate::updater::sha256_file(&archive).map_err(|error| error.to_string())?;
    if digest != sha256 {
        let _ = std::fs::remove_file(&archive);
        return Err(tr("the download was damaged or changed; nothing was installed.").to_owned());
    }
    let _ = std::fs::remove_dir_all(root.join("python"));
    let status = command(Path::new("tar"))
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&root)
        .status()
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&archive);
    let base = root.join("python/bin/python3");
    if !status.success() || !base.is_file() {
        return Err(tr("could not unpack Python.").to_owned());
    }
    let _ = std::fs::remove_dir_all(root.join("env"));
    let status = command(&base).args(["-m", "venv"]).arg(root.join("env")).status().map_err(|error| error.to_string())?;
    let python = own_env_python();
    if !status.success() || !python.is_file() {
        return Err(tr("could not create its environment.").to_owned());
    }
    Ok(python)
}

/// Remove Reze's own Python and private environments (other interpreters
/// are never touched).
pub(crate) fn remove_own() -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(data_dir().join("envs"));
    match std::fs::remove_dir_all(own_root()) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A private environment made from `base` (an externally managed system
/// Python), without the system's packages; returns its python.
pub(crate) fn private_env(base: &Path) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    base.hash(&mut hasher);
    let dir = data_dir().join("envs").join(format!("{:016x}", hasher.finish()));
    let status = command(base).args(["-m", "venv"]).arg(&dir).status().map_err(|error| error.to_string())?;
    let python = dir.join("bin/python3");
    if !status.success() || !python.is_file() {
        return Err(crate::i18n::tr("Could not create the environment. On Debian and Ubuntu, install python3-venv.").to_owned());
    }
    Ok(python)
}

/// `pip` (or `uv pip` when uv is on PATH) with live output.
pub(crate) fn pip(python: &Path, args: &[&str], cancel: &AtomicBool, report: &dyn Fn(Progress)) -> Result<(), String> {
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
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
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
            return Err(crate::i18n::tr("Stopped.").to_owned());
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
pub(crate) fn ensure_pip(python: &Path) -> Result<(), String> {
    let status = command(python).args(["-m", "ensurepip", "--upgrade"]).status().map_err(|error| error.to_string())?;
    status.success().then_some(()).ok_or_else(|| crate::i18n::tr("Could not add pip.").to_owned())
}

/// Installed packages: (name, version), sorted by name.
pub(crate) fn packages(python: &Path) -> Vec<(String, String)> {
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

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(name)).find(|path| path.is_file())
}

/// A package spec someone typed: a name, optionally with extras and a
/// version (`pandas`, `scikit-learn==1.5`, `numpy>=2`). Refuses options and
/// paths, so the field can only ever name a package.
pub(crate) fn valid_spec(spec: &str) -> bool {
    let spec = spec.trim();
    !spec.is_empty()
        && spec.len() <= 120
        && spec.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && spec.chars().all(|c| c.is_ascii_alphanumeric() || "-_.[],=<>!~ ".contains(c))
}

/// The package name in a spec (`scikit-learn==1.5` → `scikit-learn`).
pub(crate) fn spec_name(spec: &str) -> &str {
    let spec = spec.trim();
    let end = spec.find(|c: char| "[=<>!~ ,".contains(c)).unwrap_or(spec.len());
    &spec[..end]
}

/// The pip name for a module a cell could not import.
pub(crate) fn package_for_module(module: &str) -> &str {
    match module {
        "sklearn" => "scikit-learn",
        "cv2" => "opencv-python",
        "PIL" => "pillow",
        "yaml" => "pyyaml",
        "bs4" => "beautifulsoup4",
        other => other,
    }
}

thread_local! {
    static FOLDER: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The folder of the note last shown, whose `.venv` Settings lists.
pub(crate) fn remember_folder(folder: Option<&Path>) {
    if let Some(folder) = folder {
        FOLDER.with(|last| last.replace(Some(folder.to_path_buf())));
    }
}

pub(crate) fn spawn_folder() -> Option<PathBuf> {
    FOLDER.with(|last| last.borrow().clone())
}

/// Run `work` on a thread; `progress` and `done` are called on the main loop.
pub(crate) fn spawn<T: Send + 'static>(
    work: impl FnOnce(&dyn Fn(Progress)) -> T + Send + 'static,
    progress: impl Fn(Progress) + 'static,
    done: impl FnOnce(T) + 'static,
) {
    enum Message<T> {
        Progress(Progress),
        Done(T),
    }
    let (sender, receiver) = std::sync::mpsc::channel::<Message<T>>();
    std::thread::spawn(move || {
        let report_to = sender.clone();
        let report = move |step: Progress| {
            let _ = report_to.send(Message::Progress(step));
        };
        let result = work(&report);
        let _ = sender.send(Message::Done(result));
    });
    let mut done = Some(done);
    gtk::glib::timeout_add_local(Duration::from_millis(60), move || loop {
        match receiver.try_recv() {
            Ok(Message::Progress(step)) => progress(step),
            Ok(Message::Done(result)) => {
                if let Some(done) = done.take() {
                    done(result);
                }
                return gtk::glib::ControlFlow::Break;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return gtk::glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return gtk::glib::ControlFlow::Break,
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn this_machine_has_a_pinned_build() {
        let (target, sha, _) = build().expect("x86_64 or aarch64");
        assert!(target.ends_with("-unknown-linux-gnu"));
        assert_eq!(sha.len(), 64);
    }
}
#[cfg(test)]
mod probe_here {
    /// Lists this machine's Pythons: `cargo test list_this_machine -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn list_this_machine() {
        for python in super::discover(None) {
            eprintln!("{:?}", python);
        }
    }

    /// Downloads, verifies and unpacks the pinned build into a scratch data
    /// folder (needs the network): `cargo test installs_the_pinned_python -- --ignored`.
    #[test]
    #[ignore]
    fn installs_the_pinned_python() {
        let scratch = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", scratch.path());
        let stop = std::sync::atomic::AtomicBool::new(false);
        let python = super::install_python(&stop, &|_| {}).unwrap();
        let found = super::probe(&python).unwrap();
        assert_eq!(found.version, "3.13.18");
        assert_eq!(found.kind, super::Kind::Reze);
        assert!(!found.managed && found.pip);
        super::remove_own().unwrap();
        assert!(!python.exists());
    }
}
