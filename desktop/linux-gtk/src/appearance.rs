use gtk::{gdk, gio, glib, prelude::*};
use crate::i18n::{n_, tr};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    cell::{OnceCell, RefCell},
    fmt::Write,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

thread_local! {
    static SKIN: OnceCell<Rc<Skin>> = const { OnceCell::new() };
    /// The window whose Settings changed the theme, for the crossfade.
    static FADE_ROOT: RefCell<Option<glib::WeakRef<gtk::Overlay>>> = const { RefCell::new(None) };
    /// A window is in study fullscreen, which may use its own theme.
    static FULLSCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Theme colour swatches, redrawn when the palette changes.
    static SWATCH_AREAS: RefCell<Vec<glib::WeakRef<gtk::DrawingArea>>> = const { RefCell::new(Vec::new()) };
    /// The meow, kept alive while it plays.
    static MEOW: RefCell<Option<gtk::MediaFile>> = const { RefCell::new(None) };
}

/// Qt's Pure black palette (`ui/theme.py`), which overrides every source.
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
        "secondary-container" => "#2a2a2a",
        "on-secondary-container" => "#eeeeee",
        "tertiary" => "#c8c8c8",
        "on-tertiary" => "#151515",
        "tertiary-container" => "#333333",
        "on-tertiary-container" => "#eeeeee",
        _ => return None,
    })
}

const LIMIT: usize = 2 * 1024 * 1024;
const SCHEMES: [&str; 3] = ["dark", "light", "black"];
/// Qt's starter theme (`desktop/custom_theme.py` TEMPLATE).
const THEME_TEMPLATE: &str = r##"{"format":"supermd-theme","version":1,"name":"My theme","accent":"violet","variants":{"light":{"colors":{},"background":{"pattern":"dots","color":"#7255a5","opacity":0.05,"spacing":24,"angle":0}},"dark":{"colors":{},"background":{"pattern":"dots","color":"#d4bbfc","opacity":0.04,"spacing":24,"angle":0}}},"metrics":{"controlRadius":22,"contentRadius":16,"paragraphSpacing":1.2,"codePadding":18,"headingWeight":700,"headingTracking":-0.02,"textTracking":0,"tableBorderWidth":1}}"##;
const THEME_GUIDE: &str = include_str!("../../../docs/THEMING.md");
/// Qt's theme choices, in its order; "system" follows the desktop.
const CHOICES: [(&str, &str); 4] = [("system", n_("System")), ("light", n_("Light")), ("dark", n_("Dark")), ("black", n_("Pure black"))];
/// What a theme colour swatch shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    System,
    /// Reze red: one seed, shown as the palette it makes.
    Reze,
    Mono,
    Multi,
    Cat,
    Custom,
}

/// The theme colours, in Settings order: the desktop's, Reze red, three
/// Material seeds, four multicolour palettes, the Lazy Sunday cats and a
/// custom seed.
const SWATCHES: &[(&str, &str, Kind)] = &[
    ("system", n_("System accent"), Kind::System),
    ("red", n_("Reze red"), Kind::Reze),
    ("blue", n_("Blue"), Kind::Mono),
    ("green", n_("Green"), Kind::Mono),
    ("violet", n_("Violet"), Kind::Mono),
    ("blueprint", n_("Blueprint"), Kind::Multi),
    ("lagoon", n_("Lagoon"), Kind::Multi),
    ("fuchsia", n_("Fuchsia"), Kind::Multi),
    ("marigold", n_("Marigold"), Kind::Multi),
    ("lazy-sunday", n_("Lazy Sunday"), Kind::Cat),
    ("custom", n_("Custom"), Kind::Custom),
];

/// Multicolour palettes: theme documents whose light and dark variants
/// colour the paper, ink and accent apart, with a quiet background pattern.
const PALETTE_SOURCES: &[(&str, &str)] = &[
    ("blueprint", include_str!("../../../public/palettes/blueprint.json")),
    ("lagoon", include_str!("../../../public/palettes/lagoon.json")),
    ("fuchsia", include_str!("../../../public/palettes/fuchsia.json")),
    ("marigold", include_str!("../../../public/palettes/marigold.json")),
    ("lazy-sunday", include_str!("../../../public/themes/lazy-sunday-cats.supermd-theme.json")),
];

fn palette(id: &str) -> Option<&'static Value> {
    static DOCS: std::sync::OnceLock<Vec<(&'static str, Value)>> = std::sync::OnceLock::new();
    DOCS.get_or_init(|| {
        PALETTE_SOURCES
            .iter()
            .filter_map(|(id, text)| Some((*id, serde_json::from_str(text).ok()?)))
            .collect()
    })
    .iter()
    .find(|(name, _)| *name == id)
    .map(|(_, doc)| doc)
}

/// The named accents as Material seeds (the same hues Android offers), so
/// every accent goes through one TonalSpot scheme.
const ACCENT_SEEDS: &[(&str, &str)] = &[
    ("red", "#c42424"),
    ("blue", "#386aaf"),
    ("green", "#386a57"),
    ("violet", "#7255a5"),
    ("rose", "#a34569"),
    ("amber", "#996300"),
];

/// Reze red: the accent when neither the settings nor the desktop give one.
const DEFAULT_SEED: &str = "#c42424";

macro_rules! presets {
    ($($name:literal),+) => { &[$(include_str!(concat!("../../../public/themes/", $name, ".supermd-theme.json"))),+] };
}
const PRESETS: &[&str] = presets![
    "lazy-sunday-cats"
];

const ROLES: &[(&str, &str, &str, &str)] = &[
    ("smd_background", "surface", "#17120e", "#fdf7ee"),
    ("smd_surface", "surface-low", "#251d15", "#f8eee2"),
    ("smd_surface_high", "surface-high", "#30261c", "#efe1d1"),
    ("smd_line", "outline", "#463728", "#9c8470"),
    ("smd_text", "text", "#f4e8db", "#231b14"),
    ("smd_secondary", "muted", "#cbb9a8", "#584638"),
    ("smd_accent", "primary", "#f2c492", "#79522d"),
    ("smd_on_accent", "on-primary", "#38220f", "#ffffff"),
    ("smd_primary_container", "primary-container", "#6e4b23", "#ffddbd"),
    ("smd_on_primary_container", "on-primary-container", "#ffddbd", "#2b1700"),
    // Android's other Material roles: selection and navigation wear the
    // secondary container; highlights the tertiary (the hue 60° on).
    ("smd_secondary_container", "secondary-container", "#3d3329", "#f1dfcc"),
    ("smd_on_secondary_container", "on-secondary-container", "#f1dfcc", "#251a10"),
    ("smd_tertiary", "tertiary", "#c6cb9a", "#5c6331"),
    ("smd_on_tertiary", "on-tertiary", "#2e3305", "#ffffff"),
    ("smd_tertiary_container", "tertiary-container", "#454b20", "#e1e7b4"),
    ("smd_on_tertiary_container", "on-tertiary-container", "#e1e7b4", "#1a1e00"),
];

pub(super) struct Skin {
    provider: gtk::CssProvider,
    value: RefCell<Value>,
    path: PathBuf,
}

