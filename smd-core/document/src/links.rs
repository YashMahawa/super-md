//! What a link in a note may do, decided once for every platform.
//!
//! Notes are untrusted input: a downloaded note must not be able to launch
//! programs, open arbitrary files or make the computer reach out to another
//! machine (on Windows, touching `\\host\share` sends the person's NTLM
//! credentials). So link targets are an allowlist:
//!
//! - `http:` and `https:` web pages and `mailto:` addresses go to the system;
//! - `#heading` jumps within the note;
//! - relative paths (and absolute local paths or `file:` URLs naming this
//!   computer) are local files, which a host opens only when they are inside
//!   the note's folder or workspace ([`contained`]) and only when they are a
//!   note or a picture ([`local_kind`]); nothing is ever launched;
//! - every other scheme (`file://host`, `smb:`, `ms-msdt:`, custom app
//!   schemes, `javascript:`…) and every network path (`\\host\share`,
//!   `//host/share`) is blocked.

use std::path::{Path, PathBuf};

/// Longest link target considered at all.
const MAX_LINK: usize = 4096;

/// A classified link target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// `#heading` in the same note (decoded, without `#`).
    Anchor(String),
    /// An `http:` or `https:` URL with a host, unchanged.
    Web(String),
    /// A `mailto:` URL, unchanged.
    Mail(String),
    /// A local file: `path` is percent-decoded and uses `/` separators except
    /// for a Windows drive prefix; `fragment` is the decoded `#heading`.
    Local { path: String, fragment: String },
    /// Anything else: never opened, never resolved, never touched.
    Blocked,
}

/// The kinds of local file a link may open inside Reze.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalKind {
    Note,
    Picture,
}

pub const NOTE_EXTENSIONS: [&str; 6] = ["md", "markdown", "reze", "smd", "fmd", "txt"];
pub const PICTURE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp"];

/// Whether `path` names a note or a picture by its extension.
pub fn local_kind(path: &Path) -> Option<LocalKind> {
    let suffix = path.extension()?.to_str()?;
    if NOTE_EXTENSIONS.iter().any(|known| suffix.eq_ignore_ascii_case(known)) {
        Some(LocalKind::Note)
    } else if PICTURE_EXTENSIONS.iter().any(|known| suffix.eq_ignore_ascii_case(known)) {
        Some(LocalKind::Picture)
    } else {
        None
    }
}

/// `scheme:` of `href` (lowercase), if it has one. A single letter followed
/// by `:` is a Windows drive, not a scheme.
fn scheme(href: &str) -> Option<String> {
    let (scheme, _) = href.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return None;
    }
    if scheme.len() == 1 {
        return None;
    }
    Some(scheme.to_ascii_lowercase())
}

/// Percent-decoding; `None` for invalid UTF-8 or control characters.
pub fn percent_decode(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(out).ok()?;
    (!decoded.chars().any(char::is_control)).then_some(decoded)
}

/// A path that reaches another machine: `\\host\share`, `//host/share`, or
/// Windows device paths (`\\?\`, `\\.\`), with either slash.
pub fn is_network_path(path: &str) -> bool {
    let mut chars = path.chars();
    matches!((chars.next(), chars.next()), (Some('\\' | '/'), Some('\\' | '/')))
}

/// Classify a link target from a note (Markdown or HTML `href`).
pub fn classify(href: &str) -> Link {
    let href = href.trim();
    let href = href.strip_prefix('<').and_then(|rest| rest.strip_suffix('>')).unwrap_or(href);
    if href.is_empty() || href.len() > MAX_LINK || href.chars().any(char::is_control) {
        return Link::Blocked;
    }
    if let Some(fragment) = href.strip_prefix('#') {
        return match percent_decode(fragment) {
            Some(heading) if !heading.is_empty() => Link::Anchor(heading),
            _ => Link::Blocked,
        };
    }
    if let Some(scheme) = scheme(href) {
        let rest = &href[scheme.len() + 1..];
        return match scheme.as_str() {
            "http" | "https" => {
                // A host is required: `http:foo` or `http:///x` is not a page.
                let host = rest
                    .strip_prefix("//")
                    .map(|after| after.split(['/', '?', '#']).next().unwrap_or_default())
                    .unwrap_or_default();
                if host.is_empty() || host.contains('\\') {
                    Link::Blocked
                } else {
                    Link::Web(href.to_owned())
                }
            }
            "mailto" if !rest.trim().is_empty() => Link::Mail(href.to_owned()),
            "file" => file_url(rest),
            _ => Link::Blocked,
        };
    }
    local(href)
}

