//! Process hardening and system tool paths.
//!
//! Reze may be started from any folder (a downloaded notes folder included),
//! so nothing it runs or loads may come from the folder it was started in:
//! system tools are run by their full System32 path, DLLs load only from the
//! application and system folders, and the working directory moves to
//! System32 at startup, so child processes (Python's `-m venv`, `-c` probes)
//! do not inherit an untrusted folder either.

use std::path::{Path, PathBuf};

/// The file named on the command line, made absolute against the folder Reze
/// was started in, before `harden_process` leaves that folder.
#[cfg(windows)]
static LAUNCH_FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// `arg` as an absolute path, relative ones taken from `cwd`.
pub fn absolute_from(arg: &Path, cwd: Option<&Path>) -> PathBuf {
    if arg.is_absolute() {
        return arg.to_path_buf();
    }
    match cwd {
        Some(cwd) => cwd.join(arg),
        None => arg.to_path_buf(),
    }
}

/// Windows' System32 folder, from `GetSystemDirectoryW` (never an
/// environment variable another process could set).
#[cfg(windows)]
pub fn system_dir() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buffer = vec![0u16; 260];
    loop {
        let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if len == 0 {
            return None;
        }
        if len < buffer.len() {
            let path = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len]));
            return path.is_absolute().then_some(path);
        }
        buffer.resize(len + 1, 0);
    }
}

#[cfg(not(windows))]
pub fn system_dir() -> Option<PathBuf> {
    None
}

/// A tool Windows ships in System32 (`curl.exe`, `tar.exe`), by full path.
pub fn system_tool(name: &str) -> Option<PathBuf> {
    system_dir().map(|dir| dir.join(name)).filter(|path| path.is_file())
}

/// Where the Python launcher `py.exe` installs: beside Windows for all users,
/// or under the person's local programs. Never a bare `py` looked up by name.
pub fn py_launchers(windows_dir: Option<&Path>, local_app_data: Option<&Path>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Some(local) = local_app_data.filter(|path| path.is_absolute()) {
        found.push(local.join("Programs").join("Python").join("Launcher").join("py.exe"));
    }
    if let Some(windows) = windows_dir.filter(|path| path.is_absolute()) {
        found.push(windows.join("py.exe"));
    }
    found
}

/// Run once, first thing at startup: DLLs load only from the application and
/// system folders, and the working directory becomes System32.
#[cfg(windows)]
pub fn harden_process() {
    use windows_sys::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    };
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        // An empty string drops the current folder from the DLL search.
        let empty = [0u16];
        SetDllDirectoryW(empty.as_ptr());
    }
    let cwd = std::env::current_dir().ok();
    let _ = LAUNCH_FILE.set(
        std::env::args_os()
            .skip(1)
            .find(|arg| arg != "--new-window")
            .map(|arg| absolute_from(Path::new(&arg), cwd.as_deref())),
    );
    if let Some(dir) = system_dir() {
        let _ = std::env::set_current_dir(dir);
    }
}

/// The note named on the command line, absolute.
#[cfg(windows)]
pub fn launch_file() -> Option<PathBuf> {
    LAUNCH_FILE.get().cloned().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_paths_are_made_absolute_before_leaving_the_folder() {
        let cwd = if cfg!(windows) { Path::new(r"C:\notes") } else { Path::new("/notes") };
        assert_eq!(absolute_from(Path::new("a.md"), Some(cwd)), cwd.join("a.md"));
        let absolute = cwd.join("b.md");
        assert_eq!(absolute_from(&absolute, None), absolute);
    }

    #[test]
    fn py_launcher_is_looked_up_only_in_absolute_install_folders() {
        let (windows, local) = if cfg!(windows) {
            (Path::new(r"C:\Windows"), Path::new(r"C:\Users\a\AppData\Local"))
        } else {
            (Path::new("/win"), Path::new("/local"))
        };
        let found = py_launchers(Some(windows), Some(local));
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|path| path.is_absolute() && path.ends_with("py.exe")));
        // A relative LOCALAPPDATA would name the working directory.
        assert_eq!(py_launchers(Some(windows), Some(Path::new("relative"))), vec![windows.join("py.exe")]);
        assert!(py_launchers(None, None).is_empty());
    }
}
