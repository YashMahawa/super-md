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
//! A quick tunnel is the one-button default: when cloudflared is missing,
//! `super-md agent cloudflared --install` downloads Cloudflare's checksummed
//! static binary into ~/.local/share/super-md/bin (no sudo); the CLI's
//! `agent mcp --quick-tunnel` uses the same lookup and install.
//!
//! Off by default and never started automatically. Every child runs in its
//! own process group, dies with the app (PR_SET_PDEATHSIG) and is stopped,
//! group and all, when it quits. Quick-tunnel addresses change every run, so
//! the last one is remembered only to say it has gone.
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
    /// A step to show, and its progress (0–1) when it is measurable.
    Starting(String, Option<f64>),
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
    /// The quick-tunnel address, until its first connection registers.
    pending_url: Option<String>,
    listeners: Vec<Box<dyn Fn(&Status) -> bool>>,
    /// The link started Live Agent Access itself (the person had it off), so
    /// the link must stop it again when it ends.
    owns_bridge: bool,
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

/// Whether the access token is part of the link (`/s/TOKEN/mcp`), so
/// URL-only connectors (claude.ai, ChatGPT) work. Requests always need the
/// token; with this off it travels only in the Authorization header.
pub(crate) fn token_in_link() -> bool {
    settings().boolean("Agent", "CloudTokenInLink").unwrap_or(true)
}

pub(crate) fn set_token_in_link(on: bool) {
    crate::fonts::update_settings(|file| file.set_boolean("Agent", "CloudTokenInLink", on));
}

/// The quick-tunnel address that was online when Super MD last quit (it
/// stops working then); empty after a stop or a new link.
pub(crate) fn expired_quick_url() -> Option<String> {
    let url = settings().string("Agent", "CloudLastQuickUrl").map(|value| value.to_string()).unwrap_or_default();
    (!url.is_empty() && status() == Status::Off).then_some(url)
}

fn remember_quick_url(url: &str) {
    crate::fonts::update_settings(|file| file.set_string("Agent", "CloudLastQuickUrl", url));
}

/// The link to paste: the MCP URL, with the token inside when enabled.
pub(crate) fn share_link(url: &str) -> String {
    match (token_in_link(), token()) {
        (true, Ok(token)) => crate::agent_clients::connector_url(url, &token),
        _ => url.to_owned(),
    }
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
    let dir = crate::app_dirs::data().join("cloud-mcp");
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

/// Where cloudflared may be, in the order desktop/cloudflared_setup.py
/// searches: PATH (or SUPERMD_CLOUDFLARED_SEARCH_PATH, for tests),
/// ~/.local/bin, then the folder Super MD installs it into.
fn cloudflared_candidates() -> Vec<PathBuf> {
    let search = std::env::var_os("SUPERMD_CLOUDFLARED_SEARCH_PATH").or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    let mut found: Vec<PathBuf> =
        std::env::split_paths(&search).filter(|dir| !dir.as_os_str().is_empty()).map(|dir| dir.join("cloudflared")).collect();
    found.push(glib::home_dir().join(".local/bin/cloudflared"));
    found.push(crate::app_dirs::data().join("bin/cloudflared"));
    found
}

/// The cloudflared to run, if one is installed.
pub(crate) fn cloudflared() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    cloudflared_candidates()
        .into_iter()
        .find(|path| std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0))
}

// ── Processes ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Server,
    Tunnel,
}

/// Seconds between cloudflared's first registered connection and public
/// DNS answering for a new trycloudflare.com name (measured under 1.5 s).
/// Showing the link earlier invites a resolver to cache "no such host".
const QUICK_DNS_DELAY: Duration = Duration::from_millis(2500);
/// How long a quick tunnel may take to get an address and connect.
const QUICK_TUNNEL_TIMEOUT: Duration = Duration::from_secs(45);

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

