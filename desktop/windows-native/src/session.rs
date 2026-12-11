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

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Reading {
    /// Text size in percent of a base that follows the screen: 32 px (the
    /// owner's GTK default) on a laptop-height screen, more on taller ones.
    #[serde(rename = "text_percent")]
    pub text: u32,
    pub width: u32,
    pub leading: f32,
    /// The text size in device-independent pixels for the current monitor,
    /// worked out from `text` by `sized`.
    #[serde(skip)]
    pub size: u32,
}

/// The text size at 100 % on a screen 900 logical pixels high.
const BASE_TEXT: f32 = 32.0;

impl Default for Reading {
    fn default() -> Self {
        Self {
            text: 100,
            width: 90,
            leading: 1.65,
            size: BASE_TEXT as u32,
        }
    }
}

impl Reading {
    /// The pixel size for a monitor `logical_height` pixels high after
    /// Windows scaling: a laptop (900) keeps the base, a 1080p monitor gets
    /// 1.2x, and a high-resolution screen left at low scaling up to 2x.
    pub fn sized(mut self, logical_height: f32) -> Self {
        let screen = if logical_height.is_finite() && logical_height > 0.0 {
            (logical_height / 900.0).clamp(0.85, 2.0)
        } else {
            1.0
        };
        self.size = (BASE_TEXT * screen * self.text.clamp(50, 200) as f32 / 100.0).round() as u32;
        self
    }

    pub fn normalized(self) -> Self {
        Self {
            text: self.text.clamp(50, 200),
            size: self.size.clamp(8, 160),
            width: self.width.clamp(50, 150),
            leading: if self.leading.is_finite() {
                self.leading.clamp(1.15, 2.2)
            } else {
                1.65
            },
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub restore_tabs: bool,
    pub auto_pair: bool,
    pub youtube_cards: bool,
    pub split_sync: bool,
    pub reduce_motion: bool,
    /// Break wide display equations onto lines (off: they scroll).
    #[serde(default)]
    pub break_equations: bool,
    /// Settings › Reading › Images / Diagrams (media.rs codes; 2 = Auto).
    #[serde(default = "auto_look")]
    pub image_appearance: u8,
    #[serde(default = "auto_look")]
    pub svg_appearance: u8,
    /// GTK's Writing settings: autosave existing notes, LaTeX autofix on
    /// paste and spell check default on; typewriter scrolling off.
    #[serde(default = "on")]
    pub autosave: bool,
    #[serde(default = "on")]
    pub latex_autofix: bool,
    #[serde(default = "on")]
    pub spell_check: bool,
    #[serde(default)]
    pub typewriter: bool,
    #[serde(default = "on")]
    pub restore_positions: bool,
    /// Accessibility: thicker, accent focus rings.
    #[serde(default)]
    pub strong_focus: bool,
    #[serde(default = "hundred")]
    pub touchpad_speed: u32,
    #[serde(default = "on")]
    pub grammar_check: bool,
    #[serde(default)]
    pub refit_zoom_out: bool,
    /// Accessibility › Interface text size: 0 Default … 3 Largest.
    #[serde(default)]
    pub interface_size: u8,
    /// Accessibility › Expressive motion: springy transitions (on, as GTK).
    #[serde(default = "on")]
    pub expressive_motion: bool,
    /// Appearance: the imported theme (theme.json) replaces the swatch.
    #[serde(default)]
    pub imported_theme: bool,
    /// Accessibility › Language: 0 follows Windows, else i18n::LANGUAGES[n-1].
    #[serde(default)]
    pub language: u8,
    /// Reading › Load web previews: YouTube cards fetch their thumbnails
    /// (the only request a note makes); off, they show a placeholder.
    #[serde(default = "on")]
    pub web_previews: bool,
}

fn hundred() -> u32 {
    100
}

/// The chosen new-notes folder while the app runs (Settings sets it).
pub static NEW_NOTE_FOLDER: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Where an untitled note is first saved: the chosen folder, or Downloads.
pub fn new_note_folder() -> Option<PathBuf> {
    NEW_NOTE_FOLDER
        .lock()
        .ok()
        .and_then(|folder| folder.clone())
        .filter(|folder| folder.is_dir())
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join("Downloads"))
                .filter(|folder| folder.is_dir())
        })
}

fn on() -> bool {
    true
}

fn auto_look() -> u8 {
    crate::media::AUTO
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            restore_tabs: true,
            auto_pair: true,
            youtube_cards: true,
            split_sync: true,
            reduce_motion: false,
            break_equations: false,
            image_appearance: crate::media::AUTO,
            svg_appearance: crate::media::AUTO,
            autosave: true,
            latex_autofix: true,
            spell_check: true,
            typewriter: false,
            restore_positions: true,
            strong_focus: false,
            touchpad_speed: 100,
            grammar_check: true,
            refit_zoom_out: false,
            interface_size: 0,
            expressive_motion: true,
            imported_theme: false,
            language: 0,
            web_previews: true,
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Session {
    /// Live Agent Access: the local bridge `reze agent mcp` talks to.
    pub live_agents: bool,
    pub paths: Vec<PathBuf>,
    pub modes: BTreeMap<PathBuf, Mode>,
    /// Settings › Writing › New notes folder (None: Downloads, as GTK).
    #[serde(default)]
    pub new_note_folder: Option<PathBuf>,
    /// Settings › Reading › Import font… (None: Manrope).
    #[serde(default)]
    pub reading_font: Option<PathBuf>,
    /// The last PDF options (paper, margins, text, spacing, page numbers).
    #[serde(default)]
    pub pdf_options: Option<serde_json::Value>,
    /// Where each note was last read (Read's anchor, the editor's first
    /// visible character), for "Continue from the last reading position".
    #[serde(default)]
    pub positions: BTreeMap<PathBuf, (crate::read_surface::Anchor, isize)>,
    /// The main window's restored-size rectangle (left, top, right, bottom)
    /// and whether it was maximized; None on first run (opens maximized).
    #[serde(default)]
    pub window: Option<([i32; 4], bool)>,
    /// Unsaved text, by note path ("untitled:N" for new notes), written a
    /// few seconds after typing stops, so a crash or power cut loses nothing.
    #[serde(default)]
    pub drafts: BTreeMap<String, String>,
    pub active: Option<PathBuf>,
    pub workspace: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub theme: Option<Theme>,
    #[serde(default = "fullscreen_default")]
    pub fullscreen_theme: Theme,
    pub seed: Option<u32>,
    /// The theme swatch id, as GTK stores it ("system", "red", "copper"…).
    pub accent: Option<String>,
    pub zoom: Option<usize>,
    pub center_lock: Option<bool>,
    pub reading: Reading,
    pub preferences: Preferences,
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

