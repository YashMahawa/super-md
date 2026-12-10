//! Live Agent Access: the same local, token-protected bridge as GTK's, so
//! `reze agent mcp` can list the open notes, read and edit them, and see
//! the view (`view_current` with an image). Off until the person turns it on.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

const MAX_HEADER: usize = 16 * 1024;
const MAX_BODY: usize = 2 * 1024 * 1024;

/// A request handed to the window thread; it answers on `reply`.
pub struct Request {
    pub payload: Value,
    pub reply: mpsc::Sender<Result<Value, String>>,
}

pub struct Bridge {
    stop: Arc<AtomicBool>,
    port: u16,
    discovery: PathBuf,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocking accept so the thread sees the flag.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        let _ = std::fs::remove_file(&self.discovery);
    }
}

/// The folder the agent tools (super-md-cli.exe) read: Windows' own
/// %LOCALAPPDATA%\Reze\agent-sessions, unless XDG_DATA_HOME is set (as the
/// agent's sessions_dir() decides the same way).
fn sessions_dir() -> PathBuf {
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute()) {
        return data.join("SuperMD").join("super-md").join("qt-studio").join("agent-sessions");
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Reze")
        .join("agent-sessions")
}

fn random_hex(bytes: usize) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };
    let mut buffer = vec![0u8; bytes];
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status == 0).then(|| buffer.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Start serving; requests are posted to `window` as `message`.
pub fn start(window: HWND, message: u32) -> Result<Bridge, String> {
    let directory = sessions_dir();
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let token = random_hex(48).ok_or("No secure random source")?;
    let session = random_hex(16).ok_or("No secure random source")?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| error.to_string())?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let record = json!({
        "version": 1,
        "sessionId": session,
        "pid": std::process::id(),
        "platform": "windows",
        "displayName": "This computer",
        "app": "reze-windows",
        "protocol": "source-v1",
        "host": "127.0.0.1",
        "port": port,
        "token": token,
    });
    let discovery = directory.join(format!("{session}.json"));
    let temp = directory.join(format!("{session}.tmp"));
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| error.to_string())?;
        file.write_all(record.to_string().as_bytes())
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temp, &discovery).map_err(|error| error.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let window = window as usize;
    std::thread::Builder::new()
        .name("reze-agent-live".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let token = token.clone();
                let flag = flag.clone();
                std::thread::spawn(move || {
                    let _ = handle(stream, &token, port, &flag, window, message);
                });
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(Bridge {
        stop,
        port,
        discovery,
    })
}

fn reply(stream: &mut TcpStream, status: u16, value: &Value) -> std::io::Result<()> {
    let body = value.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body.as_bytes())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn handle(
    mut stream: TcpStream,
    token: &str,
    port: u16,
    stop: &AtomicBool,
    window: usize,
    message: u32,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let split = loop {
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if buffer.len() > MAX_HEADER {
            return reply(&mut stream, 413, &json!({"error": "headers too large"}));
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    if stop.load(Ordering::SeqCst) {
        return Ok(());
    }
    let head = String::from_utf8_lossy(&buffer[..split]).to_string();
    let request = head.split("\r\n").next().unwrap_or_default();
    let header = |name: &str| {
        head.split("\r\n").skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let mut parts = request.split(' ');
    if parts.next() != Some("POST") || parts.next() != Some("/v1/request") {
        return reply(&mut stream, 404, &json!({"error": "not found"}));
    }
    let host = header("Host").unwrap_or_default().to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return reply(&mut stream, 403, &json!({"error": "invalid host"}));
    }
    if let Some(origin) = header("Origin") {
        if origin != format!("http://127.0.0.1:{port}")
            && origin != format!("http://localhost:{port}")
        {
            return reply(&mut stream, 403, &json!({"error": "invalid origin"}));
        }
    }
    let supplied = header("Authorization").unwrap_or_default();
    if !supplied
        .strip_prefix("Bearer ")
        .is_some_and(|given| constant_time_eq(given.as_bytes(), token.as_bytes()))
    {
        return reply(&mut stream, 401, &json!({"error": "unauthorized"}));
    }
    let length: usize = match header("Content-Length").and_then(|value| value.parse().ok()) {
        Some(length) if length <= MAX_BODY => length,
        _ => {
            return reply(
                &mut stream,
                413,
                &json!({"error": "request body exceeds 2 MB"}),
            )
        }
    };
    let mut body = buffer[split + 4..].to_vec();
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    while body.len() < length {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(value @ Value::Object(_)) => value,
        _ => {
            return reply(
                &mut stream,
                400,
                &json!({"error": "request must be a JSON object"}),
            )
        }
    };
    let (sender, receiver) = mpsc::channel();
    let request = Box::into_raw(Box::new(Request {
        payload,
        reply: sender,
    }));
    if unsafe { PostMessageW(window as HWND, message, 0, request as isize) } == 0 {
        drop(unsafe { Box::from_raw(request) });
        return reply(&mut stream, 504, &json!({"error": "desktop is closing"}));
    }
    match receiver.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok(result)) => reply(&mut stream, 200, &json!({ "result": result })),
        Ok(Err(error)) => reply(&mut stream, 400, &json!({ "error": error })),
        Err(_) => reply(
            &mut stream,
            504,
            &json!({"error": "desktop request timed out"}),
        ),
    }
}

/// A short, stable revision of a source, as GTK's.
pub fn revision(source: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
