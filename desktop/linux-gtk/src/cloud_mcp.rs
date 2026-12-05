//! Cloud MCP: reach the notes open in this window from web and phone
//! agents without a Super MD server. Two local processes do the work:
//!
//! * the Super MD MCP server over streamable HTTP on a loopback port
//!   (`super-md agent mcp --transport streamable-http --tunnel …`), which
//!   requires a private token on every request, and
//! * `cloudflared`, which publishes that port: a free Quick Tunnel
//!   (`cloudflared tunnel --url`, a new trycloudflare.com address each
//!   time) or the person's own named tunnel (a stable hostname).
//!
//! Off by default and never started automatically. Both processes die with
//! the app (PR_SET_PDEATHSIG) and are stopped when it quits.
use crate::i18n::tr;
use gtk::glib;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The port a named tunnel's public hostname points at.
pub(crate) const NAMED_PORT: u16 = 8765;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Quick,
    Named,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Status {
    Off,
    Starting(String),
    /// `url` is the MCP endpoint, ending in /mcp.
    Online { url: String },
    Failed(String),
}

#[derive(Default)]
struct State {
    status: Option<Status>,
    generation: u64,
    children: Vec<Child>,
    last_error: String,
    listeners: Vec<Box<dyn Fn(&Status) -> bool>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub(crate) fn status() -> Status {
    STATE.with(|state| state.borrow().status.clone().unwrap_or(Status::Off))
}

/// Call `listener` on every status change while it returns true.
pub(crate) fn subscribe(listener: impl Fn(&Status) -> bool + 'static) {
    STATE.with(|state| state.borrow_mut().listeners.push(Box::new(listener)));
}

fn set_status(status: Status) {
    let listeners = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.status = Some(status.clone());
        std::mem::take(&mut state.listeners)
    });
    let kept: Vec<_> = listeners.into_iter().filter(|listener| listener(&status)).collect();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let added = std::mem::take(&mut state.listeners);
        state.listeners = kept;
        state.listeners.extend(added);
    });
}

// ── Settings and secrets ───────────────────────────────────────────────────

fn settings() -> glib::KeyFile {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file
}

pub(crate) fn mode() -> Mode {
    match settings().string("Agent", "CloudMode").map(|value| value.to_string()).as_deref() {
        Ok("named") => Mode::Named,
        _ => Mode::Quick,
    }
}

pub(crate) fn set_mode(mode: Mode) {
    crate::fonts::update_settings(|file| {
        file.set_string("Agent", "CloudMode", if mode == Mode::Named { "named" } else { "quick" })
    });
}

pub(crate) fn hostname() -> String {
    settings().string("Agent", "CloudHostname").map(|value| value.to_string()).unwrap_or_default()
}

pub(crate) fn set_hostname(host: &str) {
    let host = host.trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
    crate::fonts::update_settings(|file| file.set_string("Agent", "CloudHostname", &host));
}

/// A plain DNS hostname (what the MCP server's --public-host accepts).
pub(crate) fn valid_hostname(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        && labels.last().is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_lowercase()))
}

fn private_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let dir = glib::user_data_dir().join("super-md/cloud-mcp");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

fn write_secret(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let temp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&temp);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temp, path)
}

fn random_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, bytes))
}

fn token_path() -> std::io::Result<PathBuf> {
    Ok(private_dir()?.join("token"))
}

/// The access token every request must carry; made on first use and kept,
/// so pasted agent configs stay valid until it is replaced.
pub(crate) fn token() -> std::io::Result<String> {
    let path = token_path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) if text.trim().len() >= 32 => Ok(text.trim().to_owned()),
        _ => {
            let token = random_token()?;
            write_secret(&path, &token)?;
            Ok(token)
        }
    }
}

/// Replace the token: every agent configured with the old one loses access.
pub(crate) fn new_token() -> std::io::Result<String> {
    let token = random_token()?;
    write_secret(&token_path()?, &token)?;
    Ok(token)
}

fn tunnel_token_path() -> std::io::Result<PathBuf> {
    Ok(private_dir()?.join("tunnel-token"))
}

pub(crate) fn has_tunnel_token() -> bool {
    tunnel_token_path().ok().and_then(|path| std::fs::read_to_string(path).ok()).is_some_and(|text| !text.trim().is_empty())
}