impl Skin {
    /// The selection band (`@smd_selection`).
    pub(super) fn selection() -> gdk::RGBA {
        let hex = |rgba: gdk::RGBA| {
            format!("#{:02x}{:02x}{:02x}", (rgba.red() * 255.0).round() as u8, (rgba.green() * 255.0).round() as u8, (rgba.blue() * 255.0).round() as u8)
        };
        let band = selection(&hex(Self::role("surface")), &hex(Self::role("primary")), &hex(Self::role("text")));
        gdk::RGBA::parse(band.as_str()).unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 0.3))
    }

    /// A palette role (`surface`, `outline`, …) as GTK paints it.
    pub(super) fn role(role: &str) -> gdk::RGBA {
        SKIN.with(|slot| {
            let value = slot.get().map(|skin| skin.value.borrow());
            let empty = Value::Null;
            let value = value.as_deref().unwrap_or(&empty);
            let scheme = Self::scheme(value);
            let (dark, light) = ROLES
                .iter()
                .find(|entry| entry.1 == role)
                .map_or(("#808080", "#808080"), |entry| (entry.2, entry.3));
            let color = Self::color(Self::variant(value, scheme), scheme, Self::accent(value), role, dark, light);
            let mut rgba = gdk::RGBA::parse(color.as_ref()).unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
            if matches!(role, "surface" | "surface-low" | "surface-high" | "primary" | "primary-container") {
                // See `apply`: keep fills off GTK's opaque region so the
                // compositor still blurs behind them.
                rgba.set_alpha(rgba.alpha().min(0.985));
            }
            rgba
        })
    }

    pub(super) fn callout_appearance() -> (bool, gdk::RGBA) {
        SKIN.with(|slot| {
            let value = slot.get().map(|skin| skin.value.borrow());
            let empty = Value::Null;
            let value = value.as_deref().unwrap_or(&empty);
            let scheme = Self::scheme(value);
            let accent = Self::color(
                Self::variant(value, scheme),
                scheme,
                Self::accent(value),
                "primary",
                "#f2c492",
                "#79522d",
            );
            (scheme == "light", gdk::RGBA::parse(accent.as_ref()).unwrap())
        })
    }

    pub(super) fn media_look(vector: bool) -> crate::assets::Look {
        use crate::assets::{Look, MediaMode};
        SKIN.with(|slot| {
            let Some(skin) = slot.get() else {
                return Look {
                    mode: MediaMode::Original,
                    dark: true,
                    vector,
                    paper: [23, 18, 14],
                    ink: [244, 232, 219],
                };
            };
            let value = skin.value.borrow();
            let dark = Self::scheme(&value) != "light";
            // The colours GTK actually paints (accent presets and the
            // desktop palette included), so a figure's paper is the page.
            let color = |role: &str| {
                let rgba = Self::role(role);
                [rgba.red(), rgba.green(), rgba.blue()].map(|c| (c * 255.0).round() as u8)
            };
            let (paper, accent) = (color("surface"), color("primary"));
            Look {
                mode: MediaMode::read(
                    value[if vector { "diagrams" } else { "images" }]
                        .as_str()
                        .unwrap_or("auto"),
                ),
                dark,
                vector,
                paper,
                ink: media_ink(paper, accent),
            }
        })
    }

    /// Charts and trees in the theme's colours: text and lines from the
    /// page's ink, nodes and series from the accent roles (as Android).
    pub(super) fn visual_palette() -> smd_document::VisualPalette {
        let rgb = |rgba: gdk::RGBA| [rgba.red(), rgba.green(), rgba.blue()].map(|c| (c * 255.0).round() as u8);
        let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let role = |name: &str| hex(rgb(Self::role(name)));
        let paper = rgb(Self::role("surface"));
        let text = rgb(Self::role("text"));
        let mix = |amount: f64| hex([0, 1, 2].map(|i| (f64::from(paper[i]) * (1.0 - amount) + f64::from(text[i]) * amount).round() as u8));
        let dark = crate::svg_theme::contrast([255.0; 3], paper.map(f64::from)) > crate::svg_theme::contrast([0.0; 3], paper.map(f64::from));
        let ink = hex(media_ink(paper, rgb(Self::role("primary"))));
        let tertiary = hex(media_ink(paper, rgb(Self::role("tertiary"))));
        let error = if dark { "#f2b8b5" } else { "#b3261e" }.to_owned();
        smd_document::VisualPalette {
            background: "none".to_owned(),
            text: hex(text),
            muted: role("muted"),
            grid: mix(0.12),
            line: mix(0.5),
            edge: mix(0.45),
            node: role("secondary-container"),
            outline: ink.clone(),
            on_node: role("on-secondary-container"),
            active: role("tertiary-container"),
            on_active: role("on-tertiary-container"),
            visited: role("primary"),
            on_visited: role("on-primary"),
            series: vec![ink, tertiary, error, role("muted")],
        }
    }

    /// Ctrl+P "Toggle light and dark theme": the workspace theme becomes
    /// Light when it shows dark (or black), otherwise Dark.
    pub(super) fn toggle_dark(notify: &dyn Fn(&str)) {
        let Some(skin) = SKIN.with(|slot| slot.get().cloned()) else { return };
        let mut workspace = skin.value.borrow().clone();
        // The workspace theme as shown outside fullscreen.
        if FULLSCREEN.with(|cell| cell.get()) {
            workspace["fullscreen"] = workspace["scheme"].clone();
        }
        let next = if Self::scheme(&workspace) == "light" { "dark" } else { "light" };
        skin.update("scheme", json!(next), notify);
    }

    /// Study fullscreen switches to the fullscreen theme, when one is set.
    pub(super) fn set_fullscreen(on: bool) {
        if FULLSCREEN.with(|cell| cell.replace(on)) == on {
            return;
        }
        if let Some(skin) = SKIN.with(|slot| slot.get().cloned()) {
            // Both follow the desktop unless chosen.
            let differs = skin.value.borrow()["fullscreen"].as_str().unwrap_or("system")
                != skin.value.borrow()["scheme"].as_str().unwrap_or("system");
            if differs {
                skin.apply();
                // Formulas and diagrams are painted in the theme's ink, so
                // they re-render with it (as a settings change does).
                if let Some(fonts) = crate::fonts::ReadingFont::get() {
                    fonts.appearance_changed();
                }
            }
        }
    }

    pub(super) fn install(display: &gdk::Display) {
        let path = crate::app_dirs::config().join("native-gtk-theme.json");
        let value = std::fs::read(&path)
            .ok()
            .filter(|bytes| bytes.len() <= LIMIT + 256)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let skin = Rc::new(Self {
            provider: gtk::CssProvider::new(),
            value: RefCell::new(value),
            path,
        });
        gtk::style_context_add_provider_for_display(
            display,
            &skin.provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        skin.apply();
        SKIN.with(|cell| {
            let _ = cell.set(skin);
        });
    }

    fn scheme(value: &Value) -> &'static str {
        let known = |name: &&str| SCHEMES.contains(name) || *name == "system";
        let fullscreen = FULLSCREEN.with(|cell| cell.get())
            .then(|| value["fullscreen"].as_str().unwrap_or("system"))
            .filter(known);
        let chosen = fullscreen
            .or_else(|| value["scheme"].as_str())
            .filter(known)
            .unwrap_or("system");
        match chosen {
            "light" => "light",
            "black" => "black",
            "dark" => "dark",
            _ if system_dark() => "dark",
            _ => "light",
        }
    }

    /// The chosen accent; Reze red on first run and for retired palettes.
    fn accent(value: &Value) -> &str {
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
            palette(Self::accent(value)).unwrap_or(&value["theme"])
        }
    }

    fn variant<'a>(value: &'a Value, scheme: &str) -> &'a Value {
        let available = &Self::theme(value)["variants"];
        let desired = &available[scheme];
        if scheme == "black" && desired.is_null() {
            &available["dark"]
        } else {
            desired
        }
    }

    fn color<'a>(
        variant: &'a Value,
        scheme: &str,
        accent: &str,
        role: &str,
        dark: &'a str,
        light: &'a str,
    ) -> Cow<'a, str> {
        if scheme == "black" {
            if let Some(color) = black_role(role) {
                return Cow::Borrowed(color);
            }
        }
        // A custom theme's own colours win over a seed.
        if let Some(color) = variant["colors"][role].as_str().filter(|ink| is_hex(ink)) {
            return Cow::Borrowed(color);
        }
        if let Some(seed) = crate::seed::seed_of(accent) {
            if let Some(color) = crate::seed::role(seed, scheme != "light", role) {
                return Cow::Owned(color);
            }
        }
        // A named accent is a seed too.
        if let Some(seed) = ACCENT_SEEDS
            .iter()
            .find(|(name, _)| *name == accent)
            .and_then(|(_, hex)| crate::seed::seed_of(hex))
        {
            if let Some(color) = crate::seed::role(seed, scheme != "light", role) {
                return Cow::Owned(color);
            }
        }
        // A palette fills any role it leaves out from its own seed.
        if let Some(seed) = palette(accent)
            .and_then(|doc| doc["seed"].as_str())
            .and_then(crate::seed::seed_of)
        {
            if let Some(color) = crate::seed::role(seed, scheme != "light", role) {
                return Cow::Owned(color);
            }
        }
        // The desktop's Material palette, else Reze red.
        if accent == "system" {
            if let Some(color) = system_color(scheme, role) {
                return Cow::Borrowed(color);
            }
        }
        crate::seed::seed_of(DEFAULT_SEED)
            .and_then(|seed| crate::seed::role(seed, scheme != "light", role))
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(if scheme == "light" { light } else { dark }))
    }

    fn apply(&self) {
        let value = self.value.borrow();
        let scheme = Self::scheme(&value);
        let theme = Self::theme(&value);
        let variant = Self::variant(&value, scheme);
        let mut css = crate::settings::scale_css(include_str!("style.css"));
        let mut ink = std::collections::HashMap::new();
        for &(token, role, dark, light) in ROLES {
            let color = Self::color(variant, scheme, Self::accent(&value), role, dark, light);
            let color = color.into_owned();
            ink.insert(token, color.clone());
            if matches!(token, "smd_background" | "smd_surface" | "smd_surface_high" | "smd_accent" | "smd_primary_container") {
                // A hair under opaque: GTK 4 then reports no opaque region to
                // the compositor, so Hyprland blurs the wallpaper behind the
                // window (as it does for the Qt build) instead of skipping it.
                writeln!(css, "@define-color {token} alpha({color}, 0.985);").unwrap();
            } else {
                writeln!(css, "@define-color {token} {color};").unwrap();
            }
        }
        writeln!(css, "@define-color smd_selection {};", selection(&ink["smd_background"], &ink["smd_accent"], &ink["smd_text"])).unwrap();
        for (area, selector) in [
            ("reader", ".supermd-window"),
            ("sidebar", ".workspace-drawer"),
            ("toolbar", ".window-header"),
        ] {
            // Layers from the top: the pattern, then the artwork's veil and picture.
            let mut layers: Vec<Layer> = Vec::new();
            if area == "reader" {
                layers.extend(pattern_layers(&variant["background"]));
            }
            layers.extend(artwork_layers(
                theme,
                &variant["artwork"][area],
                if area == "reader" {
                    "smd_background"
                } else {
                    "smd_surface"
                },
            ));
            if !layers.is_empty() {
                let list = |part: fn(&Layer) -> &str| layers.iter().map(part).collect::<Vec<_>>().join(", ");
                writeln!(
                    css,
                    "{selector} {{ background-image: {}; background-position: {}; background-size: {}; background-repeat: {}; }}",
                    list(|layer| &layer.image),
                    list(|layer| &layer.position),
                    list(|layer| &layer.size),
                    list(|layer| &layer.repeat),
                )
                .unwrap();
            }
        }
        self.provider.load_from_data(&css);
        SWATCH_AREAS.with(|areas| {
            areas.borrow_mut().retain(|area| area.upgrade().inspect(|area| area.queue_draw()).is_some());
        });
        crate::glass::refresh();
    }

    fn update(&self, key: &str, next: Value, notify: &dyn Fn(&str)) {
        if matches!(key, "scheme" | "fullscreen" | "accent" | "theme") && self.value.borrow()[key] != next {
            crossfade();
        }
        self.value.borrow_mut()[key] = next;
        self.apply();
        if let Some(fonts) = crate::fonts::ReadingFont::get() {
            fonts.appearance_changed();
        }
        if let Err(error) = self.persist() {
            notify(&trf!("Could not save appearance. {error}", error = error));
        }
    }

    fn persist(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.value.borrow().to_string();
        gio::File::for_path(&self.path)
            .replace_contents(
                text.as_bytes(),
                None,
                false,
                gio::FileCreateFlags::PRIVATE,
                gio::Cancellable::NONE,
            )
            .map_err(std::io::Error::other)?;
        Ok(())
    }

    pub(super) fn controls(root: &gtk::Overlay, notify: Rc<dyn Fn(&str)>) -> gtk::Box {
        let section = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let Some(skin) = SKIN.with(|slot| slot.get().cloned()) else {
            return section;
        };
        section.set_spacing(12);
        section.append(&crate::settings::heading(tr("Appearance")));
        section.append(&crate::settings::note(tr(
            "System follows your desktop colors. Fullscreen can have a different theme.",
        )));
        let theme_card = crate::settings::card();
        for (key, title, default) in [
            ("scheme", n_("Workspace theme"), "system"),
            ("fullscreen", n_("Fullscreen theme"), "system"),
        ] {
            let theme_row = gtk::Box::new(gtk::Orientation::Vertical, 10);
            theme_row.add_css_class("appearance-row");
            theme_row.append(&gtk::Label::builder().label(tr(title)).xalign(0.0).build());
            let modes = gtk::Box::builder().spacing(2).accessible_role(gtk::AccessibleRole::Group).build();
            modes.add_css_class("mode-switcher");
            modes.add_css_class("settings-modes");
            modes.set_homogeneous(true);
            modes.update_property(&[gtk::accessible::Property::Label(tr(title))]);
            let current = skin.value.borrow()[key]
                .as_str()
                .filter(|name| CHOICES.iter().any(|(id, _)| id == name))
                .unwrap_or(default)
                .to_owned();
            let mut group: Option<gtk::ToggleButton> = None;
            for (mode, label) in CHOICES {
                let button = gtk::ToggleButton::with_label(tr(label));
                button.set_group(group.as_ref());
                group.get_or_insert_with(|| button.clone());
                button.set_active(mode == current);
                let reference = skin.clone();
                let report = notify.clone();
                button.connect_toggled(move |button| {
                    if button.is_active() {
                        reference.update(key, json!(mode), report.as_ref());
                    }
                });
                modes.append(&button);
            }
            theme_row.append(&modes);
            theme_card.append(&theme_row);
        }
        // Theme colour, as Qt; a custom theme brings its own colours.
        let accent_row = gtk::Box::new(gtk::Orientation::Vertical, 10);
        accent_row.add_css_class("appearance-row");
        accent_row.append(&gtk::Label::builder().label(tr("Theme color")).xalign(0.0).build());
        FADE_ROOT.with(|cell| cell.replace(Some(root.downgrade())));
        let chosen = Self::accent(&skin.value.borrow()).to_owned();
        let swatches = Swatches::new(&chosen);
        swatches.flow.set_sensitive(skin.value.borrow()["theme"]["variants"].is_null());
        // The custom colour picker, under the swatches while Custom is chosen.
        let custom_picker = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(260)
            .build();
        let build_picker = {
            let reference = skin.clone();
            let report = notify.clone();
            let marks = swatches.clone();
            let reveal = custom_picker.downgrade();
            move |seed: crate::seed::Rgb| -> gtk::Widget {
                let apply_to = reference.clone();
                let apply_report = report.clone();
                let reset_to = reference.clone();
                let reset_report = report.clone();
                let reset_marks = marks.clone();
                let reset_reveal = reveal.clone();
                crate::seed_picker::picker(
                    seed,
                    Rc::new(move |rgb| apply_to.update("accent", json!(crate::seed::hex(rgb)), apply_report.as_ref())),
                    Rc::new(move || {
                        reset_to.update("accent", json!("red"), reset_report.as_ref());
                        reset_marks.mark("red");
                        if let Some(revealer) = reset_reveal.upgrade() {
                            revealer.set_reveal_child(false);
                        }
                    }),
                )
                .upcast()
            }
        };
        let build_picker = Rc::new(build_picker);
        if let Some(seed) = crate::seed::seed_of(&chosen) {
            custom_picker.set_child(Some(&build_picker(seed)));
            custom_picker.set_reveal_child(true);
        }
        for (index, (id, _, kind)) in SWATCHES.iter().enumerate() {
            let reference = skin.clone();
            let report = notify.clone();
            let reveal = custom_picker.downgrade();
            let rebuild = build_picker.clone();
            let marks = swatches.clone();
            swatches.buttons[index].connect_clicked(move |_| {
                let current = Self::accent(&reference.value.borrow()).to_owned();
                let next = if *kind == Kind::Custom {
                    match crate::seed::seed_of(&current) {
                        Some(_) => current.clone(),
                        None => {
                            let primary = Self::role("primary");
                            let rgb = [primary.red(), primary.green(), primary.blue()]
                                .map(|c| (c * 255.0).round() as u32);
                            crate::seed::hex(crate::seed::near((rgb[0] << 16) | (rgb[1] << 8) | rgb[2]))
                        }
                    }
                } else {
                    (*id).to_owned()
                };
                marks.mark(&next);
                if next != current {
                    reference.update("accent", json!(next), report.as_ref());
                    if *kind == Kind::Cat {
                        meow();
                    }
                }
                if let Some(revealer) = reveal.upgrade() {
                    match crate::seed::seed_of(&next) {
                        Some(seed) => {
                            if revealer.child().is_none() || next != current {
                                revealer.set_child(Some(&rebuild(seed)));
                            }
                            revealer.set_reveal_child(true);
                        }
                        None => revealer.set_reveal_child(false),
                    }
                }
            });
        }
        accent_row.append(&swatches.flow);
        accent_row.append(&swatches.caption);
        accent_row.append(&custom_picker);
        accent_row.append(&crate::settings::note(tr(
            "Each color tints the whole app, paper included. System follows your desktop accent; multicolor palettes add a quiet background pattern.",
        )));
        theme_card.append(&accent_row);
        let report = notify.clone();
        let motion = skin.value.borrow()["motion"].as_bool().unwrap_or(true);
        let motion_row = crate::settings::switch_row(
            tr("Expressive motion"),
            Some(tr("Springy transitions. Off when the desktop turns animations off.")),
            motion,
            move |on| set_motion(on, report.as_ref()),
        );
        if let Some(switch) = motion_row.last_child().and_downcast::<gtk::Switch>() {
            watch_motion(&switch, false);
        }
        theme_card.append(&motion_row);
        let picker_field = swatches.clone();
        section.append(&theme_card);
        section.append(&crate::settings::heading(tr("Custom theme")));
        let custom = crate::settings::card();
        let presets: Vec<Value> = PRESETS
            .iter()
            .filter_map(|input| serde_json::from_str(input).ok())
            .collect();
        let mut names = vec![tr("Built-in appearance")];
        names.extend(presets.iter().filter_map(|theme| theme["name"].as_str()));
        let picker = crate::choice::ChoiceField::from_strings(&names);
        let current = gtk::Label::builder().xalign(0.0).wrap(true).build();
        current.set_text(
            skin.value.borrow()["theme"]["name"]
                .as_str()
                .unwrap_or(tr("Built-in appearance")),
        );
        if let Some(index) = names
            .iter()
            .position(|name| *name == current.text().as_str())
        {
            picker.set_selected(index as u32);
        }
        row(&custom, tr("Theme preset"), picker.widget());
        let reference = skin.clone();
        let display = current.downgrade();
        let report = notify.clone();
        picker.connect_selected_notify(move |picker| {
            let next = presets
                .get(picker.selected().wrapping_sub(1) as usize)
                .cloned()
                .unwrap_or_default();
            if let Some(label) = display.upgrade() {
                label.set_text(next["name"].as_str().unwrap_or(tr("Built-in appearance")));
            }
            picker_field.flow.set_sensitive(next["variants"].is_null());
            reference.update("theme", next, report.as_ref());
        });
        let file = gtk::Button::with_label(tr("Import theme…"));
        file.add_css_class("pill");
        // As Qt: a starter file (or the active theme) and the reference.
        let export = gtk::Button::with_label(tr("Export template…"));
        export.add_css_class("pill");
        let guide = gtk::Button::with_label(tr("Authoring guide"));
        guide.add_css_class("pill");
        let theme_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        theme_actions.set_halign(gtk::Align::Start);
        theme_actions.append(&file);
        theme_actions.append(&export);
        theme_actions.append(&guide);
        row(&custom, tr("Active theme"), &current);
        section.append(&custom);
        section.append(&theme_actions);
        section.append(&crate::settings::heading(tr("Images & diagrams")));
        section.append(&crate::settings::note(tr(
            "Auto adapts neutral ink and paper, preserving readable colours. Theme monochrome recolours the whole image. Separation keeps original colours and adds a readable backing. Original files and PDF exports are unchanged.",
        )));
        let media = crate::settings::card();
        section.append(&media);
        for (key, label) in [
            ("images", n_("Image appearance")),
            ("diagrams", n_("Diagram appearance")),
        ] {
            let choices = crate::assets::MediaMode::CHOICES;
            let field = crate::choice::ChoiceField::from_strings(&choices.map(|(title, _)| tr(title)));
            let state = skin.value.borrow()[key]
                .as_str()
                .unwrap_or("auto")
                .to_owned();
            field.set_selected(choices.iter().position(|(_, id)| state == *id).unwrap_or(2) as u32);
            row(&media, tr(label), field.widget());
            let reference = skin.clone();
            let report = notify.clone();
            field.connect_selected_notify(move |field| {
                if let Some((_, mode)) = choices.get(field.selected() as usize) {
                    reference.update(key, json!(mode), report.as_ref());
                }
            });
        }
        let parent = root
            .root()
            .and_downcast::<gtk::Window>()
            .map(|window| window.downgrade());
        {
            let (owner, reference, report) = (parent.clone(), skin.clone(), notify.clone());
            export.connect_clicked(move |_| {
                let Some(parent) = owner.as_ref().and_then(glib::WeakRef::upgrade) else { return };
                let active = reference.value.borrow()["theme"].clone();
                let theme = if active.is_object() { active } else { serde_json::from_str(THEME_TEMPLATE).unwrap_or_default() };
                let name = format!("{}.json", theme["name"].as_str().unwrap_or("My theme").replace(['/', '\\'], "-"));
                let dialog = gtk::FileDialog::builder().title(tr("Export template…")).modal(true).initial_name(name).build();
                let report = report.clone();
                dialog.save(Some(&parent), gio::Cancellable::NONE, move |result| {
                    let Ok(file) = result else { return };
                    let text = serde_json::to_string_pretty(&theme).unwrap_or_default() + "\n";
                    match file.replace_contents(text.as_bytes(), None, false, gio::FileCreateFlags::NONE, gio::Cancellable::NONE) {
                        Ok(_) => report(&trf!("Exported {name}", name = file.basename().unwrap_or_default().display())),
                        Err(error) => report(&trf!("Could not export the note. {error}", error = error)),
                    }
                });
            });
            let (owner, report) = (parent.clone(), notify.clone());
            guide.connect_clicked(move |button| {
                // The reference ships inside the app and opens as a note tab.
                let path = crate::app_dirs::cache().join("Theme authoring guide.md");
                let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, THEME_GUIDE));
                let app = owner.as_ref().and_then(glib::WeakRef::upgrade).and_then(|window| window.application());
                match (written, app) {
                    (Ok(()), Some(app)) => {
                        crate::settings::close_from(button);
                        app.open(&[gio::File::for_path(&path)], "");
                    }
                    (Err(error), _) => report(&trf!("Could not open link. {error}", error = error)),
                    _ => {}
                }
            });
        }
        let title = current.downgrade();
        file.connect_clicked(move |_| {
            let Some(parent) = parent.as_ref().and_then(glib::WeakRef::upgrade) else {
                return;
            };
            let dialog = gtk::FileDialog::builder()
                .title(tr("Import Reze theme"))
                .modal(true)
                .build();
            let reference = skin.clone();
            let show_title = title.clone();
            let report = notify.clone();
            dialog.open(Some(&parent), gio::Cancellable::NONE, move |result| {
                if let Ok(file) = result {
                    reference.import(&file, show_title, report);
                }
            });
        });
        section
    }

    fn import(
        self: &Rc<Self>,
        file: &gio::File,
        title: glib::WeakRef<gtk::Label>,
        notify: Rc<dyn Fn(&str)>,
    ) {
        let Some(engine) = crate::engine_path() else {
            notify(tr("The native theme validator is unavailable."));
            return;
        };
        let loaded = file.path().and_then(|path| {
            let length = path.metadata().ok()?.len();
            if length > LIMIT as u64 {
                return None;
            }
            std::fs::read_to_string(path)
                .ok()
                .filter(|text| text.len() <= LIMIT)
        });
        let Some(input) = loaded else {
            notify(tr("Choose a theme JSON file under 2 MB."));
            return;
        };
        let Ok(worker) = gio::Subprocess::newv(
            &[engine.as_os_str(), std::ffi::OsStr::new("validate-theme")],
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_PIPE
                | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            notify(tr("Could not start the native theme validator."));
            return;
        };
        let skin = self.clone();
        worker.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |result| {
            let response = result
                .ok()
                .and_then(|(output, _)| output)
                .and_then(|output| serde_json::from_str::<Value>(&output).ok());
            if let Some(response) = response {
                if response["theme"].is_object() {
                    let theme = response["theme"].clone();
                    if let Some(label) = title.upgrade() {
                        label.set_text(theme["name"].as_str().unwrap_or(tr("Imported theme")));
                    }
                    skin.update("theme", theme, notify.as_ref());
                    return;
                }
                if let Some(error) = response["error"].as_str() {
                    notify(error);
                    return;
                }
            }
            notify(tr("Could not validate the theme."));
        });
    }
}

