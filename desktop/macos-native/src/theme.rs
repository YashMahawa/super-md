//! Appearance settings, read from and written to the same file and schema as
//! the GTK app (`desktop/linux-gtk/src/appearance.rs`): `native-gtk-theme.json`
//! in Reze's config folder, which on macOS is
//! `~/Library/Application Support/reze`. The keys are `scheme` (system,
//! light, dark or black), `accent` (a named accent, a palette, `system` or a
//! `#rrggbb` seed) and `theme` (a custom theme document, which wins).
//!
//! `REZE_CONFIG_DIR` points at another folder, for tests and the probe.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::seed::{self, Rgb};

const FILE: &str = "native-gtk-theme.json";
const LIMIT: u64 = 2 * 1024 * 1024 + 256;

/// Theme choices in Settings order, as the GTK app offers them.
pub const SCHEMES: [(&str, &str); 4] =
    [("system", "System"), ("light", "Light"), ("dark", "Dark"), ("black", "Pure black")];

/// Theme colours in Settings order, as the GTK app offers them (without its
/// custom seed picker; a custom seed in the file is still honoured).
pub const ACCENTS: [(&str, &str); 10] = [
    ("system", "System accent"),
    ("red", "Reze red"),
    ("blue", "Blue"),
    ("green", "Green"),
    ("violet", "Violet"),
    ("blueprint", "Blueprint"),
    ("lagoon", "Lagoon"),
    ("fuchsia", "Fuchsia"),
    ("marigold", "Marigold"),
    ("lazy-sunday", "Lazy Sunday"),
];

/// The named accents as Material seeds (the GTK app's `ACCENT_SEEDS`).
const ACCENT_SEEDS: &[(&str, &str)] = &[
    ("red", "#c42424"),
    ("blue", "#386aaf"),
    ("green", "#386a57"),
    ("violet", "#7255a5"),
    ("rose", "#a34569"),
    ("amber", "#996300"),
];

/// Reze red: the accent when nothing else gives one.
const DEFAULT_SEED: &str = "#c42424";

/// Multicolour palettes and the one preset theme, Lazy Sunday.
const PALETTE_SOURCES: [(&str, &str); 5] = [
    ("blueprint", include_str!("../../../public/palettes/blueprint.json")),
    ("lagoon", include_str!("../../../public/palettes/lagoon.json")),
    ("fuchsia", include_str!("../../../public/palettes/fuchsia.json")),
    ("marigold", include_str!("../../../public/palettes/marigold.json")),
    ("lazy-sunday", include_str!("../../../public/themes/lazy-sunday-cats.supermd-theme.json")),
];

/// A palette's document, parsed the first time it is asked for.
fn palette(id: &str) -> Option<&'static Value> {
    static DOCS: [OnceLock<Value>; 5] = [const { OnceLock::new() }; 5];
    let index = PALETTE_SOURCES.iter().position(|(name, _)| *name == id)?;
    let doc = DOCS[index].get_or_init(|| serde_json::from_str(PALETTE_SOURCES[index].1).unwrap_or(Value::Null));
    doc.is_object().then_some(doc)
}

/// Qt's Pure black palette, which overrides every source.
fn black_role(role: &str) -> Option<&'static str> {
    Some(match role {
        "surface" => "#080808",
        "surface-low" => "#101010",
        "surface-high" => "#1c1c1c",
        "primary" => "#d4d4d4",
        "on-primary" => "#151515",
        "primary-container" => "#303030",
        "on-primary-container" => "#eeeeee",
        "text" => "#e5e5e5",
        "muted" => "#bdbdbd",
        "outline" => "#454545",
        _ => return None,
    })
}

/// The settings folder: `REZE_CONFIG_DIR`, else the platform's.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("REZE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME")?;
        return Some(PathBuf::from(home).join("Library/Application Support/reze"));
    }
    None
}

fn path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(FILE))
}

/// The saved appearance, or `{}` when there is none (or it is unreadable).
pub fn load() -> Value {
    path()
        .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() <= LIMIT))
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// Change one key, keeping everything else the GTK app wrote.
pub fn save(key: &str, next: Value) -> std::io::Result<Value> {
    let mut value = load();
    value[key] = next;
    let path = path().ok_or_else(|| std::io::Error::other("no settings folder"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, value.to_string())?;
    std::fs::rename(&partial, &path)?;
    Ok(value)
}

/// The chosen scheme as saved (`system` when unset or unknown).
pub fn chosen_scheme(value: &Value) -> &str {
    match value["scheme"].as_str() {
        Some(name @ ("light" | "dark" | "black" | "system")) => name,
        _ => "system",
    }
}

/// The scheme to paint: light, dark or black.
pub fn scheme(value: &Value, system_dark: bool) -> &'static str {
    match chosen_scheme(value) {
        "light" => "light",
        "dark" => "dark",
        "black" => "black",
        _ if system_dark => "dark",
        _ => "light",
    }
}

/// The chosen accent; Reze red on first run and for retired palettes.
pub fn accent(value: &Value) -> &str {
    match value["accent"].as_str() {
        None | Some("copper" | "plum-linen" | "study-desk") => "red",
        Some(accent) => accent,
    }
}

/// The custom theme when one is chosen, else the chosen palette's.
fn theme(value: &Value) -> &Value {
    if value["theme"]["variants"].is_object() {
        &value["theme"]
    } else {
        palette(accent(value)).unwrap_or(&value["theme"])
    }
}