pub(crate) fn set_tunnel_token(text: &str) -> std::io::Result<()> {
    // The dashboard shows `cloudflared … run --token TOKEN`; keep the token.
    let token = text.split_whitespace().last().unwrap_or_default();
    write_secret(&tunnel_token_path()?, token)
}

/// The cloudflared to run: PATH, then ~/.local/bin.
pub(crate) fn cloudflared() -> Option<PathBuf> {
    glib::find_program_in_path("cloudflared").or_else(|| {
        let local = glib::home_dir().join(".local/bin/cloudflared");
        local.is_file().then_some(local)
    })
}

// ── Processes ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Server,
    Tunnel,
}

/// The public quick-tunnel address in a cloudflared log line.
pub(crate) fn quick_tunnel_url(line: &str) -> Option<String> {
    let at = line.find("https://")?;
    let candidate: String = line[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-'))
        .collect();
    let host = candidate.strip_prefix("https://")?.trim_end_matches('/');
    let name = host.strip_suffix(".trycloudflare.com")?;
    (!name.is_empty() && name != "api" && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then(|| format!("https://{host}"))
}

fn spawn(mut command: Command) -> std::io::Result<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // SAFETY: prctl is async-signal-safe; the child dies with the app.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    command.spawn()
}

/// Forward a child's stderr lines to the GTK thread.
fn watch(child: &mut Child, generation: u64, source: Source) {
    let Some(stderr) = child.stderr.take() else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            glib::MainContext::default().invoke(move || on_line(generation, source, &line));
        }
        glib::MainContext::default().invoke(move || on_exit(generation, source));
    });
}

fn current(generation: u64) -> bool {
    STATE.with(|state| state.borrow().generation == generation)
}

fn on_line(generation: u64, source: Source, line: &str) {
    if !current(generation) {
        return;
    }
    let lower = line.to_ascii_lowercase();
    if source == Source::Server && line.contains("setting up the MCP runtime") {
        set_status(Status::Starting(tr("Setting up the MCP runtime (first time only)…").to_owned()));
    }
    if lower.contains("error") || lower.contains(" err ") || line.starts_with("Super MD MCP server:") || line.starts_with("super-md:") {
        let clean = line.split_once(" ERR ").map_or(line, |(_, rest)| rest).trim();
        STATE.with(|state| state.borrow_mut().last_error = clean.chars().take(240).collect());
    }
    if source != Source::Tunnel || matches!(status(), Status::Online { .. }) {
        return;
    }
    match mode() {
        Mode::Quick => {
            if let Some(url) = quick_tunnel_url(line) {
                set_status(Status::Online { url: format!("{url}/mcp") });
            }
        }
        Mode::Named => {
            if line.contains("Registered tunnel connection") {
                set_status(Status::Online { url: format!("https://{}/mcp", hostname()) });
            }
        }
    }
}

fn on_exit(generation: u64, source: Source) {
    if !current(generation) {
        return;
    }
    let detail = STATE.with(|state| state.borrow().last_error.clone());
    let message = match source {
        Source::Server => tr("The Super MD MCP server stopped."),
        Source::Tunnel => tr("cloudflared stopped."),
    };
    stop_processes();
    set_status(Status::Failed(if detail.is_empty() { message.to_owned() } else { format!("{message} {detail}") }));
}

fn stop_processes() {
    let children = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.generation += 1;
        std::mem::take(&mut state.children)
    });
    for mut child in children {
        // SIGTERM lets cloudflared unregister its connections promptly.
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
        }
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

/// Stop both processes.
pub(crate) fn stop() {
    stop_processes();
    if status() != Status::Off {
        set_status(Status::Off);
    }
}