fn spawn(mut command: Command, stdout: bool) -> std::io::Result<Child> {
    command.stdin(Stdio::null()).stdout(if stdout { Stdio::piped() } else { Stdio::null() }).stderr(Stdio::piped());
    // SAFETY: setpgid and prctl are async-signal-safe. Its own process
    // group lets stop() end helpers too (pip, the installer); the child
    // dies with the app even if the app is killed.
    unsafe {
        command.pre_exec(|| {
            libc::setpgid(0, 0);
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
        set_status(Status::Starting(tr("Setting up the MCP runtime (first time only)…").to_owned(), None));
    }
    if lower.contains("error") || lower.contains(" err ") || line.starts_with("Super MD MCP server:") || line.starts_with("super-md:") || line.starts_with("reze:") {
        let clean = line.split_once(" ERR ").map_or(line, |(_, rest)| rest).trim();
        STATE.with(|state| state.borrow_mut().last_error = clean.chars().take(240).collect());
    }
    if source != Source::Tunnel || matches!(status(), Status::Online { .. }) {
        return;
    }
    match mode() {
        Mode::Quick => {
            if let Some(url) = quick_tunnel_url(line) {
                STATE.with(|state| {
                    state.borrow_mut().pending_url.get_or_insert(url);
                });
                set_status(Status::Starting(tr("Connecting to Cloudflare…").to_owned(), Some(0.8)));
            }
            let pending = STATE.with(|state| state.borrow().pending_url.clone());
            if let (Some(url), true) = (pending, line.contains("Registered tunnel connection")) {
                STATE.with(|state| state.borrow_mut().pending_url = None);
                set_status(Status::Starting(tr("Publishing the link…").to_owned(), Some(0.92)));
                glib::timeout_add_local_once(QUICK_DNS_DELAY, move || {
                    if current(generation) {
                        remember_quick_url(&url);
                        set_status(Status::Online { url: format!("{url}/mcp") });
                    }
                });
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
        Source::Server => tr("The Reze MCP server stopped."),
        Source::Tunnel => tr("cloudflared stopped."),
    };
    stop_processes();
    set_status(Status::Failed(match (source, readable_tunnel_error(&detail)) {
        (Source::Tunnel, Some(reason)) => reason.to_owned(),
        _ if detail.is_empty() => message.to_owned(),
        _ => format!("{message} {detail}"),
    }));
}

/// A plain-language reason for common cloudflared failures.
pub(crate) fn readable_tunnel_error(detail: &str) -> Option<&'static str> {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("429") || lower.contains("too many requests") {
        Some(tr("Cloudflare is limiting new quick tunnels from this network. Wait a few minutes and try again."))
    } else if ["no such host", "network is unreachable", "dial tcp", "i/o timeout", "connection refused", "failed to request quick tunnel"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        Some(tr("Could not reach Cloudflare. Check your internet connection and try again."))
    } else {
        None
    }
}

fn stop_processes() {
    let children = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.generation += 1;
        std::mem::take(&mut state.children)
    });
    for mut child in children {
        // SIGTERM lets cloudflared unregister its connections promptly; the
        // group (the child's own, see spawn) includes anything it started.
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGTERM);
        }
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.wait();
        });
    }
}

/// Stop and forget the link: the person ended it on purpose.
pub(crate) fn stop_by_user() {
    remember_quick_url("");
    stop();
}

/// Stop both processes (also on quit, when the link is remembered as gone).
pub(crate) fn stop() {
    stop_processes();
    release_bridge();
    if status() != Status::Off {
        set_status(Status::Off);
    }
}

fn fail(message: String) {
    stop_processes();
    release_bridge();
    set_status(Status::Failed(message));
}

/// Start the local bridge for the link without turning the person's Live
/// Agent Access setting on. Returns whether the link now owns the bridge.
fn claim_bridge_with(running: bool, enable: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
    if running {
        return Ok(false);
    }
    enable().map(|()| true)
}

/// A bridge the link started stops with the link, unless the person has since
/// turned Live Agent Access on themselves. Its discovery token goes with it.
fn release_bridge_with(owned: bool, user_enabled: bool, stop: impl FnOnce()) {
    if owned && !user_enabled {
        stop();
    }
}

fn release_bridge() {
    let owned = STATE.with(|state| std::mem::take(&mut state.borrow_mut().owns_bridge));
    release_bridge_with(owned, crate::agent_bridge::enabled_setting(), crate::agent_bridge::stop);
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Make sure cloudflared exists (installing it if needed), start the MCP
/// server, then the tunnel once the server listens. All waiting happens on
/// worker threads; the GTK thread only receives status updates.
pub(crate) fn start() {
    stop_processes();
    let generation = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.last_error.clear();
        state.pending_url = None;
        state.generation
    });
    set_status(Status::Starting(tr("Checking cloudflared…").to_owned(), Some(0.05)));
    let Some(launcher) = crate::agent_clients::launcher() else {
        return fail(tr("The reze command was not found. Install Reze with its command-line tools first.").to_owned());
    };
    let mode = mode();
    if mode == Mode::Named && (!valid_hostname(&hostname()) || !has_tunnel_token()) {
        return fail(tr("Enter the tunnel's public hostname and token first.").to_owned());
    }
    match cloudflared() {
        Some(cloudflared) => start_server(generation, launcher, cloudflared, mode),
        None => install_cloudflared(generation, launcher, mode),
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0}", bytes as f64 / 1_048_576.0)
}

