//! A second window's unsaved drafts: one file per window process beside the
//! session (the session itself keeps only the first window's), so a crash in
//! any window loses nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where window `pid` keeps its drafts.
pub fn path(session: &Path, pid: u32) -> PathBuf {
    session.with_file_name(format!("drafts-{pid}.json"))
}

/// Writes (or, with nothing unsaved, removes) a second window's drafts.
pub fn write(session: &Path, pid: u32, drafts: &BTreeMap<String, String>) -> anyhow::Result<()> {
    let file = path(session, pid);
    if drafts.is_empty() {
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => return Ok(()),
        }
    }
    crate::storage::write_atomic(&file, &serde_json::to_vec(drafts)?, None, true)
}

/// Gathers the drafts of second windows whose process has ended (a crash:
/// a clean close removes its file) into `into`, keeping a draft already
/// there for the same note. Returns the files read, to remove once the
/// drafts are safe in the session.
pub fn take_orphans(session: &Path, alive: impl Fn(u32) -> bool, into: &mut BTreeMap<String, String>) -> Vec<PathBuf> {
    let Some(folder) = session.parent() else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut taken = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix("drafts-")?.strip_suffix(".json")?.parse::<u32>().ok())
        else {
            continue;
        };
        if alive(pid) {
            continue;
        }
        let path = entry.path();
        let Ok(drafts) = std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| Ok(serde_json::from_slice::<BTreeMap<String, String>>(&bytes)?))
        else {
            continue;
        };
        for (key, text) in drafts {
            let key = match key.strip_prefix("untitled:") {
                Some(number) => format!("untitled:{pid}-{number}"),
                None => key,
            };
            into.entry(key).or_insert(text);
        }
        taken.push(path);
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crashed_windows_drafts_come_back_and_a_live_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("session.json");
        let mut first = BTreeMap::new();
        first.insert("C:\\notes\\a.md".to_string(), "window draft".to_string());
        first.insert("untitled:1".to_string(), "loose".to_string());
        write(&session, 41, &first).unwrap();
        write(&session, 42, &first).unwrap();
        let mut drafts = BTreeMap::new();
        drafts.insert("C:\\notes\\a.md".to_string(), "main draft".to_string());
        drafts.insert("untitled:1".to_string(), "main loose".to_string());
        let taken = take_orphans(&session, |pid| pid == 42, &mut drafts);
        assert_eq!(taken, vec![path(&session, 41)]);
        assert_eq!(drafts["C:\\notes\\a.md"], "main draft");
        assert_eq!(drafts["untitled:1"], "main loose");
        assert_eq!(drafts["untitled:41-1"], "loose");
        // Nothing left unsaved: the file goes.
        write(&session, 42, &BTreeMap::new()).unwrap();
        assert!(!path(&session, 42).exists());
    }
}