fn row(section: &gtk::Box, title: &str, control: &impl IsA<gtk::Widget>) {
    // Label above a full-width control, as in the Qt Settings pop-up.
    let row = gtk::Box::new(gtk::Orientation::Vertical, 10);
    row.add_css_class("appearance-row");
    row.append(
        &gtk::Label::builder()
            .label(title)
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    control
        .as_ref()
        .update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(control);
    section.append(&row);
}

fn is_hex(color: &str) -> bool {
    color
        .strip_prefix('#')
        .is_some_and(|rgb| rgb.len() == 6 && rgb.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// One CSS background layer.
struct Layer {
    image: String,
    position: String,
    size: String,
    repeat: String,
}

impl Layer {
    fn new(image: String, position: &str, size: String, repeat: &str) -> Self {
        Self { image, position: position.into(), size, repeat: repeat.into() }
    }
}

/// A theme's background pattern, drawn as the web edition draws it
/// (`src/customTheme.ts`): the app's own geometry, never theme-supplied SVG.
fn pattern_layers(background: &Value) -> Vec<Layer> {
    let Some(color) = background["color"].as_str().filter(|ink| is_hex(ink)) else { return Vec::new() };
    let number = |key: &str, fallback: f64, low: f64, high: f64| {
        background[key].as_f64().filter(|value| value.is_finite()).unwrap_or(fallback).clamp(low, high)
    };
    let opacity = number("opacity", 0.06, 0.0, 0.25);
    let spacing = number("spacing", 24.0, 12.0, 192.0).round();
    let angle = number("angle", 0.0, 0.0, 360.0);
    let ink = format!("alpha({color}, {opacity:.3})");
    let tile = format!("{spacing}px {spacing}px");
    match background["pattern"].as_str() {
        Some("dots") => vec![Layer::new(format!("radial-gradient(circle, {ink} 1.3px, transparent 1.8px)"), "0 0", tile, "repeat")],
        Some("grid") => vec![
            Layer::new(format!("linear-gradient({ink} 1px, transparent 1px)"), "0 0", tile.clone(), "repeat"),
            Layer::new(format!("linear-gradient(90deg, {ink} 1px, transparent 1px)"), "0 0", tile, "repeat"),
        ],
        Some("diagonal") => {
            let angle = if angle == 0.0 { 45.0 } else { angle };
            let gap = spacing - 1.0;
            vec![Layer::new(
                format!("repeating-linear-gradient({angle}deg, transparent 0px, transparent {gap}px, {ink} {gap}px, {ink} {spacing}px)"),
                "0 0",
                "auto".into(),
                "no-repeat",
            )]
        }
        Some("gradient") => vec![Layer::new(format!("linear-gradient({angle}deg, transparent, {ink})"), "0 0", "auto".into(), "no-repeat")],
        Some("paws") => {
            let size = number("size", 24.0, 8.0, 64.0).min(spacing * 0.8);
            paw_tile(color, opacity, spacing, size, angle)
                .map(|uri| vec![Layer::new(format!("url(\"{uri}\")"), "0 0", tile, "repeat")])
                .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// The web edition's paw print as a repeat tile, rendered once at 2x.
fn paw_tile(color: &str, opacity: f64, spacing: f64, size: f64, angle: f64) -> Option<String> {
    let half = spacing / 2.0;
    let scale = size / 32.0;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{spacing}" height="{spacing}" viewBox="0 0 {spacing} {spacing}"><g fill="{color}" opacity="{opacity}" transform="translate({half} {half}) rotate({angle}) scale({scale}) translate(-16 -16)"><ellipse cx="6" cy="12" rx="3.6" ry="5" transform="rotate(-28 6 12)"/><ellipse cx="13" cy="6.5" rx="3.5" ry="4.8" transform="rotate(-9 13 6.5)"/><ellipse cx="21" cy="7" rx="3.5" ry="4.8" transform="rotate(12 21 7)"/><ellipse cx="27" cy="13" rx="3.5" ry="4.8" transform="rotate(30 27 13)"/><path d="M7.5 24c0-4 5-11 9-11s9 7 9 11c0 6-6 3-9 3s-9 3-9-3Z"/></g></svg>"#
    );
    let mut hash = DefaultHasher::new();
    svg.hash(&mut hash);
    let directory = glib::user_cache_dir().join("super-md/native-gtk-artwork");
    let file = directory.join(format!("paws-{:016x}.png", hash.finish()));
    if !file.is_file() {
        let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).ok()?;
        let side = (spacing * 2.0) as u32;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side)?;
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(2.0, 2.0), &mut pixmap.as_mut());
        let texture = gdk::MemoryTexture::new(
            side as i32,
            side as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &glib::Bytes::from(pixmap.data()),
            side as usize * 4,
        );
        std::fs::create_dir_all(directory).ok()?;
        texture.save_to_png(&file).ok()?;
    }
    Some(gio::File::for_path(&file).uri().to_string())
}

fn artwork_layers(theme: &Value, art: &Value, surface: &str) -> Vec<Layer> {
    artwork_style(theme, art, surface)
        .map(|(uri, alpha, position, sizing)| {
            vec![
                Layer::new(format!("linear-gradient(alpha(@{surface}, {alpha}), alpha(@{surface}, {alpha}))"), "center", "cover".into(), "no-repeat"),
                Layer::new(format!("url(\"{uri}\")"), position, sizing.into(), "no-repeat"),
            ]
        })
        .unwrap_or_default()
}

fn artwork_style(theme: &Value, art: &Value, surface: &str) -> Option<(String, f64, &'static str, &'static str)> {
    let id = art["image"].as_str()?;
    let image = if let Some(key) = id.strip_prefix("asset:") {
        theme["assets"][key].as_str()?
    } else {
        id
    };
    if image.len() > 700_000 {
        return None;
    }
    let mut hash = DefaultHasher::new();
    image.hash(&mut hash);
    let directory = crate::app_dirs::cache().join("native-gtk-artwork");
    let file = directory.join(format!("{:016x}.png", hash.finish()));
    if !file.is_file() {
        let texture = crate::assets::Image::Embedded(Arc::from(image)).texture(
            1440.0,
            960.0,
            6 * 1024 * 1024,
        )?;
        std::fs::create_dir_all(directory).ok()?;
        texture.save_to_png(&file).ok()?;
    }
    let uri = gio::File::for_path(&file).uri();
    let alpha = 1.0 - art["opacity"].as_f64().unwrap_or(0.06).clamp(0.0, 0.25);
    let sizing = if art["fit"].as_str() == Some("contain") {
        "contain"
    } else {
        "cover"
    };
    let position = match art["position"].as_str().unwrap_or("center") {
        "left" => "left center",
        "right" => "right center",
        "top" => "center top",
        "bottom" => "center bottom",
        "top-left" => "left top",
        "top-right" => "right top",
        "bottom-left" => "left bottom",
        "bottom-right" => "right bottom",
        _ => "center",
    };
    let _ = surface;
    Some((uri.to_string(), alpha, position, sizing))
}

/// The desktop's Material palette, read like the Qt edition's `read_system_palette`.
/// It applies only when its mode matches the chosen dark or light scheme.
fn system_color(scheme: &str, role: &str) -> Option<&'static str> {
    thread_local! {
        static PALETTE: std::cell::OnceCell<Option<(String, Vec<(&'static str, &'static str)>)>> =
            const { std::cell::OnceCell::new() };
    }
    let name = match role {
        "surface" => "surface",
        "surface-low" => "surfaceContainerLow",
        "surface-high" => "surfaceContainerHigh",
        "outline" => "outlineVariant",
        "text" => "onSurface",
        "muted" => "onSurfaceVariant",
        "primary" => "primary",
        "on-primary" => "onPrimary",
        "primary-container" => "primaryContainer",
        "on-primary-container" => "onPrimaryContainer",
        "secondary-container" => "secondaryContainer",
        "on-secondary-container" => "onSecondaryContainer",
        "tertiary" => "tertiary",
        "on-tertiary" => "onTertiary",
        "tertiary-container" => "tertiaryContainer",
        "on-tertiary-container" => "onTertiaryContainer",
        _ => return None,
    };
    PALETTE.with(|cell| {
        let (mode, colors) = cell
            .get_or_init(|| {
                let path = std::env::var_os("SUPERMD_SYSTEM_PALETTE")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        std::env::var_os("XDG_STATE_HOME")
                            .map(PathBuf::from)
                            .unwrap_or_else(|| glib::home_dir().join(".local/state"))
                            .join("caelestia/scheme.json")
                    });
                let bytes = std::fs::read(path).ok().filter(|bytes| bytes.len() <= 100_000)?;
                let data: Value = serde_json::from_slice(&bytes).ok()?;
                let mode = data["mode"].as_str()?.to_owned();
                let table = data.get("colours").or_else(|| data.get("colors"))?.as_object()?;
                let colors = table
                    .iter()
                    .filter_map(|(key, value)| {
                        let raw = value.as_str()?.trim_start_matches('#');
                        (raw.len() == 6 && raw.chars().all(|c| c.is_ascii_hexdigit())).then(|| {
                            let key: &'static str = Box::leak(key.clone().into_boxed_str());
                            let value: &'static str =
                                Box::leak(format!("#{}", raw.to_ascii_lowercase()).into_boxed_str());
                            (key, value)
                        })
                    })
                    .collect();
                Some((mode, colors))
            })
            .as_ref()?;
        let wanted = if scheme == "light" { "light" } else { "dark" };
        if scheme == "black" || mode != wanted {
            return None;
        }
        colors.iter().find(|(key, _)| *key == name).map(|(_, value)| *value)
    })
}

