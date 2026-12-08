use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Read,
    Live,
    Source,
    Split,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Session {
    pub paths: Vec<PathBuf>,
    pub modes: BTreeMap<PathBuf, Mode>,
    pub active: Option<PathBuf>,
    pub workspace: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub dark: bool,
    pub seed: Option<u32>,
    pub zoom: Option<usize>,
    pub center_lock: Option<bool>,
}

impl Session {
    pub fn read(path: Option<&Path>) -> Self {
        path.and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::storage::write_atomic(path, &serde_json::to_vec(self)?, None, true)
    }

    pub fn remember(&mut self, path: &Path) {
        self.recent.retain(|old| old != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(12);
    }
}
