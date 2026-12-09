//! Theme colours as GTK chooses them: a row of swatches (the desktop accent,
//! Reze red, three Material seeds, four multicolour palettes, the Lazy Sunday
//! cats and a custom seed), each turned into Material 3 roles by the shared
//! seed code.

use crate::seed;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    System,
    /// Reze red: one seed, shown as the palette it makes.
    Reze,
    Mono,
    Multi,
    Cat,
    Custom,
}

/// Swatch id (as GTK stores it), label and kind, in GTK's order.
pub const SWATCHES: [(&str, &str, Kind); 11] = [
    ("system", "System accent", Kind::System),
    ("red", "Reze red", Kind::Reze),
    ("blue", "Blue", Kind::Mono),
    ("green", "Green", Kind::Mono),
    ("violet", "Violet", Kind::Mono),
    ("blueprint", "Blueprint", Kind::Multi),
    ("lagoon", "Lagoon", Kind::Multi),
    ("fuchsia", "Fuchsia", Kind::Multi),
    ("marigold", "Marigold", Kind::Multi),
    ("lazy-sunday", "Lazy Sunday", Kind::Cat),
    ("custom", "Custom", Kind::Custom),
];

pub const SYSTEM: usize = 0;
pub const REZE_RED: usize = 1;
#[allow(dead_code)]
pub const LAZY_SUNDAY: usize = 9;
pub const CUSTOM: usize = 10;

/// Reze red: the accent when neither the settings nor the desktop give one.
pub const DEFAULT_SEED: u32 = 0xc42424;

const SEEDS: [(&str, u32); 4] = [
    ("red", 0xc42424),
    ("blue", 0x386aaf),
    ("green", 0x386a57),
    ("violet", 0x7255a5),
];

const SOURCES: [(&str, &str); 5] = [
    (
        "blueprint",
        include_str!("../../../public/palettes/blueprint.json"),
    ),
    (
        "lagoon",
        include_str!("../../../public/palettes/lagoon.json"),
    ),
    (
        "fuchsia",
        include_str!("../../../public/palettes/fuchsia.json"),
    ),
    (
        "marigold",
        include_str!("../../../public/palettes/marigold.json"),
    ),
    (
        "lazy-sunday",
        include_str!("../../../public/themes/lazy-sunday-cats.supermd-theme.json"),
    ),
];

pub const MEOW: &[u8] = include_bytes!("meow.wav");

/// An imported Reze theme (Settings › Appearance › Import theme…), used in
/// place of the chosen swatch while `USE_IMPORTED` is set.
static IMPORTED: std::sync::RwLock<Option<&'static Value>> = std::sync::RwLock::new(None);
pub static USE_IMPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_imported(theme: Option<Value>) {
    if let Ok(mut slot) = IMPORTED.write() {
        *slot = theme.map(|theme| &*Box::leak(Box::new(theme)));
    }
}

pub fn imported_name() -> Option<String> {
    let theme = (*IMPORTED.read().ok()?)?;
    Some(theme["name"].as_str().unwrap_or("Imported theme").to_owned())
}

fn imported_active() -> bool {
    USE_IMPORTED.load(std::sync::atomic::Ordering::Relaxed)
        && IMPORTED.read().is_ok_and(|slot| slot.is_some())
}

pub(crate) fn document(id: &str) -> Option<&'static Value> {
    if id == "imported" {
        return *IMPORTED.read().ok()?;
    }
    static DOCUMENTS: OnceLock<Vec<(&'static str, Value)>> = OnceLock::new();
    DOCUMENTS
        .get_or_init(|| {
            SOURCES
                .iter()
                .filter_map(|(id, text)| Some((*id, serde_json::from_str(text).ok()?)))
                .collect()
        })
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, value)| value)
}

/// The swatch for a stored accent id; a stored seed with no id is Custom.
/// Reze red on first run and for the retired palettes (Copper, Study desk,
/// Plum linen), as GTK does.
pub fn index(accent: Option<&str>, seed: Option<u32>) -> usize {
    match accent {
        Some("copper" | "plum-linen" | "study-desk") => REZE_RED,
        Some(id) => SWATCHES
            .iter()
            .position(|(name, _, _)| *name == id)
            .unwrap_or(if seed.is_some() { CUSTOM } else { SYSTEM }),
        None if seed.is_some() => CUSTOM,
        None => REZE_RED,
    }
}

pub fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::System => "Follows your desktop",
        Kind::Reze => "Reze palette",
        Kind::Mono => "Material palette from one color",
        Kind::Multi => "Multicolor palette",
        Kind::Cat => "Cozy cats behind your notes",
        Kind::Custom => "Your own color",
    }
}