/// Whether the desktop prefers dark: the Caelestia palette's mode, else the
/// GNOME colour-scheme key, else GTK's dark preference (Qt's `detect_system_dark`).
fn system_dark() -> bool {
    thread_local! {
        static DARK: std::cell::OnceCell<bool> = const { std::cell::OnceCell::new() };
    }
    DARK.with(|cell| {
        *cell.get_or_init(|| {
            let palette = std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| glib::home_dir().join(".local/state"))
                .join("caelestia/scheme.json");
            if let Some(mode) = std::fs::read(palette)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|data| data["mode"].as_str().map(str::to_owned))
            {
                return mode != "light";
            }
            let gnome = gio::SettingsSchemaSource::default()
                .and_then(|source| source.lookup("org.gnome.desktop.interface", true))
                .filter(|schema| schema.has_key("color-scheme"))
                .map(|_| gio::Settings::new("org.gnome.desktop.interface").string("color-scheme"));
            if let Some(scheme) = gnome {
                if scheme.contains("dark") {
                    return true;
                }
                if scheme.contains("light") {
                    return false;
                }
            }
            gtk::Settings::default().is_none_or(|settings| settings.is_gtk_application_prefer_dark_theme())
        })
    })
}

/// Rebuild the stylesheet (after interface text size or focus changes).
pub(super) fn refresh() {
    if let Some(skin) = SKIN.with(|slot| slot.get().cloned()) {
        skin.apply();
    }
}

