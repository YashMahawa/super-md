use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::null;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub fn runtime() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|path| path.with_file_name("super-md-cli.exe"))
        .filter(|path| path.is_file())
}

pub struct Cloud {
    // The job owns the CLI and its cloudflared descendants, including through
    // app termination. Its handle is never inherited by the child.
    job: OwnedHandle,
    child: Child,
    url: Arc<Mutex<Option<String>>>,
}

impl Cloud {
    pub fn start(runtime: &Path, root: &Path) -> io::Result<Self> {
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let job = unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = OwnedHandle::from_raw_handle(job);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            job
        };
        let mut child = Command::new(runtime)
            .args([
                "mcp",
                "--quick-tunnel",
                "--wait-for-parent",
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--root",
            ])
            .arg(root)
            .env_remove("SUPERMD_MCP_TOKEN")
            .env("PYTHONIOENCODING", "utf-8")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        child
            .stdin
            .take()
            .expect("MCP startup pipe")
            .write_all(b"start\n")?;
        let stdout = child.stdout.take().expect("MCP stdout is piped");
        let url = Arc::new(Mutex::new(None));
        let update = url.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(url) = connector_url(&line) {
                    update.lock().unwrap().replace(url.to_owned());
                }
            }
        });
        Ok(Self { job, child, url })
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn connector_url(&self) -> Option<String> {
        self.url.lock().unwrap().clone()
    }
}

impl Drop for Cloud {
    fn drop(&mut self) {
        unsafe {
            TerminateJobObject(self.job.as_raw_handle(), 0);
        }
    }
}

fn connector_url(line: &str) -> Option<&str> {
    let url = line
        .trim_start()
        .strip_prefix("Connector URL:")?
        .split_whitespace()
        .next()?;
    let (host, path) = url.strip_prefix("https://")?.split_once("/s/")?;
    let host = host.strip_suffix(".trycloudflare.com")?;
    let token = path.strip_suffix("/mcp")?;
    if host.is_empty()
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || token.len() < 32
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return None;
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::connector_url;

    #[test]
    fn only_accepts_authenticated_cloudflare_connector_urls() {
        let token = "32-character_private_access_token";
        let good =
            format!(" Connector URL: https://note-1.trycloudflare.com/s/{token}/mcp (private)");
        let url = format!("https://note-1.trycloudflare.com/s/{token}/mcp");
        assert_eq!(connector_url(&good), Some(url.as_str()));
        assert!(connector_url(" Connector URL: https://private.test/s/invalid/mcp").is_none());
        assert!(connector_url(" Connector URL: https://note.trycloudflare.com/mcp").is_none());
    }
}
