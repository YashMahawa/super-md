//! Recent notes, kept like the GTK app's list: `native-gtk-recent.json` in
//! the settings folder, `[uri, pinned]` pairs, newest first, at most twelve.
//! Pinned notes stay put.

use std::path::{Path, PathBuf};

const LIMIT: usize = 12;
type Entry = (String, bool);

fn file() -> Option<PathBuf> {
    crate::theme::config_dir().map(|dir| dir.join("native-gtk-recent.json"))
}

fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

fn read(file: &Path) -> Vec<Entry> {
    std::fs::read(file).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
}

/// The remembered notes that still exist, newest first.
pub fn list() -> Vec<PathBuf> {
    let Some(file) = file() else { return Vec::new() };
    list_in(&file)
}

fn list_in(file: &Path) -> Vec<PathBuf> {
    read(file).iter().filter_map(|(uri, _)| path(uri)).filter(|path| path.is_file()).take(LIMIT).collect()
}

/// Remember `note` as the newest.
pub fn add(note: &Path) {
    let Some(file) = file() else { return };
    if let Err(error) = add_in(&file, note) {
        eprintln!("Could not save recent notes: {error}");
    }
}

fn add_in(file: &Path, note: &Path) -> std::io::Result<()> {
    let note = note.canonicalize().unwrap_or_else(|_| note.to_path_buf());
    let key = uri(&note);
    let mut entries = read(file);
    let pinned = entries.iter().find(|(uri, _)| *uri == key).is_some_and(|(_, pinned)| *pinned);
    entries.retain(|(uri, _)| *uri != key);
    let at = if pinned { 0 } else { entries.iter().take_while(|(_, pinned)| *pinned).count() };
    entries.insert(at, (key, pinned));
    entries.truncate(LIMIT.max(entries.iter().filter(|(_, pinned)| *pinned).count()));
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = file.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec(&entries).unwrap_or_default())?;
    std::fs::rename(temporary, file)
}

/// Forget every note that is not pinned.
pub fn clear() {
    let Some(file) = file() else { return };
    let mut entries = read(&file);
    entries.retain(|(_, pinned)| *pinned);
    let _ = std::fs::write(&file, serde_json::to_vec(&entries).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_round_trip_spaces_and_unicode() {
        let note = Path::new("/Users/a/Sem 3/DSA quiz #3 — notes.smd");
        assert_eq!(path(&uri(note)).as_deref(), Some(note));
        assert!(uri(note).starts_with("file:///Users/a/Sem%203/"));
    }

    #[test]
    fn newest_first_without_duplicates_and_pins_stay() {
        let dir = std::env::temp_dir().join(format!("reze-mac-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("recent.json");
        let notes: Vec<_> = (0..3).map(|i| dir.join(format!("n{i}.md"))).collect();
        for note in &notes {
            std::fs::write(note, "x").unwrap();
        }
        let pinned = (uri(&notes[2].canonicalize().unwrap()), true);
        std::fs::write(&file, serde_json::to_vec(&vec![pinned]).unwrap()).unwrap();
        add_in(&file, &notes[0]).unwrap();
        add_in(&file, &notes[1]).unwrap();
        add_in(&file, &notes[0]).unwrap();
        let names: Vec<_> = list_in(&file).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["n2.md", "n0.md", "n1.md"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