/// Whether Expressive motion is on (the setting, not the desktop's).
pub(super) fn motion() -> bool {
    SKIN.with(|slot| slot.get().and_then(|skin| skin.value.borrow()["motion"].as_bool())).unwrap_or(true)
}

thread_local! {
    /// Switches showing the motion setting; `true` marks "Reduce motion".
    static MOTION_SWITCHES: RefCell<Vec<(glib::WeakRef<gtk::Switch>, bool)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn watch_motion(switch: &gtk::Switch, inverted: bool) {
    MOTION_SWITCHES.with(|all| all.borrow_mut().push((switch.downgrade(), inverted)));
}

/// Turn Expressive motion on or off and keep every switch showing it in step.
pub(super) fn set_motion(on: bool, notify: &dyn Fn(&str)) {
    if let Some(skin) = SKIN.with(|slot| slot.get().cloned()) {
        if skin.value.borrow()["motion"].as_bool().unwrap_or(true) != on {
            skin.update("motion", json!(on), notify);
        }
    }
    apply_motion();
    let switches: Vec<_> = MOTION_SWITCHES.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|(switch, _)| switch.upgrade().is_some());
        all.iter().filter_map(|(switch, inverted)| switch.upgrade().map(|switch| (switch, *inverted))).collect()
    });
    for (switch, inverted) in switches {
        if switch.is_active() != (on != inverted) {
            switch.set_active(on != inverted);
        }
    }
}