/// `file:` URLs only for this computer: `file:///path`, `file://localhost/path`.
fn file_url(rest: &str) -> Link {
    let Some(after) = rest.strip_prefix("//") else { return Link::Blocked };
    let (host, path) = match after.find('/') {
        Some(at) => (&after[..at], &after[at..]),
        None => return Link::Blocked,
    };
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return Link::Blocked;
    }
    // `file:///C:/notes/a.md` names drive C.
    let path = match path.strip_prefix('/') {
        Some(drive) if drive.len() >= 2 && drive.as_bytes()[0].is_ascii_alphabetic() && drive.as_bytes()[1] == b':' => drive,
        _ => path,
    };
    match local(path) {
        Link::Local { path, fragment } if Path::new(&path).is_absolute() || path.starts_with('/') || has_drive(&path) => {
            Link::Local { path, fragment }
        }
        _ => Link::Blocked,
    }
}

fn has_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn local(href: &str) -> Link {
    if is_network_path(href) {
        return Link::Blocked;
    }
    let (path, fragment) = href.split_once('#').unwrap_or((href, ""));
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let (Some(path), Some(fragment)) = (percent_decode(path), percent_decode(fragment)) else {
        return Link::Blocked;
    };
    let path = path.replace('\\', "/");
    // Decoding can reveal a network path (`%5C%5Chost`).
    if is_network_path(&path) {
        return Link::Blocked;
    }
    if path.is_empty() {
        return if fragment.is_empty() { Link::Blocked } else { Link::Anchor(fragment) };
    }
    Link::Local { path, fragment }
}

/// `candidate` canonicalized, if it exists and lies inside one of `roots`
/// (each canonicalized too). Symbolic links are followed first, so a link in
/// the workspace that points outside it does not count as inside.
pub fn contained(candidate: &Path, roots: &[&Path]) -> Option<PathBuf> {
    let text = candidate.to_string_lossy();
    if is_network_path(&text) {
        return None;
    }
    let resolved = dunce(candidate.canonicalize().ok()?);
    roots
        .iter()
        .filter(|root| !is_network_path(&root.to_string_lossy()))
        .filter_map(|root| root.canonicalize().ok().map(dunce))
        .any(|root| resolved.starts_with(&root))
        .then_some(resolved)
}

/// Windows canonical paths carry a `\\?\` prefix; compare without it.
fn dunce(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        if !rest.starts_with("UNC\\") {
            return PathBuf::from(rest);
        }
    }
    path
}

/// Resolve a [`Link::Local`] path against the note's folder (absolute paths
/// stand alone) and accept it only inside `roots` and only as a note or a
/// picture. `None` means: do not open, do not launch.
pub fn resolve_local(note_dir: &Path, path: &str, roots: &[&Path]) -> Option<(PathBuf, LocalKind)> {
    if is_network_path(path) {
        return None;
    }
    let joined = if Path::new(path).is_absolute() || has_drive(path) { PathBuf::from(path) } else { note_dir.join(path) };
    let resolved = contained(&joined, roots)?;
    if !resolved.is_file() {
        return None;
    }
    let kind = local_kind(&resolved)?;
    Some((resolved, kind))
}