/// Run `super-md agent cloudflared --install --progress`: it downloads the
/// official binary into ~/.local/share/super-md/bin and verifies it.
fn install_cloudflared(generation: u64, launcher: PathBuf, mode: Mode) {
    set_status(Status::Starting(tr("Downloading cloudflared from Cloudflare…").to_owned(), Some(0.0)));
    let mut command = Command::new(&launcher);
    command.args(["agent", "cloudflared", "--install", "--progress"]);
    let mut child = match spawn(command, true) {
        Ok(child) => child,
        Err(error) => return fail(trf!("Could not start the cloudflared installer: {error}", error = error)),
    };
    let (stderr, stdout) = (child.stderr.take(), child.stdout.take());
    STATE.with(|state| state.borrow_mut().children.push(child));
    if let Some(stderr) = stderr {
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut parts = line.split_whitespace();
                let (Some("progress"), Some(done), Some(total)) = (parts.next(), parts.next(), parts.next()) else { continue };
                let (Ok(done), Ok(total)) = (done.parse::<u64>(), total.parse::<u64>()) else { continue };
                glib::MainContext::default().invoke(move || {
                    if !current(generation) {
                        return;
                    }
                    let text = if total > 0 {
                        trf!("Downloading cloudflared: {done} of {total} MB", done = megabytes(done), total = megabytes(total))
                    } else {
                        trf!("Downloading cloudflared: {done} MB", done = megabytes(done))
                    };
                    set_status(Status::Starting(text, (total > 0).then(|| done as f64 / total as f64)));
                });
            }
        });
    }
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_string(&mut text);
        }
        glib::MainContext::default().invoke(move || {
            if !current(generation) {
                return;
            }
            let reply: serde_json::Value = serde_json::from_str(text.trim()).unwrap_or_default();
            if reply["ok"] == true {
                if let Some(path) = reply["path"].as_str() {
                    return start_server(generation, launcher, PathBuf::from(path), mode);
                }
            }
            fail(match reply["error"]["message"].as_str() {
                Some(message) => trf!("Could not install cloudflared: {reason}", reason = message),
                None => tr("Could not install cloudflared. Check your internet connection and try again.").to_owned(),
            });
        });
    });
}

fn start_server(generation: u64, launcher: PathBuf, cloudflared: PathBuf, mode: Mode) {
    set_status(Status::Starting(tr("Starting the MCP server…").to_owned(), Some(0.3)));
    // Agents reach the open tabs through Live Agent Access. The link runs
    // the bridge only while it is up; the saved setting stays the person's.
    match claim_bridge_with(crate::agent_bridge::is_running(), || crate::agent_bridge::set_enabled(true)) {
        Ok(true) => STATE.with(|state| state.borrow_mut().owns_bridge = true),
        Ok(false) => {}
        Err(error) => return fail(trf!("Live Agent Access could not start: {error}", error = error)),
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
    server.args(["agent", "mcp", "--transport", "streamable-http", "--host", "127.0.0.1", "--tunnel"]);
    // claude.ai and ChatGPT connectors take only a URL: the token rides in it.
    if token_in_link() {
        server.arg("--path-token");
    }
    server.arg("--port").arg(port.to_string()).arg("--token-file").arg(&token_file);
    server.arg("--live-sessions-dir").arg(crate::agent_clients::sessions_dir());
    if mode == Mode::Named {
        server.arg("--public-host").arg(hostname());
    }
    let mut child = match spawn(server, false) {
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
            std::thread::sleep(Duration::from_millis(150));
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
    set_status(Status::Starting(tr("Opening the Cloudflare tunnel…").to_owned(), Some(0.55)));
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
    match spawn(command, false) {
        Ok(mut child) => {
            watch(&mut child, generation, Source::Tunnel);
            STATE.with(|state| state.borrow_mut().children.push(child));
            if mode == Mode::Quick {
                glib::timeout_add_local_once(QUICK_TUNNEL_TIMEOUT, move || {
                    if current(generation) && matches!(status(), Status::Starting(..)) {
                        let detail = STATE.with(|state| state.borrow().last_error.clone());
                        fail(readable_tunnel_error(&detail).unwrap_or(tr("Cloudflare did not answer in time. Try again.")).to_owned());
                    }
                });
            }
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
    fn the_link_stops_only_the_bridge_it_started() {
        use std::cell::Cell;
        // Off before the link: the link starts it, owns it, and stops it.
        let started = Cell::new(false);
        let owned = claim_bridge_with(false, || {
            started.set(true);
            Ok(())
        });
        assert_eq!(owned, Ok(true));
        assert!(started.get());
        let stopped = Cell::new(false);
        release_bridge_with(true, false, || stopped.set(true));
        assert!(stopped.get(), "ending the link revokes the bridge token it created");
        // Already on (the person's choice): the link neither owns nor stops it.
        assert_eq!(claim_bridge_with(true, || panic!("must not restart a running bridge")), Ok(false));
        release_bridge_with(false, true, || panic!("must not stop the person's bridge"));
        // The person turned it on while the link ran: it stays on.
        release_bridge_with(true, true, || panic!("must not stop a bridge the person enabled"));
        assert_eq!(claim_bridge_with(false, || Err("no".into())), Err("no".to_owned()));
    }

    #[test]
    fn cloudflared_failures_read_plainly() {
        let offline = "failed to request quick Tunnel: Post \"https://api.trycloudflare.com/tunnel\": dial tcp: lookup api.trycloudflare.com: no such host";
        assert!(readable_tunnel_error(offline).is_some_and(|text| text.contains("internet")));
        assert!(readable_tunnel_error("429 Too Many Requests").is_some_and(|text| text.contains("minutes")));
        assert_eq!(readable_tunnel_error("some other problem"), None);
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
