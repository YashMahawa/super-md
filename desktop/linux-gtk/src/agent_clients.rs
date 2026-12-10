//! The AI agents Super MD sets up, and what each needs: the `super-md`
//! command to run, the configuration to paste (local stdio or the cloud
//! tunnel's HTTP endpoint), and the portable skill as a .zip.
use gtk::glib;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

mod skill {
    include!(concat!(env!("OUT_DIR"), "/skill_files.rs"));
}

/// One supported client.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Client {
    ClaudeCode,
    ClaudeDesktop,
    Codex,
    Antigravity,
    Gemini,
    Cursor,
}

pub(crate) const CLIENTS: [Client; 6] =
    [Client::ClaudeCode, Client::ClaudeDesktop, Client::Codex, Client::Antigravity, Client::Gemini, Client::Cursor];

impl Client {
    /// The key `super-md agent integrations` uses.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Client::ClaudeCode => "claude-code",
            Client::ClaudeDesktop => "claude-desktop",
            Client::Codex => "codex",
            Client::Antigravity => "antigravity",
            Client::Gemini => "gemini",
            Client::Cursor => "cursor",
        }
    }

    /// Product names stay untranslated.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Client::ClaudeCode => "Claude Code",
            Client::ClaudeDesktop => "Claude Desktop",
            Client::Codex => "Codex",
            Client::Antigravity => "Antigravity",
            Client::Gemini => "Gemini CLI",
            Client::Cursor => "Cursor",
        }
    }

    /// Where the local configuration goes (shown as ~/…). Claude Code's is
    /// a terminal command rather than a file.
    pub(crate) fn config_file(self) -> Option<PathBuf> {
        let home = glib::home_dir();
        match self {
            Client::ClaudeCode => None,
            Client::ClaudeDesktop => Some(glib::user_config_dir().join("Claude/claude_desktop_config.json")),
            Client::Codex => Some(home.join(".codex/config.toml")),
            Client::Antigravity => Some(home.join(".gemini/antigravity/mcp_config.json")),
            Client::Gemini => Some(home.join(".gemini/settings.json")),
            Client::Cursor => Some(home.join(".cursor/mcp.json")),
        }
    }
}

/// The private folder the live bridge advertises its sessions in.
pub(crate) fn sessions_dir() -> PathBuf {
    glib::user_data_dir().join("SuperMD/super-md/qt-studio/agent-sessions")
}

/// The `super-md` command that runs the agent tools for this install: the
/// AppImage itself, the packaged launcher (`/usr/bin/super-md` for system
/// packages), or one on PATH.
pub(crate) fn launcher() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if let (Some(image), Some(dir)) = (std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR")) {
        let image = PathBuf::from(image);
        if exe.starts_with(PathBuf::from(dir)) && image.is_file() {
            return Some(image);
        }
    }
    // The app's own binary is never the launcher: in a preview or development
    // copy it is itself named `reze`, and `reze agent runtime-status` would
    // then start the app, which opened "runtime-status" as a note.
    let own = exe.canonicalize().unwrap_or_else(|_| exe.clone());
    let not_self = |path: &Path| path.canonicalize().map(|path| path != own).unwrap_or(true);
    // `reze`, or `super-md` in a copy from before the rename to Reze.
    for name in ["reze", "super-md"] {
        let Some(beside) = crate::app_dirs::installed(name) else { continue };
        if beside.is_file() && not_self(&beside) {
            let system = Path::new("/usr/bin").join(name);
            if beside.starts_with("/usr/lib") && system.exists() {
                return Some(system);
            }
            return Some(beside);
        }
    }
    ["reze", "super-md"]
        .into_iter()
        .filter_map(glib::find_program_in_path)
        .find(|path| not_self(path))
}

/// Keep the skill copies Super MD installed into agents (recorded in
/// ~/.config/super-md/agent-integrations.json) in step with this version:
/// runs `super-md agent integrations sync-skills` in the background, which
/// only rewrites copies whose content changed.
pub(crate) fn sync_installed_skills() {
    if !crate::app_dirs::config().join("agent-integrations.json").is_file() {
        return;
    }
    let Some(launcher) = launcher() else { return };
    let spawned = gtk::gio::SubprocessLauncher::new(
        gtk::gio::SubprocessFlags::STDOUT_SILENCE | gtk::gio::SubprocessFlags::STDERR_SILENCE,
    )
    .spawn(&[launcher.as_os_str(), "agent".as_ref(), "integrations".as_ref(), "sync-skills".as_ref()]);
    if let Ok(process) = spawned {
        process.wait_async(gtk::gio::Cancellable::NONE, |_| {});
    }
}

