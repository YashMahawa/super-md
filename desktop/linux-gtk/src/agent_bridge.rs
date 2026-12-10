//! Live Agent Access: the Qt build's authenticated loopback bridge, so the
//! Super MD MCP server (`desktop/mcp_server.py --live-sessions-dir`) can see
//! and edit the tabs open in this window. Off until the person enables it.
//!
//! The discovery record and HTTP protocol match `agent_live.py`. This bridge
//! speaks `protocol: source-v1`: it serves each tab's source and applies
//! whole-source writes guarded by a SHA-256 revision; the MCP client pages,
//! searches, outlines and patches with the shared pure source operations.
use gtk::{glib, prelude::*};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_HEADER: usize = 16 * 1024;

struct Running {
    stop: Arc<AtomicBool>,
    port: u16,
    discovery: PathBuf,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

fn random_bytes(count: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; count];
    std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

pub(super) fn revision(text: &str) -> String {
    glib::compute_checksum_for_string(glib::ChecksumType::Sha256, text)
        .map(|sum| sum.to_string())
        .unwrap_or_default()
}

fn sessions_dir() -> PathBuf {
    // Shared with the Qt build, so one configured MCP server sees both.
    glib::user_data_dir().join("SuperMD/super-md/qt-studio/agent-sessions")
}

/// Whether the person turned Live Agent Access on.
pub(super) fn enabled_setting() -> bool {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file.boolean("Agent", "LiveAccess").unwrap_or(false)
}

pub(super) fn is_running() -> bool {
    RUNNING.with(|running| running.borrow().is_some())
}

/// Start or stop the bridge.
pub(super) fn set_enabled(on: bool) -> Result<(), String> {
    if on == is_running() {
        return Ok(());
    }
    if on {
        start()
    } else {
        stop();
        Ok(())
    }
}

fn start() -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let directory = sessions_dir();
    if directory.is_symlink() {
        return Err("The agent session folder must not be a symbolic link".into());
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .map_err(|error| error.to_string())?;
    let _ = std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700));
    let token = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        random_bytes(48).ok_or("No secure random source")?,
    );
    let session: String = random_bytes(16)
        .ok_or("No secure random source")?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| error.to_string())?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    let record = json!({
        "version": 1,
        "sessionId": session,
        "pid": std::process::id(),
        "platform": "linux",
        "displayName": "This computer",
        "app": "super-md-gtk",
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
            .mode(0o600)
            .open(&temp)
            .map_err(|error| error.to_string())?;
        file.write_all(record.to_string().as_bytes()).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temp, &discovery).map_err(|error| error.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::Builder::new()
        .name("supermd-agent-live".into())
        .spawn(move || serve(listener, token, port, flag))
        .map_err(|error| error.to_string())?;
    RUNNING.with(|running| running.replace(Some(Running { stop, port, discovery })));
    Ok(())
}

/// Stop the bridge and remove its discovery record.
pub(super) fn stop() {
    if let Some(running) = RUNNING.with(|running| running.take()) {
        running.stop.store(true, Ordering::SeqCst);
        // Wake the blocking accept so the thread sees the flag.
        let _ = TcpStream::connect(("127.0.0.1", running.port));
        let _ = std::fs::remove_file(&running.discovery);
    }
}

fn serve(listener: TcpListener, token: String, port: u16, stop: Arc<AtomicBool>) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else { continue };
        let token = token.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = handle(stream, &token, port, &stop);
        });
    }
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
    left.len() == right.len() && left.iter().zip(right).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn handle(mut stream: TcpStream, token: &str, port: u16, stop: &AtomicBool) -> std::io::Result<()> {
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
    let mut lines = head.split("\r\n");
    let request = lines.next().unwrap_or_default();
    let header = |name: &str| {
        head.split("\r\n")
            .skip(1)
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.trim().eq_ignore_ascii_case(name).then(|| value.trim().to_owned())
            })
    };
    let _ = lines.next();
    let mut parts = request.split(' ');
    if parts.next() != Some("POST") || parts.next() != Some("/v1/request") {
        return reply(&mut stream, 404, &json!({"error": "not found"}));
    }
    let host = header("Host").unwrap_or_default().to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return reply(&mut stream, 403, &json!({"error": "invalid host"}));
    }
    if let Some(origin) = header("Origin") {
        if origin != format!("http://127.0.0.1:{port}") && origin != format!("http://localhost:{port}") {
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
        _ => return reply(&mut stream, 413, &json!({"error": "request body exceeds 2 MB"})),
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
        _ => return reply(&mut stream, 400, &json!({"error": "request must be a JSON object"})),
    };
    let (sender, receiver) = mpsc::channel();
    glib::MainContext::default().invoke(move || {
        let _ = sender.send(dispatch(&payload));
    });
    match receiver.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok(result)) => reply(&mut stream, 200, &json!({ "result": result })),
        Ok(Err(error)) => reply(&mut stream, 400, &json!({ "error": error })),
        Err(_) => reply(&mut stream, 504, &json!({"error": "desktop request timed out"})),
    }
}