/// Whether a raw HTML `href`/`src` value may stay in a note's document.
/// Pictures may also be `data:image/…` pixels.
pub fn safe_attribute_url(value: &str, picture: bool) -> bool {
    let squeezed: String = value.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    if picture && squeezed.get(..11).is_some_and(|start| start.eq_ignore_ascii_case("data:image/")) {
        return true;
    }
    !matches!(classify(&squeezed), Link::Blocked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_mail_and_anchors_are_allowed() {
        assert_eq!(classify("https://example.org/a?b#c"), Link::Web("https://example.org/a?b#c".into()));
        assert_eq!(classify("HTTP://Example.org"), Link::Web("HTTP://Example.org".into()));
        assert_eq!(classify("mailto:a@b.c"), Link::Mail("mailto:a@b.c".into()));
        assert_eq!(classify("#Part%20two"), Link::Anchor("Part two".into()));
        assert_eq!(classify("<https://x.org>"), Link::Web("https://x.org".into()));
    }

    #[test]
    fn dangerous_schemes_and_network_paths_are_blocked() {
        for href in [
            "javascript:alert(1)", " JaVaScRiPt:x", "vbscript:x", "data:text/html,x", "smb://host/share/x.md",
            "file://host/share/a.md", "file://evil.example/x.png", "ms-msdt:/id", "calculator:", "vscode://x",
            "search-ms:query=x", "ftp://host/x", "http:foo", "http:///x", "https://\\\\host", "mailto:",
            "\\\\host\\share\\a.md", "//host/share/a.md", "\\/host/a.md", "%5C%5Chost%5Cshare%5Ca.md",
            "%2F%2Fhost/a.md", "\\\\?\\C:\\x.md", "", "#", "a\u{7}b.md",
        ] {
            assert_eq!(classify(href), Link::Blocked, "{href:?}");
        }
    }

    #[test]
    fn local_paths_are_decoded_and_split() {
        assert_eq!(classify("week%202/notes.md#Intro%20one"), Link::Local { path: "week 2/notes.md".into(), fragment: "Intro one".into() });
        assert_eq!(classify("a\\b.md"), Link::Local { path: "a/b.md".into(), fragment: String::new() });
        assert_eq!(classify("../x.png?raw"), Link::Local { path: "../x.png".into(), fragment: String::new() });
        assert_eq!(classify("file:///home/a/n.md"), Link::Local { path: "/home/a/n.md".into(), fragment: String::new() });
        assert_eq!(classify("file://localhost/home/a/n.md"), Link::Local { path: "/home/a/n.md".into(), fragment: String::new() });
        assert_eq!(classify("file:///C:/notes/n.md"), Link::Local { path: "C:/notes/n.md".into(), fragment: String::new() });
        assert_eq!(classify("C:\\notes\\n.md"), Link::Local { path: "C:/notes/n.md".into(), fragment: String::new() });
    }

    #[test]
    fn only_notes_and_pictures_inside_the_roots_resolve() {
        let base = std::env::temp_dir().join(format!("smd-links-{}", std::process::id()));
        let notes = base.join("notes");
        let outside = base.join("outside");
        std::fs::create_dir_all(notes.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        for file in ["sub/a.md", "pic.png", "tool.exe", "run.sh", "app.desktop", "doc.pdf"] {
            std::fs::write(notes.join(file), "x").unwrap();
        }
        std::fs::write(outside.join("secret.md"), "x").unwrap();
        let roots = [notes.as_path()];
        let dir = notes.join("sub");
        assert_eq!(resolve_local(&dir, "a.md", &roots).map(|(_, kind)| kind), Some(LocalKind::Note));
        assert_eq!(resolve_local(&dir, "../pic.png", &roots).map(|(_, kind)| kind), Some(LocalKind::Picture));
        for blocked in ["../tool.exe", "../run.sh", "../app.desktop", "../doc.pdf", "../../outside/secret.md", "missing.md", "//host/share/a.md"] {
            assert_eq!(resolve_local(&dir, blocked, &roots), None, "{blocked}");
        }
        let absolute = outside.join("secret.md");
        assert_eq!(resolve_local(&dir, &absolute.to_string_lossy(), &roots), None);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.md"), notes.join("escape.md")).unwrap();
            assert_eq!(resolve_local(&notes, "escape.md", &roots), None, "a link out of the workspace");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn html_attributes_follow_the_same_policy() {
        assert!(safe_attribute_url("https://x.org/a.png", true));
        assert!(safe_attribute_url("data:image/png;base64,AAAA", true));
        assert!(!safe_attribute_url("data:image/png;base64,AAAA", false));
        assert!(safe_attribute_url("assets/a.png", true));
        assert!(!safe_attribute_url("\\\\host\\share\\a.png", true));
        assert!(!safe_attribute_url("file://host/a.png", true));
        assert!(!safe_attribute_url("java\tscript:alert(1)", false));
        assert!(!safe_attribute_url("smb://host/a", false));
    }
}
