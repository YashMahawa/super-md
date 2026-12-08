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

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
    Black,
}

fn fullscreen_default() -> Theme {
    Theme::Black
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Session {
    pub paths: Vec<PathBuf>,
    pub modes: BTreeMap<PathBuf, Mode>,
    pub active: Option<PathBuf>,
    pub workspace: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub theme: Option<Theme>,
    #[serde(default = "fullscreen_default")]
    pub fullscreen_theme: Theme,
    pub seed: Option<u32>,
    pub zoom: Option<usize>,
    pub center_lock: Option<bool>,
}

impl Session {
    pub fn read(path: Option<&Path>) -> Self {
        let value = path
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        if let Some(value) = value {
            let legacy = value.get("dark").and_then(|dark| dark.as_bool());
            if let Ok(mut session) = serde_json::from_value::<Self>(value) {
                if session.theme.is_none() {
                    session.theme =
                        legacy.map(|dark| if dark { Theme::Dark } else { Theme::Light });
                }
                return session;
            }
        }
        Self {
            fullscreen_theme: Theme::Black,
            ..Self::default()
        }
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