/// Run one request on the GTK thread.
fn dispatch(payload: &Value) -> Result<Value, String> {
    let action = payload["action"].as_str().unwrap_or_default();
    if action == "list_tabs" {
        let tabs: Vec<Value> = crate::tabs::agent_tabs()
            .iter()
            .map(|tab| {
                let source = tab.document.source_text();
                json!({
                    "id": tab.id,
                    "windowId": tab.window,
                    "title": tab.title,
                    "path": tab.document.file.path().map(|path| path.display().to_string()).unwrap_or_default(),
                    "format": tab.document.format.agent_name(),
                    "isDirty": tab.document.is_dirty(),
                    "sourceLength": source.chars().count(),
                    "revision": revision(&source),
                    "active": tab.active,
                })
            })
            .collect();
        return Ok(json!({ "tabs": tabs }));
    }
    let tab_id = payload["tabId"].as_str().filter(|id| !id.is_empty() && id.len() <= 128).ok_or("tabId is required")?;
    let window = payload["windowId"].as_str();
    let tab = crate::tabs::agent_tabs()
        .into_iter()
        .find(|tab| tab.id == tab_id && window.is_none_or(|window| window == tab.window))
        .ok_or("The requested live tab is no longer open")?;
    let document = tab.document.clone();
    let source = document.source_text();
    let current = revision(&source);
    let base = json!({ "tabId": tab.id, "revision": current, "sourceLength": source.chars().count() });
    let path = document.file.path();
    let editable = || refuse_executable(path.as_deref());
    let check_revision = || -> Result<(), String> {
        (payload["expectedRevision"].as_str() == Some(current.as_str()))
            .then_some(())
            .ok_or_else(|| "Revision conflict: the note changed; read it again before editing".to_owned())
    };
    let merge = |extra: Value| {
        let mut value = base.clone();
        if let (Value::Object(target), Value::Object(extra)) = (&mut value, extra) {
            target.extend(extra);
        }
        value
    };
    match action {
        "get_source" => Ok(merge(json!({
            "source": source,
            "title": tab.title,
            "isDirty": document.is_dirty(),
        }))),
        "set_source" => {
            editable()?;
            check_revision()?;
            let next = payload["source"].as_str().ok_or("source must be text")?;
            replace_source(&document.source_buffer(), &source, next);
            document.refresh_reader();
            Ok(json!({
                "tabId": tab.id,
                "revision": revision(next),
                "sourceLength": next.chars().count(),
                "isDirty": document.is_dirty(),
            }))
        }
        "get_context" => {
            let limit = payload["limit"].as_u64().unwrap_or(6000).clamp(1, 12_000) as usize;
            let mut value = merge(json!({
                "title": tab.title,
                "mode": document.mode_name(),
                "active": tab.active,
                "isDirty": document.is_dirty(),
            }));
            if let (Value::Object(target), Value::Object(extra)) = (&mut value, document.reading_context(limit)) {
                target.extend(extra);
            }
            Ok(value)
        }
        "latex_review" => {
            let repairs = smd_document::repair::suggest_repairs(&source);
            let mut remaining = 48_000usize;
            let mut view = Vec::new();
            for (index, repair) in repairs.iter().take(40).enumerate() {
                let clip = |text: &str| text.chars().take(2000).collect::<String>();
                let item = json!({
                    "index": index,
                    "before": clip(&repair.before),
                    "after": clip(&repair.after),
                    "reason": repair.reason,
                });
                let size = item.to_string().len();
                if size > remaining {
                    break;
                }
                remaining -= size;
                view.push(item);
            }
            let truncated = view.len() < repairs.len();
            Ok(merge(json!({ "repairs": view, "total": repairs.len(), "truncated": truncated })))
        }
        "latex_apply" => {
            editable()?;
            check_revision()?;
            let repairs = smd_document::repair::suggest_repairs(&source);
            let mut indices: Vec<usize> = payload["repairIndices"]
                .as_array()
                .ok_or("Choose 1–40 repairIndices from latex_review")?
                .iter()
                .map(|value| value.as_u64().map(|index| index as usize))
                .collect::<Option<_>>()
                .ok_or("repairIndices must be nonnegative integers")?;
            indices.sort_unstable();
            indices.dedup();
            if indices.is_empty() || indices.len() > 40 || indices.iter().any(|&index| index >= repairs.len()) {
                return Err("A selected repair is no longer available".into());
            }
            let chosen: Vec<_> = indices.iter().map(|&index| &repairs[index]).collect();
            let applied = crate::repair_panel::apply(&document.source_buffer(), &source, &chosen);
            document.refresh_reader();
            let after = document.source_text();
            Ok(json!({
                "tabId": tab.id,
                "revision": revision(&after),
                "changed": after != source,
                "applied": applied,
            }))
        }
        "render_tab" => {
            let width = payload["width"].as_u64().unwrap_or(1600).clamp(64, 1600) as u32;
            let jpeg = match payload["imageFormat"].as_str().unwrap_or("png") {
                "png" => false,
                "jpeg" => true,
                _ => return Err("imageFormat must be png or jpeg".into()),
            };
            if !tab.active {
                return Err("The note is not on screen; activate its tab and try again".into());
            }
            let image = crate::view_capture::capture(document.body.upcast_ref(), width, jpeg)?;
            use base64::Engine;
            Ok(merge(json!({
                "title": tab.title,
                "mode": document.mode_name(),
                "mime_type": image.mime_type,
                "data": base64::engine::general_purpose::STANDARD.encode(&image.data),
                "width": image.width,
                "height": image.height,
            })))
        }
        "activate_document" | "open_document" => {
            crate::tabs::agent_activate(&tab);
            Ok(merge(json!({ "active": true })))
        }
        "save_document" => {
            editable()?;
            check_revision()?;
            document.save();
            Ok(merge(json!({ "saving": true })))
        }
        _ => Err("This operation is not available in the GTK edition yet".into()),
    }
}