pub(super) fn apply_motion() {
    thread_local! {
        static SYSTEM: std::cell::OnceCell<bool> = const { std::cell::OnceCell::new() };
    }
    let Some(settings) = gtk::Settings::default() else { return };
    let system = SYSTEM.with(|cell| *cell.get_or_init(|| settings.is_gtk_enable_animations()));
    let wanted = SKIN
        .with(|slot| slot.get().map(|skin| skin.value.borrow()["motion"].as_bool()))
        .flatten()
        .unwrap_or(true);
    settings.set_gtk_enable_animations(system && wanted);
}

/// The Qt reader's `mediaTone` ink: the theme accent, blended towards black
/// or white in 5% steps until it reaches 4.5:1 against the paper, so diagram
/// lines and labels take the accent colour instead of plain text colour.
fn media_ink(paper: [u8; 3], accent: [u8; 3]) -> [u8; 3] {
    let to_rgb = |c: [u8; 3]| c.map(f64::from);
    let paper_rgb = to_rgb(paper);
    let target = if crate::svg_theme::contrast([0.0; 3], paper_rgb) > crate::svg_theme::contrast([255.0; 3], paper_rgb) {
        [0.0; 3]
    } else {
        [255.0; 3]
    };
    let mut ink = accent;
    let mut step = 1;
    while crate::svg_theme::contrast(to_rgb(ink), paper_rgb) < 4.5 && step <= 20 {
        let t = f64::from(step) / 20.0;
        ink = [0, 1, 2].map(|i| (f64::from(accent[i]) * (1.0 - t) + target[i] * t).round() as u8);
        step += 1;
    }
    ink
}

