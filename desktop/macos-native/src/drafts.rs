//! Unsaved edits kept beside the settings, so a crash or a forced quit does
//! not lose them: every note with unsaved changes, by its path (or
//! `untitled:<n>`), written a moment after each edit and cleared on a clean
//! quit. The next launch brings them back as unsaved tabs, as GTK and
//! Windows do.

use std::path::{Path, PathBuf};

const FILE: &str = "drafts.json";

fn file() -> Option<PathBuf> {
    crate::theme::config_dir().map(|dir| dir.join(FILE))
}

/// Replace the kept drafts with `drafts` (none removes the file).
pub fn write(drafts: &[(String, String)]) {
    if let Some(path) = file() {
        let _ = write_to(&path, drafts);
    }
}

fn write_to(path: &Path, drafts: &[(String, String)]) -> std::io::Result<()> {
    if drafts.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let map: serde_json::Map<String, serde_json::Value> =
        drafts.iter().map(|(key, text)| (key.clone(), serde_json::Value::String(text.clone()))).collect();
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, serde_json::Value::Object(map).to_string())?;
    std::fs::rename(&partial, path)
}

/// The drafts the last session left, path notes first.
pub fn read() -> Vec<(String, String)> {
    file().map(|path| read_from(&path)).unwrap_or_default()
}

fn read_from(path: &Path) -> Vec<(String, String)> {
    let Some(value) = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()) else {
        return Vec::new();
    };
    let mut drafts: Vec<(String, String)> = value
        .as_object()
        .map(|map| map.iter().filter_map(|(key, text)| Some((key.clone(), text.as_str()?.to_owned()))).collect())
        .unwrap_or_default();
    drafts.sort_by_key(|(key, _)| (key.starts_with("untitled:"), key.clone()));
    drafts
}

/// The key a note's draft is kept under.
pub fn key(path: Option<&Path>, index: usize) -> String {
    path.map_or_else(|| format!("untitled:{index}"), |path| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_round_trip_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drafts.json");
        let drafts = vec![("untitled:1".to_owned(), "new".to_owned()), ("/n/a.md".to_owned(), "# A*".to_owned())];
        write_to(&path, &drafts).unwrap();
        assert_eq!(read_from(&path), vec![("/n/a.md".to_owned(), "# A*".to_owned()), ("untitled:1".to_owned(), "new".to_owned())]);
        write_to(&path, &[]).unwrap();
        assert!(!path.exists());
        assert!(read_from(&path).is_empty());
        assert_eq!(key(None, 3), "untitled:3");
    }
}