/// Agents edit notes, not programs: a file with an execute bit (a script
/// opened as text) is never changed through the bridge, so an agent cannot
/// plant code that the next double-click or autosave turns into a program.
fn refuse_executable(path: Option<&std::path::Path>) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    match path.and_then(|path| std::fs::metadata(path).ok()) {
        Some(meta) if meta.is_file() && meta.permissions().mode() & 0o111 != 0 => {
            Err("This file is executable; agents can only edit notes. Remove its execute permission to allow edits".into())
        }
        _ => Ok(()),
    }
}

/// Replace only the changed middle of the buffer, as one undo step, so the
/// caret and scroll position survive an agent edit.
fn replace_source(buffer: &gtk::TextBuffer, current: &str, next: &str) {
    let old: Vec<char> = current.chars().collect();
    let new: Vec<char> = next.chars().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let middle: String = new[prefix..new.len() - suffix].iter().collect();
    buffer.begin_user_action();
    let mut start = buffer.iter_at_offset(prefix as i32);
    let mut end = buffer.iter_at_offset((old.len() - suffix) as i32);
    buffer.delete(&mut start, &mut end);
    buffer.insert(&mut start, &middle);
    buffer.end_user_action();
}

#[cfg(test)]
mod tests {
    #[test]
    fn agents_never_edit_executable_files() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let note = folder.path().join("note.md");
        std::fs::write(&note, "# Note\n").unwrap();
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(super::refuse_executable(Some(&note)).is_ok());
        assert!(super::refuse_executable(None).is_ok(), "unsaved drafts are editable");
        assert!(super::refuse_executable(Some(&folder.path().join("new.md"))).is_ok());
        let script = folder.path().join("build.md");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(super::refuse_executable(Some(&script)).is_err());
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o744)).unwrap();
        assert!(super::refuse_executable(Some(&script)).is_err());
    }
}