fn variant<'a>(value: &'a Value, scheme: &str) -> &'a Value {
    let available = &theme(value)["variants"];
    let desired = &available[scheme];
    if scheme == "black" && desired.is_null() {
        &available["dark"]
    } else {
        desired
    }
}

fn hex(color: &str) -> Option<Rgb> {
    seed::seed_of(color)
}

/// A role's colour for `scheme`, in the GTK app's order: Pure black, the
/// theme's own colour, the seed, the named accent, the palette's seed. `None`
/// means "the system's colour": macOS's own for the System accent.
pub fn role(value: &Value, scheme: &str, role: &str) -> Option<Rgb> {
    if scheme == "black" {
        if let Some(color) = black_role(role) {
            return hex(color);
        }
    }
    if let Some(color) = variant(value, scheme)["colors"][role].as_str().and_then(hex) {
        return Some(color);
    }
    let accent = accent(value);
    let dark = scheme != "light";
    let from_seed = |seed: Rgb| seed::role(seed, dark, role).and_then(|color| hex(&color));
    if let Some(color) = seed::seed_of(accent).and_then(from_seed) {
        return Some(color);
    }
    if let Some(color) = ACCENT_SEEDS
        .iter()
        .find(|(name, _)| *name == accent)
        .and_then(|(_, seed)| seed::seed_of(seed))
        .and_then(from_seed)
    {
        return Some(color);
    }
    if let Some(color) = palette(accent).and_then(|doc| doc["seed"].as_str()).and_then(seed::seed_of).and_then(from_seed) {
        return Some(color);
    }
    if accent == "system" {
        return None;
    }
    seed::seed_of(DEFAULT_SEED).and_then(from_seed)
}

/// The fill behind code blocks (GTK's `code_background`): light paper uses
/// the raised surface; dark paper is darkened.
pub fn code_background(value: &Value, scheme: &str) -> Option<Rgb> {
    let surface = role(value, scheme, "surface")?;
    if luminance(surface) > 0.5 {
        return role(value, scheme, "surface-high");
    }
    let [r, g, b] = rgb(surface).map(|c| (f64::from(c) * 0.86).round() as u32);
    Some((r << 16) | (g << 8) | b)
}

fn luminance(color: Rgb) -> f64 {
    let [r, g, b] = rgb(color).map(|c| f64::from(c) / 255.0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn rgb(color: Rgb) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_palette_parses() {
        for (id, _) in PALETTE_SOURCES {
            assert!(palette(id).is_some(), "{id}");
        }
    }

    #[test]
    fn first_run_is_reze_red_following_the_system() {
        let value = json!({});
        assert_eq!(scheme(&value, false), "light");
        assert_eq!(scheme(&value, true), "dark");
        let red = role(&value, "light", "primary").unwrap();
        let [r, g, b] = rgb(red);
        assert!(r > g && r > b, "{red:06x}");
    }

    #[test]
    fn palettes_use_their_own_colours() {
        let value = json!({"scheme": "dark", "accent": "fuchsia"});
        assert_eq!(scheme(&value, false), "dark");
        assert_eq!(role(&value, "dark", "surface"), Some(0x1f0e18));
        assert_eq!(role(&value, "light", "text"), Some(0x2e0f20));
        let cats = json!({"accent": "lazy-sunday"});
        assert_eq!(role(&cats, "light", "surface"), Some(0xf0e6f2));
    }

    #[test]
    fn black_overrides_and_falls_back_to_dark() {
        let value = json!({"scheme": "black", "accent": "marigold"});
        assert_eq!(role(&value, "black", "surface"), Some(0x080808));
        assert!(role(&value, "black", "on-tertiary").is_some());
    }

    #[test]
    fn system_accent_leaves_colours_to_macos() {
        let value = json!({"accent": "system"});
        assert_eq!(role(&value, "light", "surface"), None);
        assert_eq!(code_background(&value, "light"), None);
    }

    #[test]
    fn custom_theme_and_seed_win() {
        let custom = json!({"accent": "fuchsia", "theme": {"variants": {"light": {"colors": {"surface": "#123456"}}}}});
        assert_eq!(role(&custom, "light", "surface"), Some(0x123456));
        let seeded = json!({"accent": "#386aaf"});
        assert_eq!(role(&seeded, "light", "primary"), role(&json!({"accent": "blue"}), "light", "primary"));
    }

    #[test]
    fn code_background_is_a_step_from_the_paper() {
        let value = json!({"accent": "fuchsia"});
        assert_eq!(code_background(&value, "light"), Some(0xfad3e7));
        let [r, g, b] = rgb(code_background(&value, "dark").unwrap());
        assert_eq!([r, g, b], [27, 12, 21]);
    }

    #[test]
    fn retired_or_unknown_values_fall_back() {
        assert_eq!(accent(&json!({"accent": "copper"})), "red");
        assert_eq!(chosen_scheme(&json!({"scheme": "sepia"})), "system");
    }
}

#[cfg(test)]
mod chrome_roles {
    #[test]
    fn containers_resolve_for_chrome() {
        for accent in ["red", "fuchsia", "marigold", "lazy-sunday"] {
            for scheme in ["light", "dark"] {
                let value = serde_json::json!({ "accent": accent });
                assert!(super::role(&value, scheme, "secondary-container").is_some(), "{accent} {scheme}");
                assert!(super::role(&value, scheme, "on-secondary-container").is_some(), "{accent} {scheme}");
            }
        }
    }
}
