use gtk::{gdk, gio, glib, prelude::*};
use serde_json::Value;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct Placement {
    socket: PathBuf,
    workspace: String,
}

impl Placement {
    pub(super) async fn at_pointer() -> Option<Self> {
        if !std::env::var("XDG_CURRENT_DESKTOP")
            .ok()?
            .split(':')
            .any(|desktop| desktop.eq_ignore_ascii_case("Hyprland"))
            || gdk::Display::default()?.type_().name() != "GdkWaylandDisplay"
        {
            return None;
        }
        let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        if !valid_name(&signature) || matches!(signature.as_str(), "." | "..") {
            return None;
        }
        let socket = glib::user_runtime_dir()
            .join("hypr")
            .join(signature)
            .join(".socket.sock");
        gio::spawn_blocking(move || {
            let cursor = json_request(&socket, "j/cursorpos")?;
            let monitors = json_request(&socket, "j/monitors")?;
            let workspace = workspace_at(&monitors, cursor["x"].as_f64()?, cursor["y"].as_f64()?)?;
            Some(Self { socket, workspace })
        })
        .await
        .ok()
        .flatten()
    }

    pub(super) fn place(self, window: &gtk::ApplicationWindow) {
        let original = window.title();
        let marker = format!("Super MD GTK {}", glib::uuid_string_random());
        window.set_title(Some(&marker));
        let target = window.downgrade();
        glib::spawn_future_local(async move {
            let match_title = marker.clone();
            let _ = gio::spawn_blocking(move || self.place_when_mapped(&match_title)).await;
            if let Some(window) = target.upgrade() {
                if window.title().as_deref() == Some(marker.as_str()) {
                    window.set_title(original.as_deref());
                }
            }
        });
    }

    fn place_when_mapped(&self, title: &str) {
        let pid = u64::from(std::process::id());
        for _ in 0..10 {
            let Some(data) = json_request(&self.socket, "j/clients") else {
                return;
            };
            let Some(clients) = data.as_array() else {
                return;
            };
            if let Some(client) = clients.iter().find(|client| {
                client["pid"].as_u64() == Some(pid) && client["title"].as_str() == Some(title)
            }) {
                if workspace_selector(&client["workspace"]).as_deref() == Some(&self.workspace) {
                    return;
                }
                let Some(address) = client["address"].as_str().filter(|address| {
                    address.strip_prefix("0x").is_some_and(|hex| {
                        !hex.is_empty() && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                }) else {
                    return;
                };
                let workspace = &self.workspace;
                let command = format!(
                    "/dispatch hl.dsp.window.move({{window=\"address:{address}\",workspace=\"{workspace}\",follow=false}})"
                );
                if !request(&self.socket, &command).is_some_and(|reply| reply.trim() == "ok") {
                    request(
                        &self.socket,
                        &format!("/dispatch movetoworkspacesilent {workspace},address:{address}"),
                    );
                }
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

fn request(socket: &Path, command: &str) -> Option<String> {
    let mut stream = UnixStream::connect(socket).ok()?;
    let timeout = Some(Duration::from_millis(150));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;
    stream.write_all(command.as_bytes()).ok()?;
    let mut response = String::new();
    stream
        .take(4 * 1024 * 1024)
        .read_to_string(&mut response)
        .ok()?;
    Some(response)
}

fn json_request(socket: &Path, command: &str) -> Option<Value> {
    serde_json::from_str(&request(socket, command)?).ok()
}

fn workspace_at(monitors: &Value, x: f64, y: f64) -> Option<String> {
    monitors.as_array()?.iter().find_map(|monitor| {
        let scale = monitor["scale"].as_f64()?;
        let (mut width, mut height) = (monitor["width"].as_f64()?, monitor["height"].as_f64()?);
        if monitor["transform"].as_u64()? % 2 == 1 {
            std::mem::swap(&mut width, &mut height);
        }
        let (left, top) = (monitor["x"].as_f64()?, monitor["y"].as_f64()?);
        if scale <= 0.0
            || !(left..left + width / scale).contains(&x)
            || !(top..top + height / scale).contains(&y)
        {
            return None;
        }
        workspace_selector(&monitor["specialWorkspace"])
            .or_else(|| workspace_selector(&monitor["activeWorkspace"]))
    })
}

fn workspace_selector(value: &Value) -> Option<String> {
    let name = value["name"].as_str().unwrap_or("");
    if let Some(special) = name.strip_prefix("special:") {
        return valid_name(special).then(|| name.to_owned());
    }
    if let Some(id) = value["id"].as_i64().filter(|id| *id > 0) {
        return Some(id.to_string());
    }
    valid_name(name).then(|| format!("name:{name}"))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_workspace_at_the_drop_on_scaled_and_rotated_outputs() {
        let monitors = serde_json::json!([
            { "x": 0, "y": 0, "width": 1920, "height": 1080, "transform": 0, "scale": 1,
              "activeWorkspace": {"id": 1, "name": "1"}, "specialWorkspace": {"name": ""} },
            { "x": 1920, "y": -100, "width": 2400, "height": 1200, "transform": 1, "scale": 2,
              "activeWorkspace": {"id": 3, "name": "3"}, "specialWorkspace": {"name": "special:notes"} }
        ]);
        assert_eq!(workspace_at(&monitors, 1919.0, 30.0).as_deref(), Some("1"));
        assert_eq!(
            workspace_at(&monitors, 2200.0, -50.0).as_deref(),
            Some("special:notes")
        );
        assert_eq!(workspace_at(&monitors, 2550.0, 10.0), None);
        assert_eq!(
            workspace_selector(&serde_json::json!({"name": "special:bad\"name"})),
            None
        );
    }

    #[test]
    fn placement_dispatches_only_for_the_new_window_in_this_process() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("compositor.sock");
        let server = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        server.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let connect = || {
                for _ in 0..100 {
                    match server.accept() {
                        Ok((stream, _)) => {
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(Duration::from_millis(500)))
                                .unwrap();
                            return stream;
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("{error}"),
                    }
                }
                panic!("window placement did not contact the compositor");
            };
            let clients = serde_json::json!([
                {"address": "0x11", "pid": std::process::id(), "title": "Other note"},
                {"address": "0x22", "pid": 0, "title": "Detached"},
                {"address": "0x33", "pid": std::process::id(), "title": "Detached",
                 "workspace": {"id": 1, "name": "1"}}
            ]);
            let mut stream = connect();
            let mut command = [0; 9];
            stream.read_exact(&mut command).unwrap();
            assert_eq!(&command, b"j/clients");
            stream.write_all(clients.to_string().as_bytes()).unwrap();
            drop(stream);
            let mut stream = connect();
            let expected = b"/dispatch hl.dsp.window.move({window=\"address:0x33\",workspace=\"3\",follow=false})";
            let mut command = vec![0; expected.len()];
            stream.read_exact(&mut command).unwrap();
            assert_eq!(command, expected);
            stream.write_all(b"ok").unwrap();
        });
        Placement {
            socket,
            workspace: "3".into(),
        }
        .place_when_mapped("Detached");
        worker.join().unwrap();
    }
}
