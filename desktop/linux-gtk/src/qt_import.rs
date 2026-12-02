//! One-time import of the Qt build's settings, so the GTK edition opens
//! with the same reading font, size, width, theme, zoom and PDF options.
//! Runs once (marked in the GTK settings file) and never overwrites a GTK
//! theme or PDF file the person already has.
use gtk::glib;
use serde_json::{json, Value};
use std::path::PathBuf;

fn qt_settings() -> Option<Value> {
    let data = glib::user_data_dir();
    let candidates = [
        data.join("SuperMD/super-md/qt-studio/settings.json"),
        data.join("super-md-native-preview/data/SuperMD/super-md/qt-studio/settings.json"),
    ];
    let newest: PathBuf = candidates
        .into_iter()
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .max_by_key(|(modified, _)| *modified)?
        .1;
    let bytes = std::fs::read(newest).ok().filter(|bytes| bytes.len() < 1_000_000)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.get("settings").cloned().filter(Value::is_object)
}

pub(super) fn run() {
    let path = crate::fonts::settings_path();
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(&path, glib::KeyFileFlags::KEEP_COMMENTS);
    if file.boolean("Import", "QtSettings").unwrap_or(false) {
        return;
    }
    let Some(qt) = qt_settings() else { return };
    crate::fonts::update_settings(|file| {
        if let Some(family) = qt["font"].as_str().filter(|family| !family.is_empty()) {
            file.set_string("Reading", "FontFamily", family);
        }
        for (from, to, low, high) in [
            ("size", "FontSize", 6.0, 38.0),
            ("widthPercent", "WidthPercent", 50.0, 150.0),
            ("lineHeight", "LineHeight", 1.15, 2.2),
            ("touchpadScrollSpeed", "TouchpadScrollSpeed", 50.0, 200.0),
            ("normalZoom", "Zoom", 40.0, 300.0),
        ] {
            if let Some(value) = qt[from].as_f64().filter(|value| (low..=high).contains(value)) {
                file.set_double("Reading", to, value);
            }
        }
        for (from, to) in [("centerLock", "CenterLock"), ("latexAutofix", "LatexAutofix")] {
            if let Some(value) = qt[from].as_bool() {
                file.set_boolean("Reading", to, value);
            }
        }
        for (from, to) in [("spellCheck", "SpellCheck"), ("grammarCheck", "GrammarCheck")] {
            if let Some(value) = qt[from].as_bool() {
                file.set_boolean("Writing", to, value);
            }
        }
        if let Some(value) = qt["agentAccessEnabled"].as_bool() {
            file.set_boolean("Agent", "LiveAccess", value);
        }
        file.set_boolean("Import", "QtSettings", true);
    });
    let config = glib::user_config_dir().join("super-md");
    let theme = config.join("native-gtk-theme.json");
    if !theme.exists() {
        // "system" follows the desktop, whose colours GTK reads as dark.
        let pick = |key: &str| {
            qt[key]
                .as_str()
                .filter(|scheme| ["light", "dark", "black"].contains(scheme))
                .unwrap_or("dark")
        };
        let mut value = json!({ "scheme": pick("theme"), "fullscreen": pick("fullTheme") });
        for (from, to) in [("imageAppearance", "images"), ("svgAppearance", "diagrams")] {
            if let Some(mode) = qt[from].as_str() {
                value[to] = json!(if mode == "invert-dark" { "invert" } else { mode });
            }
        }
        let _ = std::fs::write(&theme, value.to_string());
    }
    let pdf = config.join("native-gtk-pdf.json");
    if !pdf.exists() && qt["pdf"].is_object() {
        let _ = std::fs::write(&pdf, qt["pdf"].to_string());
    }
}