/// The selection band: an opaque accent tint on the paper, as strong as it
/// can be (up to 40 %) while text and formula glyphs, which keep the body
/// ink, still read at 4.5:1 on it, in any theme and accent.
fn selection(paper: &str, accent: &str, text: &str) -> String {
    let rgb = |hex: &str| {
        let c = gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
        [c.red(), c.green(), c.blue()].map(|v| f64::from(v) * 255.0)
    };
    let (paper, accent, text) = (rgb(paper), rgb(accent), rgb(text));
    let band = (0..=10)
        .rev()
        .map(|step| [0, 1, 2].map(|i| paper[i] + (accent[i] - paper[i]) * 0.04 * f64::from(step)))
        .find(|band| crate::svg_theme::contrast(text, *band) >= 4.5)
        .unwrap_or(paper);
    format!("#{:02x}{:02x}{:02x}", band[0].round() as u8, band[1].round() as u8, band[2].round() as u8)
}

/// Fade the window from its look before a theme change to the new one, so
/// colours never jump or flash.
fn crossfade() {
    let Some(root) = FADE_ROOT.with(|cell| cell.borrow().as_ref().and_then(glib::WeakRef::upgrade)) else {
        return;
    };
    if !crate::motion::enabled(root.upcast_ref()) || !root.is_mapped() || root.width() < 1 {
        return;
    }
    let image = gtk::WidgetPaintable::new(Some(&root)).current_image();
    let picture = gtk::Picture::for_paintable(&image);
    picture.set_can_target(false);
    picture.set_can_focus(false);
    picture.set_content_fit(gtk::ContentFit::Fill);
    picture.add_css_class("theme-crossfade");
    root.add_overlay(&picture);
    let start = std::cell::Cell::new(None::<i64>);
    let host = root.downgrade();
    picture.add_tick_callback(move |picture, clock| {
        let now = clock.frame_time();
        let began = *start.get().get_or_insert(now);
        start.set(Some(began));
        let t = ((now - began) as f64 / 360_000.0).clamp(0.0, 1.0);
        // Material's emphasized decelerate, roughly.
        let eased = 1.0 - (1.0 - t).powi(3);
        picture.set_opacity(1.0 - eased);
        if t >= 1.0 {
            if let Some(root) = host.upgrade() {
                root.remove_overlay(picture);
            }
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

/// The theme colour swatches: a row of round buttons. The chosen one morphs
/// into a rounded square, the Material 3 Expressive shape change.
#[derive(Clone)]
struct Swatches {
    flow: gtk::FlowBox,
    caption: gtk::Label,
    buttons: Rc<Vec<gtk::Button>>,
}

impl Swatches {
    fn new(chosen: &str) -> Self {
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(2)
            .row_spacing(2)
            .min_children_per_line(6)
            .max_children_per_line(11)
            .homogeneous(true)
            .accessible_role(gtk::AccessibleRole::RadioGroup)
            .build();
        flow.add_css_class("accent-swatches");
        flow.update_property(&[gtk::accessible::Property::Label(tr("Theme color"))]);
        let caption = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["settings-note", "accent-caption"])
            .build();
        let mut buttons = Vec::new();
        for &(id, label, kind) in SWATCHES {
            let area = gtk::DrawingArea::builder().content_width(44).content_height(44).build();
            let button = gtk::Button::builder()
                .child(&area)
                .accessible_role(gtk::AccessibleRole::Radio)
                .css_classes(["accent-swatch"])
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build();
            button.set_overflow(gtk::Overflow::Hidden);
            if kind == Kind::Cat {
                button.add_css_class("cat");
            }
            button.update_property(&[gtk::accessible::Property::Label(tr(label))]);
            crate::glass::tip(&button, tr(label));
            let owner = button.downgrade();
            area.set_draw_func(move |_, cairo, width, height| {
                let chosen = owner.upgrade().is_some_and(|button| button.has_css_class("chosen"));
                draw_swatch(cairo, width as f64, height as f64, id, kind, chosen);
            });
            SWATCH_AREAS.with(|areas| areas.borrow_mut().push(area.downgrade()));
            flow.insert(&button, -1);
            buttons.push(button);
        }
        let swatches = Self { flow, caption, buttons: Rc::new(buttons) };
        swatches.mark(chosen);
        swatches
    }

    /// Shows `accent` as chosen; a hex seed is the Custom swatch.
    fn mark(&self, accent: &str) {
        let chosen = if crate::seed::seed_of(accent).is_some() {
            Some(SWATCHES.len() - 1)
        } else {
            SWATCHES.iter().position(|(id, ..)| *id == accent)
        };
        for (index, button) in self.buttons.iter().enumerate() {
            let on = Some(index) == chosen;
            if on {
                button.add_css_class("chosen");
            } else {
                button.remove_css_class("chosen");
            }
            button.update_state(&[gtk::accessible::State::Checked(if on { gtk::AccessibleTristate::True } else { gtk::AccessibleTristate::False })]);
            if let Some(area) = button.child() {
                area.queue_draw();
            }
        }
        let text = chosen.map(|index| {
            let (_, label, kind) = SWATCHES[index];
            let kind = match kind {
                Kind::System => tr("Follows your desktop"),
                Kind::Reze => tr("Reze palette"),
                Kind::Mono => tr("Material palette from one color"),
                Kind::Multi => tr("Multicolor palette"),
                Kind::Cat => tr("Cozy cats behind your notes"),
                Kind::Custom => tr("Your own color"),
            };
            format!("{} · {kind}", tr(label))
        });
        self.caption.set_text(text.as_deref().unwrap_or(""));
    }
}

/// The colours a swatch shows, for the scheme in use.
fn swatch_colors(id: &str, kind: Kind, dark: bool) -> Vec<gdk::RGBA> {
    let parse = |hex: &str| gdk::RGBA::parse(hex).ok();
    let seeded = |seed: &str, roles: &[&str]| -> Vec<gdk::RGBA> {
        crate::seed::seed_of(seed)
            .map(|seed| roles.iter().filter_map(|role| crate::seed::role(seed, dark, role)).filter_map(|hex| parse(&hex)).collect())
            .unwrap_or_default()
    };
    match kind {
        Kind::Reze => seeded(DEFAULT_SEED, &["primary", "secondary-container", "tertiary", "surface-high"]),
        Kind::Mono => ACCENT_SEEDS
            .iter()
            .find(|(name, _)| *name == id)
            .map(|(_, seed)| seeded(seed, &["primary"]))
            .unwrap_or_default(),
        Kind::System => {
            let scheme = if dark { "dark" } else { "light" };
            match (system_color(scheme, "primary"), system_color(scheme, "primary-container")) {
                (Some(primary), Some(container)) => [primary, container].into_iter().filter_map(parse).collect(),
                _ => seeded(DEFAULT_SEED, &["primary", "primary-container"]),
            }
        }
        Kind::Multi | Kind::Cat => {
            let Some(doc) = palette(id) else { return Vec::new() };
            let variants = &doc["variants"];
            let variant = &variants[if dark { "dark" } else { "light" }];
            let colors = &variant["colors"];
            let roles: &[&str] = if kind == Kind::Cat {
                &["primary-container", "on-primary-container"]
            } else {
                &["primary", "heading", "surface-high"]
            };
            roles.iter().filter_map(|role| colors[*role].as_str().and_then(parse)).collect()
        }
        Kind::Custom => Vec::new(),
    }
}

fn draw_swatch(cairo: &gtk::cairo::Context, width: f64, height: f64, id: &str, kind: Kind, chosen: bool) {
    let dark = SKIN.with(|slot| slot.get().map(|skin| Skin::scheme(&skin.value.borrow()) != "light")).unwrap_or(true);
    let paint = |color: &gdk::RGBA| {
        cairo.set_source_rgba(color.red() as f64, color.green() as f64, color.blue() as f64, color.alpha() as f64);
    };
    let colors = swatch_colors(id, kind, dark);
    let (cx, cy) = (width / 2.0, height / 2.0);
    match (kind, colors.as_slice()) {
        (Kind::Custom, _) => {
            // A hue wheel.
            let radius = width.max(height);
            for step in 0..36 {
                let hue = step as f64 * 10.0;
                let [r, g, b] = hsv(hue, if dark { 0.5 } else { 0.62 }, if dark { 0.92 } else { 0.84 });
                cairo.set_source_rgb(r, g, b);
                let from = (hue - 90.0).to_radians();
                cairo.move_to(cx, cy);
                cairo.arc(cx, cy, radius, from, from + 10.5_f64.to_radians());
                cairo.close_path();
                let _ = cairo.fill();
            }
        }
        (Kind::System, [primary, container, ..]) => {
            // Split on the diagonal: the desktop's accent and its container.
            paint(container);
            let _ = cairo.paint();
            paint(primary);
            cairo.move_to(0.0, 0.0);
            cairo.line_to(width, 0.0);
            cairo.line_to(0.0, height);
            cairo.close_path();
            let _ = cairo.fill();
        }
        (Kind::Multi, [top, left, right, ..]) => {
            // Material's palette swatch: a half and two quarters.
            paint(right);
            let _ = cairo.paint();
            paint(top);
            cairo.rectangle(0.0, 0.0, width, cy);
            let _ = cairo.fill();
            paint(left);
            cairo.rectangle(0.0, cy, cx, height - cy);
            let _ = cairo.fill();
        }
        (Kind::Reze, [primary, secondary, tertiary, surface, ..]) => {
            // Four tones of one seed, in quarters.
            for (color, x, y) in [(primary, 0.0, 0.0), (tertiary, cx, 0.0), (secondary, 0.0, cy), (surface, cx, cy)] {
                paint(color);
                cairo.rectangle(x, y, cx, cy);
                let _ = cairo.fill();
            }
        }
        (Kind::Cat, [fur, face, ..]) => {
            paint(fur);
            let _ = cairo.paint();
            paint(face);
            draw_cat(cairo, cx, cy, width / 28.0, fur);
        }
        (_, [solid, ..]) => {
            paint(solid);
            let _ = cairo.paint();
        }
        _ => {}
    }
    // A hairline so pale swatches keep their edge on any card.
    cairo.set_source_rgba(0.5, 0.5, 0.5, 0.22);
    cairo.set_line_width(1.0);
    cairo.rectangle(0.5, 0.5, width - 1.0, height - 1.0);
    let _ = cairo.stroke();
    if chosen && kind != Kind::Cat {
        let surface = Skin::role("surface");
        let ink = Skin::role("text");
        paint(&surface);
        cairo.arc(cx, cy, 11.0, 0.0, std::f64::consts::TAU);
        let _ = cairo.fill();
        paint(&ink);
        cairo.set_line_width(2.4);
        cairo.set_line_cap(gtk::cairo::LineCap::Round);
        cairo.set_line_join(gtk::cairo::LineJoin::Round);
        cairo.move_to(cx - 5.0, cy + 0.2);
        cairo.line_to(cx - 1.6, cy + 3.6);
        cairo.line_to(cx + 5.2, cy - 3.6);
        let _ = cairo.stroke();
    }
}

/// A sleepy cat face, drawn on a 24-unit grid around (`cx`, `cy`).
fn draw_cat(cairo: &gtk::cairo::Context, cx: f64, cy: f64, scale: f64, fur: &gdk::RGBA) {
    let _ = cairo.save();
    cairo.translate(cx - 12.0 * scale, cy - 12.0 * scale);
    cairo.scale(scale, scale);
    // Ears and head.
    for (base, tip, inner) in [((4.4, 11.0), (5.0, 3.4), (10.4, 7.4)), ((19.6, 11.0), (19.0, 3.4), (13.6, 7.4))] {
        cairo.move_to(base.0, base.1);
        cairo.line_to(tip.0, tip.1);
        cairo.line_to(inner.0, inner.1);
        cairo.close_path();
        let _ = cairo.fill();
    }
    let _ = cairo.save();
    cairo.translate(12.0, 13.6);
    cairo.scale(8.2, 6.6);
    cairo.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
    let _ = cairo.restore();
    let _ = cairo.fill();
    // Whiskers.
    cairo.set_line_width(0.7);
    cairo.set_line_cap(gtk::cairo::LineCap::Round);
    for (from, to) in [((5.0, 15.2), (1.4, 14.4)), ((5.2, 16.6), (1.8, 17.6)), ((19.0, 15.2), (22.6, 14.4)), ((18.8, 16.6), (22.2, 17.6))] {
        cairo.move_to(from.0, from.1);
        cairo.line_to(to.0, to.1);
    }
    let _ = cairo.stroke();
    // Closed eyes and a nose, in the fur colour.
    cairo.set_source_rgba(fur.red() as f64, fur.green() as f64, fur.blue() as f64, 1.0);
    cairo.set_line_width(1.2);
    for x in [8.6, 15.4] {
        cairo.arc(x, 12.4, 1.7, 0.25 * std::f64::consts::PI, 0.75 * std::f64::consts::PI);
        let _ = cairo.stroke();
    }
    cairo.move_to(11.0, 15.4);
    cairo.line_to(13.0, 15.4);
    cairo.line_to(12.0, 16.6);
    cairo.close_path();
    let _ = cairo.fill();
    let _ = cairo.restore();
}

fn hsv(hue: f64, saturation: f64, value: f64) -> [f64; 3] {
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
    [r + m, g + m, b + m]
}

/// The Lazy Sunday easter egg: one short meow when the cats arrive, unless
/// the desktop turned event sounds off.
fn meow() {
    if gtk::Settings::default().is_some_and(|settings| !settings.is_gtk_enable_event_sounds()) {
        return;
    }
    let path = glib::user_cache_dir().join("super-md/meow.ogg");
    if !path.is_file() {
        let written = path
            .parent()
            .is_some_and(|parent| std::fs::create_dir_all(parent).is_ok())
            && std::fs::write(&path, include_bytes!("meow.ogg")).is_ok();
        if !written {
            return;
        }
    }
    let media = gtk::MediaFile::for_filename(&path);
    media.set_volume(0.7);
    media.play();
    MEOW.with(|slot| slot.replace(Some(media)));
}

#[cfg(test)]
mod task_box_contrast {
    use super::{Skin, ROLES};
    use serde_json::json;

    /// A role's colour under a palette and scheme, as `Skin::role` gives it.
    fn rgb(accent: &str, scheme: &str, role: &str) -> [f64; 3] {
        let value = json!({ "accent": accent, "scheme": scheme, "theme": null });
        let (dark, light) = ROLES.iter().find(|entry| entry.1 == role).map_or(("#808080", "#808080"), |entry| (entry.2, entry.3));
        let color = Skin::color(Skin::variant(&value, scheme), scheme, Skin::accent(&value), role, dark, light);
        let rgba = gtk::gdk::RGBA::parse(color.as_ref()).unwrap();
        [f64::from(rgba.red()), f64::from(rgba.green()), f64::from(rgba.blue())]
    }

    #[test]
    fn an_unchecked_box_and_a_check_mark_stand_out_on_every_palette() {
        let mut weak = Vec::new();
        for accent in ["red", "blue", "green", "violet", "rose", "amber", "blueprint", "lagoon", "fuchsia", "marigold", "lazy-sunday"] {
            for scheme in ["light", "dark", "black"] {
                let page = rgb(accent, scheme, "surface");
                let outline = crate::task_box::contrast(rgb(accent, scheme, "muted"), page);
                let check = crate::task_box::contrast(rgb(accent, scheme, "on-primary"), rgb(accent, scheme, "primary"));
                if outline < 3.0 || check < 3.0 {
                    weak.push(format!("{accent}/{scheme}: outline {outline:.2}, check {check:.2}"));
                }
            }
        }
        assert!(weak.is_empty(), "{weak:#?}");
    }
}