/// What the reader paints behind the text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Backdrop {
    #[default]
    Plain,
    Grid {
        ink: u32,
        opacity: f32,
        spacing: f32,
    },
    Dots {
        ink: u32,
        opacity: f32,
        spacing: f32,
    },
    Diagonal {
        ink: u32,
        opacity: f32,
        spacing: f32,
        angle: f32,
    },
    /// The Lazy Sunday cats, cover-fitted, at this opacity.
    Cats { opacity: f32 },
}

/// Material roles as 0xRRGGBB, plus the reader's backdrop.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Roles {
    pub scheme: seed::Scheme,
    pub heading: Option<u32>,
    pub backdrop: Backdrop,
}

fn hex(value: &Value) -> Option<u32> {
    value.as_str().and_then(seed::seed_of)
}

fn mono_seed(id: &str) -> Option<u32> {
    SEEDS
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, seed)| *seed)
}

fn variant(id: &str, dark: bool) -> Option<&'static Value> {
    let variants = &document(id)?["variants"];
    let wanted = &variants[if dark { "dark" } else { "light" }];
    if wanted.is_object() {
        Some(wanted)
    } else {
        variants.as_object()?.values().next()
    }
}

fn palette_seed(id: &str) -> u32 {
    document(id)
        .and_then(|doc| hex(&doc["seed"]).or_else(|| doc["accent"].as_str().and_then(mono_seed)))
        .unwrap_or(DEFAULT_SEED)
}

fn backdrop(variant: &Value, dark: bool) -> Backdrop {
    let art = &variant["artwork"]["reader"];
    if art["image"].as_str() == Some("asset:cats") {
        let opacity = art["opacity"]
            .as_f64()
            .unwrap_or(if dark { 0.14 } else { 0.24 });
        return Backdrop::Cats {
            opacity: opacity.clamp(0.0, 0.4) as f32,
        };
    }
    let background = &variant["background"];
    let Some(ink) = hex(&background["color"]) else {
        return Backdrop::Plain;
    };
    let number = |key: &str, fallback: f64, low: f64, high: f64| {
        background[key]
            .as_f64()
            .filter(|value| value.is_finite())
            .unwrap_or(fallback)
            .clamp(low, high) as f32
    };
    let opacity = number("opacity", 0.06, 0.0, 0.25);
    let spacing = number("spacing", 24.0, 12.0, 192.0).round();
    match background["pattern"].as_str() {
        Some("grid") => Backdrop::Grid {
            ink,
            opacity,
            spacing,
        },
        Some("dots") => Backdrop::Dots {
            ink,
            opacity,
            spacing,
        },
        Some("diagonal") => {
            let angle = number("angle", 0.0, 0.0, 360.0);
            Backdrop::Diagonal {
                ink,
                opacity,
                spacing,
                angle: if angle == 0.0 { 45.0 } else { angle },
            }
        }
        _ => Backdrop::Plain,
    }
}

/// The roles for a swatch. `custom` is the stored seed, `system` the
/// desktop's accent when Windows reports one.
pub fn roles(index: usize, custom: Option<u32>, system: Option<u32>, dark: bool) -> Roles {
    if imported_active() {
        return roles_of("imported", Kind::Multi, custom, system, dark);
    }
    swatch_roles(index, custom, system, dark)
}

/// A swatch's own roles, whatever theme is in use (for its face).
fn swatch_roles(index: usize, custom: Option<u32>, system: Option<u32>, dark: bool) -> Roles {
    let (id, _, kind) = SWATCHES[index.min(SWATCHES.len() - 1)];
    roles_of(id, kind, custom, system, dark)
}

fn roles_of(id: &str, kind: Kind, custom: Option<u32>, system: Option<u32>, dark: bool) -> Roles {
    let seed = match kind {
        Kind::System => system.map(seed::near).unwrap_or(DEFAULT_SEED),
        Kind::Reze => DEFAULT_SEED,
        Kind::Mono => mono_seed(id).unwrap_or(DEFAULT_SEED),
        Kind::Custom => custom.unwrap_or(DEFAULT_SEED),
        Kind::Multi | Kind::Cat => palette_seed(id),
    };
    let mut scheme = seed::colors(seed, dark);
    let mut heading = None;
    let mut backdrop_kind = Backdrop::Plain;
    if matches!(kind, Kind::Multi | Kind::Cat) {
        if let Some(variant) = variant(id, dark) {
            let colors = &variant["colors"];
            let set = |slot: &mut u32, key: &str| {
                if let Some(value) = hex(&colors[key]) {
                    *slot = value;
                }
            };
            set(&mut scheme.surface, "surface");
            set(&mut scheme.surface_low, "surface-low");
            set(&mut scheme.surface_high, "surface-high");
            set(&mut scheme.on_surface, "text");
            set(&mut scheme.on_surface_variant, "muted");
            set(&mut scheme.outline_variant, "outline");
            set(&mut scheme.primary, "primary");
            set(&mut scheme.on_primary, "on-primary");
            set(&mut scheme.primary_container, "primary-container");
            set(&mut scheme.on_primary_container, "on-primary-container");
            heading = hex(&colors["heading"]);
            backdrop_kind = backdrop(variant, dark);
        }
    }
    Roles {
        scheme,
        heading,
        backdrop: backdrop_kind,
    }
}

