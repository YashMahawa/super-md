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
        if !file.boolean("Import", "QtSession").unwrap_or(false) {
            import_session(qt_settings());
        }
        if !file.boolean("Import", "QtAppearance").unwrap_or(false) {
            import_appearance(qt_settings());
        }
        if !file.boolean("Import", "QtWriting").unwrap_or(false) {
            import_writing(qt_settings());
        }
        return;
    }
    let Some(qt) = qt_settings() else { return };
    import_session(Some(qt.clone()));
    import_appearance(Some(qt.clone()));
    import_writing(Some(qt.clone()));
    crate::fonts::update_settings(|file| {
        if let Some(family) = qt["font"].as_str().filter(|family| !family.is_empty()) {
            file.set_string("Reading", "FontFamily", family);
        }
        for (from, to, low, high) in [
            ("size", "FontSize", 6.0, 38.0),
            ("widthPercent", "WidthPercent", 50.0, 150.0),
            ("lineHeight", "LineHeight", 1.15, 2.2),
            ("touchpadScrollSpeed", "TouchpadScrollSpeed", 50.0, 500.0),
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
    let config = crate::app_dirs::config();
    let theme = config.join("native-gtk-theme.json");
    if !theme.exists() {
        // "system" follows the desktop, whose colours GTK reads as dark.
        let pick = |key: &str| {
            qt[key]
                .as_str()
                .filter(|scheme| ["light", "dark", "black"].contains(scheme))
                .unwrap_or("dark")
        };
        let mut value = json!({ "scheme": pick("theme") });
        // Fullscreen follows the desktop unless Qt had a theme chosen.
        if let Some(full) = qt["fullTheme"].as_str().filter(|scheme| ["light", "dark", "black"].contains(scheme)) {
            value["fullscreen"] = json!(full);
        }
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

/// Qt's startup, reading-position and new-note folder preferences.
fn import_session(qt: Option<Value>) {
    crate::fonts::update_settings(|file| {
        if let Some(qt) = qt {
            if let Some(startup) = qt["startup"].as_str().filter(|value| matches!(*value, "restore" | "new")) {
                file.set_string("Session", "Startup", startup);
            }
            if let Some(value) = qt["restorePosition"].as_bool() {
                file.set_boolean("Session", "RestorePosition", value);
            }
            if let Some(folder) = qt["newNoteLocation"].as_str().filter(|value| !value.is_empty()) {
                file.set_string("Session", "NewNoteLocation", folder);
            }
        }
        file.set_boolean("Import", "QtSession", true);
    });
}

/// Qt's autosave and typewriter-scrolling switches.
fn import_writing(qt: Option<Value>) {
    crate::fonts::update_settings(|file| {
        if let Some(qt) = qt {
            if let Some(on) = qt["autosave"].as_bool() {
                file.set_boolean("Writing", "Autosave", on);
            }
            if let Some(on) = qt["typewriterScroll"].as_bool() {
                file.set_boolean("Source", "Typewriter", on);
            }
        }
        file.set_boolean("Import", "QtWriting", true);
    });
}

/// Qt's workspace and fullscreen themes, theme colour and motion, into the
/// GTK appearance file (which keeps any custom theme already chosen).
fn import_appearance(qt: Option<Value>) {
    if let Some(qt) = qt {
        let path = crate::app_dirs::config().join("native-gtk-theme.json");
        let saved = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(Value::is_object);
        let value = merged_appearance(saved, &qt);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, value.to_string());
    }
    crate::fonts::update_settings(|file| file.set_boolean("Import", "QtAppearance", true));
}

/// Qt's appearance choices added to the GTK appearance file: only where the
/// file has no choice of its own, so a theme, colour or motion already
/// chosen in GTK is never replaced (a missing import mark, as after copying
/// a config, must not flip a saved Light to Qt's Dark).
fn merged_appearance(saved: Option<Value>, qt: &Value) -> Value {
    let mut value = saved.unwrap_or_else(|| json!({}));
    let mut fill = |key: &str, next: &str| {
        if value.get(key).is_none_or(Value::is_null) {
            value[key] = Value::from(next);
        }
    };
    let schemes = ["system", "light", "dark", "black"];
    for (from, to) in [("theme", "scheme"), ("fullTheme", "fullscreen")] {
        if let Some(scheme) = qt[from].as_str().filter(|name| schemes.contains(name)) {
            fill(to, scheme);
        }
    }
    if let Some(accent) =
        qt["accent"].as_str().filter(|name| ["system", "blue", "violet", "rose", "amber", "green"].contains(name))
    {
        fill("accent", accent);
    }
    if let Some(motion) = qt["motion"].as_bool() {
        if value.get("motion").is_none_or(Value::is_null) {
            value["motion"] = Value::from(motion);
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::merged_appearance;
    use serde_json::json;

    #[test]
    fn importing_qt_never_replaces_a_saved_gtk_appearance() {
        let qt = json!({ "theme": "dark", "fullTheme": "black", "accent": "system", "motion": false });
        let saved = json!({ "accent": "amber", "fullscreen": "system", "motion": true, "scheme": "light" });
        assert_eq!(merged_appearance(Some(saved.clone()), &qt), saved);
        // Without a GTK file, Qt's choices are taken.
        let fresh = merged_appearance(None, &qt);
        assert_eq!(fresh["scheme"], "dark");
        assert_eq!(fresh["fullscreen"], "black");
        assert_eq!(fresh["accent"], "system");
        assert_eq!(fresh["motion"], false);
        // Missing keys are filled, chosen ones kept.
        let partial = merged_appearance(Some(json!({ "scheme": "light" })), &qt);
        assert_eq!(partial["scheme"], "light");
        assert_eq!(partial["fullscreen"], "black");
    }
}