fn fail(message: String) {
    stop_processes();
    set_status(Status::Failed(message));
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Start the MCP server, then the tunnel once the server listens.
pub(crate) fn start() {
    stop_processes();
    let generation = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.last_error.clear();
        state.generation
    });
    set_status(Status::Starting(tr("Starting the MCP server…").to_owned()));
    let Some(launcher) = crate::agent_clients::launcher() else {
        return fail(tr("The super-md command was not found. Install Super MD with its command-line tools first.").to_owned());
    };
    let Some(cloudflared) = cloudflared() else {
        return fail(tr("cloudflared is not installed. See the guide for how to get it.").to_owned());
    };
    let mode = mode();
    let host = hostname();
    if mode == Mode::Named && (!valid_hostname(&host) || !has_tunnel_token()) {
        return fail(tr("Enter the tunnel's public hostname and token first.").to_owned());
    }
    // Agents reach the open tabs through Live Agent Access.
    if !crate::agent_bridge::is_running() {
        crate::fonts::update_settings(|file| file.set_boolean("Agent", "LiveAccess", true));
        if let Err(error) = crate::agent_bridge::set_enabled(true) {
            return fail(trf!("Live Agent Access could not start: {error}", error = error));
        }
    }
    let prepared = (|| -> std::io::Result<(PathBuf, u16)> {
        let _ = token()?;
        let port = if mode == Mode::Named { NAMED_PORT } else { free_port()? };
        Ok((token_path()?, port))
    })();
    let (token_file, port) = match prepared {
        Ok(value) => value,
        Err(error) => return fail(error.to_string()),
    };
    let mut server = Command::new(&launcher);
    server.args(["agent", "mcp", "--transport", "streamable-http", "--host", "127.0.0.1", "--path-token", "--tunnel"]);
    server.arg("--port").arg(port.to_string()).arg("--token-file").arg(&token_file);
    server.arg("--live-sessions-dir").arg(crate::agent_clients::sessions_dir());
    if mode == Mode::Named {
        server.arg("--public-host").arg(&host);
    }
    let mut child = match spawn(server) {
        Ok(child) => child,
        Err(error) => return fail(trf!("Could not start the MCP server: {error}", error = error)),
    };
    watch(&mut child, generation, Source::Server);
    STATE.with(|state| state.borrow_mut().children.push(child));
    // Wait for the port (the first start may install the MCP runtime).
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(300);
        let ready = loop {
            if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok() {
                break true;
            }
            if Instant::now() > deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(250));
        };
        glib::MainContext::default().invoke(move || {
            if !current(generation) {
                return;
            }
            if !ready {
                return fail(tr("The MCP server did not start in time.").to_owned());
            }
            start_tunnel(generation, &cloudflared, mode, port);
        });
    });
}

fn start_tunnel(generation: u64, cloudflared: &std::path::Path, mode: Mode, port: u16) {
    set_status(Status::Starting(tr("Opening the Cloudflare tunnel…").to_owned()));
    let mut command = Command::new(cloudflared);
    // An existing ~/.cloudflared/config.yml must not redirect the tunnel.
    command.args(["tunnel", "--no-autoupdate", "--config", "/dev/null"]);
    match mode {
        Mode::Quick => {
            let origin = format!("127.0.0.1:{port}");
            command.arg("--url").arg(format!("http://{origin}")).arg("--http-host-header").arg(origin);
        }
        Mode::Named => {
            let token = tunnel_token_path().and_then(std::fs::read_to_string).unwrap_or_default();
            // From the environment, not argv, so other users cannot read it.
            command.arg("run").env("TUNNEL_TOKEN", token.trim());
        }
    }
    match spawn(command) {
        Ok(mut child) => {
            watch(&mut child, generation, Source::Tunnel);
            STATE.with(|state| state.borrow_mut().children.push(child));
        }
        Err(error) => fail(trf!("Could not start cloudflared: {error}", error = error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_quick_tunnel_address() {
        let line = "2026-12-05T06:00:00Z INF |  https://able-baker-charlie.trycloudflare.com                    |";
        assert_eq!(quick_tunnel_url(line).as_deref(), Some("https://able-baker-charlie.trycloudflare.com"));
        assert_eq!(quick_tunnel_url("INF Requesting new quick Tunnel on https://api.trycloudflare.com..."), None);
        assert_eq!(quick_tunnel_url("see https://developers.cloudflare.com/cloudflare-one"), None);
        assert_eq!(quick_tunnel_url("https://evil.trycloudflare.com.example.org"), None);
    }

    #[test]
    fn hostnames_are_plain_dns_names() {
        assert!(valid_hostname("notes.example.com"));
        assert!(valid_hostname("a-b.c.example.co"));
        for bad in ["", "localhost", "notes.example.com/mcp", "-a.example.com", "a..com", "Notes.Example.com", "x.c0m"] {
            assert!(!valid_hostname(bad), "{bad}");
        }
    }
}