/// Colours that make up a swatch's face, as GTK's `swatch_colors`.
fn faces(index: usize, custom: Option<u32>, system: Option<u32>, dark: bool) -> Vec<u32> {
    let (id, _, kind) = SWATCHES[index];
    match kind {
        Kind::Mono => vec![swatch_roles(index, custom, system, dark).scheme.primary],
        Kind::Reze => {
            let scheme = swatch_roles(index, custom, system, dark).scheme;
            vec![
                scheme.primary,
                scheme.secondary_container,
                scheme.tertiary,
                scheme.surface_high,
            ]
        }
        Kind::System => {
            let scheme = swatch_roles(index, custom, system, dark).scheme;
            vec![scheme.primary, scheme.primary_container]
        }
        Kind::Multi | Kind::Cat => {
            let Some(variant) = variant(id, dark) else {
                return Vec::new();
            };
            let keys: &[&str] = if kind == Kind::Cat {
                &["primary-container", "on-primary-container"]
            } else {
                &["primary", "heading", "surface-high"]
            };
            keys.iter()
                .filter_map(|key| hex(&variant["colors"][*key]))
                .collect()
        }
        Kind::Custom => Vec::new(),
    }
}

fn css(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0xff_ffff)
}

fn hsv(hue: f64, saturation: f64, value: f64) -> u32 {
    let chroma = value * saturation;
    let sector = hue / 60.0;
    let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = value - chroma;
    let channel = |c: f64| ((c + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    channel(r) << 16 | channel(g) << 8 | channel(b)
}

/// The swatch face as SVG on a 44-unit square: a circle, or GTK's 15-unit
/// rounded square with a check when chosen. `paper` and `ink` colour the check.
pub fn swatch_svg(
    index: usize,
    chosen: bool,
    custom: Option<u32>,
    system: Option<u32>,
    dark: bool,
    paper: u32,
    ink: u32,
) -> String {
    let kind = SWATCHES[index].2;
    let colors = faces(index, custom, system, dark);
    let radius = if chosen { 15.0 } else { 22.0 };
    let mut body = String::new();
    match (kind, colors.as_slice()) {
        (Kind::Custom, _) => {
            for step in 0..36 {
                let hue = step as f64 * 10.0;
                let fill = hsv(
                    hue,
                    if dark { 0.5 } else { 0.62 },
                    if dark { 0.92 } else { 0.84 },
                );
                let from = (hue - 90.0).to_radians();
                let to = from + 10.5_f64.to_radians();
                let (x1, y1) = (22.0 + 44.0 * from.cos(), 22.0 + 44.0 * from.sin());
                let (x2, y2) = (22.0 + 44.0 * to.cos(), 22.0 + 44.0 * to.sin());
                body += &format!(
                    r#"<path d="M22 22L{x1:.2} {y1:.2}A44 44 0 0 1 {x2:.2} {y2:.2}Z" fill="{}"/>"#,
                    css(fill)
                );
            }
        }
        (Kind::System, [primary, container, ..]) => {
            body += &format!(
                r#"<rect width="44" height="44" fill="{}"/><path d="M0 0H44L0 44Z" fill="{}"/>"#,
                css(*container),
                css(*primary)
            );
        }
        (Kind::Reze, [primary, secondary, tertiary, surface, ..]) => {
            // Four tones of one seed, in quarters.
            body += &format!(
                r#"<rect width="22" height="22" fill="{}"/><rect x="22" width="22" height="22" fill="{}"/><rect y="22" width="22" height="22" fill="{}"/><rect x="22" y="22" width="22" height="22" fill="{}"/>"#,
                css(*primary),
                css(*tertiary),
                css(*secondary),
                css(*surface)
            );
        }
        (Kind::Multi, [top, left, right, ..]) => {
            body += &format!(
                r#"<rect width="44" height="44" fill="{}"/><rect width="44" height="22" fill="{}"/><rect y="22" width="22" height="22" fill="{}"/>"#,
                css(*right),
                css(*top),
                css(*left)
            );
        }
        (Kind::Cat, [fur, face, ..]) => {
            let (fur, face) = (css(*fur), css(*face));
            body += &format!(
                r#"<rect width="44" height="44" fill="{fur}"/><g transform="translate(3.143 3.143) scale(1.5714)" fill="{face}"><path d="M4.4 11L5 3.4L10.4 7.4Z M19.6 11L19 3.4L13.6 7.4Z"/><ellipse cx="12" cy="13.6" rx="8.2" ry="6.6"/><path d="M5 15.2L1.4 14.4M5.2 16.6L1.8 17.6M19 15.2L22.6 14.4M18.8 16.6L22.2 17.6" stroke="{face}" stroke-width="0.7" stroke-linecap="round" fill="none"/><path d="M7.4 13.6A1.7 1.7 0 0 0 9.8 13.6M14.2 13.6A1.7 1.7 0 0 0 16.6 13.6" stroke="{fur}" stroke-width="1.2" fill="none"/><path d="M11 15.4H13L12 16.6Z" fill="{fur}"/></g>"#
            );
        }
        (_, [solid, ..]) => {
            body += &format!(r#"<rect width="44" height="44" fill="{}"/>"#, css(*solid))
        }
        _ => {}
    }
    let mut check = String::new();
    if chosen && kind != Kind::Cat {
        check = format!(
            r#"<circle cx="22" cy="22" r="11" fill="{}"/><path d="M17 22.2L20.4 25.6L27.2 18.4" stroke="{}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
            css(paper),
            css(ink)
        );
    }
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="44" height="44" viewBox="0 0 44 44"><defs><clipPath id="c"><rect width="44" height="44" rx="{radius}"/></clipPath></defs><g clip-path="url(#c)">{body}<rect x="0.5" y="0.5" width="43" height="43" rx="{radius}" fill="none" stroke="#808080" stroke-opacity="0.22"/></g>{check}</svg>"##
    )
}

/// The cats picture as RGBA, decoded once.
pub fn cats() -> Option<&'static image::RgbaImage> {
    static CATS: OnceLock<Option<image::RgbaImage>> = OnceLock::new();
    CATS.get_or_init(|| {
        let data = document("lazy-sunday")?["assets"]["cats"].as_str()?;
        let (_, encoded) = data.split_once(";base64,")?;
        let bytes = base64_decode(encoded)?;
        Some(image::load_from_memory(&bytes).ok()?.to_rgba8())
    })
    .as_ref()
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |byte: u8| -> Option<u32> {
        Some(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let clean: Vec<u8> = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut word = 0u32;
        for (i, &byte) in chunk.iter().enumerate() {
            word |= value(byte)? << (18 - 6 * i);
        }
        let bytes = [(word >> 16) as u8, (word >> 8) as u8, word as u8];
        out.extend_from_slice(&bytes[..chunk.len().saturating_sub(1)]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_palette_parses_with_both_variants() {
        for (id, _, kind) in SWATCHES {
            if matches!(kind, Kind::Multi | Kind::Cat) {
                assert!(
                    variant(id, false).is_some() && variant(id, true).is_some(),
                    "{id}"
                );
            }
        }
    }

    #[test]
    fn palettes_keep_their_paper_and_pattern() {
        let fuchsia = roles(7, None, None, false);
        assert_eq!(fuchsia.scheme.surface, 0xfff6fa);
        assert!(matches!(fuchsia.backdrop, Backdrop::Diagonal { .. }));
        assert!(matches!(
            roles(LAZY_SUNDAY, None, None, true).backdrop,
            Backdrop::Cats { .. }
        ));
        assert_eq!(roles(1, None, None, false).backdrop, Backdrop::Plain);
    }

    #[test]
    fn system_falls_back_to_reze_red() {
        assert_eq!(
            roles(SYSTEM, None, None, false),
            roles(1, None, None, false)
        );
    }

    #[test]
    fn stored_ids_and_legacy_seeds_pick_swatches() {
        assert_eq!(index(Some("marigold"), None), 8);
        assert_eq!(index(Some("copper"), None), REZE_RED);
        assert_eq!(index(None, Some(0x123456)), CUSTOM);
        assert_eq!(index(None, None), REZE_RED);
        assert_eq!(index(Some("rose"), None), SYSTEM);
    }

    #[test]
    fn swatches_render() {
        for index in 0..SWATCHES.len() {
            for chosen in [false, true] {
                let svg = swatch_svg(
                    index,
                    chosen,
                    Some(0x2255aa),
                    None,
                    false,
                    0xffffff,
                    0x111111,
                );
                let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default());
                assert!(tree.is_ok(), "{index}");
            }
        }
    }

    #[test]
    fn the_cats_decode() {
        let cats = cats().expect("cats picture");
        assert!(cats.width() > 400 && cats.height() > 300);
    }
}