fn shell_quote(text: &str) -> String {
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@,".contains(c)) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

fn toml_string(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

fn pretty(value: serde_json::Value) -> String {
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// What to paste to run Super MD's MCP server locally (stdio).
pub(crate) fn local_config(client: Client, launcher: &Path, sessions: &Path) -> String {
    let command = launcher.display().to_string();
    let sessions = sessions.display().to_string();
    let args = ["agent", "mcp", "--live-sessions-dir", sessions.as_str()];
    match client {
        Client::ClaudeCode => format!(
            "claude mcp add --scope user super-md -- {} agent mcp --live-sessions-dir {}",
            shell_quote(&command),
            shell_quote(&sessions)
        ),
        Client::Codex => format!(
            "[mcp_servers.super-md]\ncommand = {}\nargs = [{}]\n",
            toml_string(&command),
            args.iter().map(|arg| toml_string(arg)).collect::<Vec<_>>().join(", ")
        ),
        _ => pretty(json!({ "mcpServers": { "super-md": { "command": command, "args": args } } })),
    }
}

/// What to paste to reach Super MD through the cloud tunnel. `url` is the
/// MCP endpoint (…/mcp) for clients that send the token as a header.
pub(crate) fn remote_config(client: Client, url: &str, token: &str) -> String {
    let bearer = format!("Bearer {token}");
    match client {
        Client::ClaudeCode => format!(
            "claude mcp add --scope user --transport http super-md {} --header {}",
            shell_quote(url),
            shell_quote(&format!("Authorization: {bearer}"))
        ),
        Client::ClaudeDesktop => connector_url(url, token),
        Client::Codex => format!(
            "[mcp_servers.super-md]\nurl = {}\nhttp_headers = {{ Authorization = {} }}\n",
            toml_string(url),
            toml_string(&bearer)
        ),
        Client::Antigravity => pretty(json!({ "mcpServers": { "super-md": {
            "serverUrl": url, "headers": { "Authorization": bearer } } } })),
        Client::Gemini => pretty(json!({ "mcpServers": { "super-md": {
            "httpUrl": url, "headers": { "Authorization": bearer } } } })),
        Client::Cursor => pretty(json!({ "mcpServers": { "super-md": {
            "url": url, "headers": { "Authorization": bearer } } } })),
    }
}

/// The URL-only form for web connectors (Claude, ChatGPT): the token is a
/// secret path segment, so the whole URL is a credential.
pub(crate) fn connector_url(url: &str, token: &str) -> String {
    let base = url.trim_end_matches('/').trim_end_matches("/mcp");
    format!("{base}/s/{token}/mcp")
}

/// Write the portable skill (SKILL.md, references and image assets) as
/// a zip whose single top folder is `super-md/`, the layout Claude's skill
/// upload and Codex's `~/.codex/skills` both expect.
pub(crate) fn write_skill_zip(path: &Path) -> std::io::Result<()> {
    let temp = path.with_file_name(format!(
        ".{}.partial",
        path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()
    ));
    let result = (|| {
        let file = std::fs::File::create(&temp)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o644);
        for (name, bytes) in skill::SKILL_FILES {
            zip.start_file(format!("super-md/{name}"), options).map_err(std::io::Error::other)?;
            zip.write_all(bytes)?;
        }
        zip.finish().map_err(std::io::Error::other)?.sync_all()
    })();
    match result {
        Ok(()) => std::fs::rename(&temp, path),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_configs_parse_in_each_format() {
        let launcher = Path::new("/home/a b/.local/bin/super-md");
        let sessions = Path::new("/home/a b/.local/share/SuperMD/super-md/qt-studio/agent-sessions");
        for client in CLIENTS {
            let text = local_config(client, launcher, sessions);
            match client {
                Client::ClaudeCode => {
                    assert!(text.starts_with("claude mcp add --scope user super-md -- '/home/a b/.local/bin/super-md' agent mcp"));
                }
                Client::Codex => {
                    assert!(text.contains("[mcp_servers.super-md]"));
                    assert!(text.contains(r#"args = ["agent", "mcp", "--live-sessions-dir", "/home/a b/"#));
                }
                _ => {
                    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                    assert_eq!(value["mcpServers"]["super-md"]["command"], "/home/a b/.local/bin/super-md");
                    assert_eq!(value["mcpServers"]["super-md"]["args"][3], sessions.display().to_string());
                }
            }
        }
    }

    #[test]
    fn remote_configs_carry_the_token() {
        let url = "https://able-baker.trycloudflare.com/mcp";
        assert_eq!(connector_url(url, "TOK"), "https://able-baker.trycloudflare.com/s/TOK/mcp");
        assert_eq!(remote_config(Client::ClaudeDesktop, url, "TOK"), connector_url(url, "TOK"));
        let cursor: serde_json::Value = serde_json::from_str(&remote_config(Client::Cursor, url, "TOK")).unwrap();
        assert_eq!(cursor["mcpServers"]["super-md"]["headers"]["Authorization"], "Bearer TOK");
        let gemini: serde_json::Value = serde_json::from_str(&remote_config(Client::Gemini, url, "TOK")).unwrap();
        assert_eq!(gemini["mcpServers"]["super-md"]["httpUrl"], url);
        assert!(remote_config(Client::Codex, url, "TOK").contains(r#"http_headers = { Authorization = "Bearer TOK" }"#));
        assert!(remote_config(Client::ClaudeCode, url, "TOK").ends_with("--header 'Authorization: Bearer TOK'"));
    }

    #[test]
    fn skill_zip_has_one_folder_with_the_images() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("super-md-skill.zip");
        write_skill_zip(&path).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let names: Vec<String> = (0..zip.len()).map(|index| zip.by_index(index).unwrap().name().unwrap().to_string()).collect();
        for required in [
            "super-md/SKILL.md",
            "super-md/references/visual-authoring.md",
            "super-md/assets/study-visual-example.png",
            "super-md/assets/study-visual-example.svg",
        ] {
            assert!(names.iter().any(|name| name == required), "{required} missing from {names:?}");
        }
        assert!(names.iter().all(|name| name.starts_with("super-md/") && !name.contains("local-preferences")));
        let mut png = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name("super-md/assets/study-visual-example.png").unwrap(), &mut png).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        // Every bundled example image the skill names is in the package.
        let text: String = skill::SKILL_FILES
            .iter()
            .filter(|(name, _)| name.ends_with(".md"))
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
            .collect();
        for found in regex::Regex::new(r"assets/study-[\w.-]+\.(?:png|svg)").unwrap().find_iter(&text) {
            assert!(names.contains(&format!("super-md/{}", found.as_str())), "{} is referenced but not packaged", found.as_str());
        }
        assert!(!folder.path().join(".super-md-skill.zip.partial").exists());
    }
}
