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
const ACCENTS: [(&str, &str); 6] = [
    ("system", n_("System accent")),
    ("blue", n_("Blue")),
    ("violet", n_("Violet")),
    ("rose", n_("Rose")),
    ("amber", n_("Amber")),
    ("custom", n_("Custom")),
];

/// Qt's fixed theme colours (`ui/theme.py` ACCENTS through Material
/// TonalSpot), generated once with the Qt code: (accent-scheme, role, colour).
const ACCENT_ROLES: &[(&str, &str, &str)] = &[
    ("blue-dark", "surface", "#111318"),
    ("blue-dark", "surface-low", "#191c20"),
    ("blue-dark", "surface-high", "#282a2f"),
    ("blue-dark", "primary", "#a8c8ff"),
    ("blue-dark", "on-primary", "#05305f"),
    ("blue-dark", "primary-container", "#254777"),
    ("blue-dark", "on-primary-container", "#d5e3ff"),
    ("blue-dark", "text", "#e1e2e9"),
    ("blue-dark", "muted", "#c4c6cf"),
    ("blue-dark", "outline", "#43474e"),
    ("blue-light", "surface", "#d4e0fb"),
    ("blue-light", "surface-low", "#d1ddf6"),
    ("blue-light", "surface-high", "#c1cfe9"),
    ("blue-light", "primary", "#3f5f90"),
    ("blue-light", "on-primary", "#ffffff"),
    ("blue-light", "primary-container", "#d5e3ff"),
    ("blue-light", "on-primary-container", "#254777"),
    ("blue-light", "text", "#282c32"),
    ("blue-light", "muted", "#43474e"),
    ("blue-light", "outline", "#9fa1a9"),
    ("green-dark", "surface", "#0f1512"),
    ("green-dark", "surface-low", "#171d1a"),
    ("green-dark", "surface-high", "#252b28"),
    ("green-dark", "primary", "#8ad6b7"),
    ("green-dark", "on-primary", "#003828"),
    ("green-dark", "primary-container", "#00513c"),
    ("green-dark", "on-primary-container", "#a6f2d2"),
    ("green-dark", "text", "#dee4df"),
    ("green-dark", "muted", "#bfc9c2"),
    ("green-dark", "outline", "#404944"),
    ("green-light", "surface", "#a9eed1"),
    ("green-light", "surface-low", "#ade9d0"),
    ("green-light", "surface-high", "#a0dbc2"),
    ("green-light", "primary", "#1a6b52"),
    ("green-light", "on-primary", "#ffffff"),
    ("green-light", "primary-container", "#a6f2d2"),
    ("green-light", "on-primary-container", "#00513c"),
    ("green-light", "text", "#232e29"),
    ("green-light", "muted", "#404944"),
    ("green-light", "outline", "#9aa49d"),
    ("violet-dark", "surface", "#151218"),
    ("violet-dark", "surface-low", "#1d1b20"),
    ("violet-dark", "surface-high", "#2c292f"),
    ("violet-dark", "primary", "#d4bbfc"),
    ("violet-dark", "on-primary", "#39255c"),
    ("violet-dark", "primary-container", "#503c74"),
    ("violet-dark", "on-primary-container", "#ebdcff"),
    ("violet-dark", "text", "#e7e0e8"),
    ("violet-dark", "muted", "#cbc4cf"),
    ("violet-dark", "outline", "#49454e"),
    ("violet-light", "surface", "#e8dafb"),
    ("violet-light", "surface-low", "#e5d7f6"),
    ("violet-light", "surface-high", "#d7c9e9"),
    ("violet-light", "primary", "#69548d"),
    ("violet-light", "on-primary", "#ffffff"),
    ("violet-light", "primary-container", "#ebdcff"),
    ("violet-light", "on-primary-container", "#503c74"),
    ("violet-light", "text", "#2d2a32"),
    ("violet-light", "muted", "#49454e"),
    ("violet-light", "outline", "#a59fa9"),
    ("rose-dark", "surface", "#191113"),
    ("rose-dark", "surface-low", "#22191c"),
    ("rose-dark", "surface-high", "#31282a"),
    ("rose-dark", "primary", "#ffb0c9"),
    ("rose-dark", "on-primary", "#541d33"),
    ("rose-dark", "primary-container", "#6f3349"),
    ("rose-dark", "on-primary-container", "#ffd9e2"),
    ("rose-dark", "text", "#efdfe1"),
    ("rose-dark", "muted", "#d5c2c6"),
    ("rose-dark", "outline", "#514347"),
    ("rose-light", "surface", "#fbd7df"),
    ("rose-light", "surface-low", "#f7d5dd"),
    ("rose-light", "surface-high", "#eac5cf"),
    ("rose-light", "primary", "#8b4a61"),
    ("rose-light", "on-primary", "#ffffff"),
    ("rose-light", "primary-container", "#ffd9e2"),
    ("rose-light", "on-primary-container", "#6f3349"),
    ("rose-light", "text", "#33282c"),
    ("rose-light", "muted", "#514347"),
    ("rose-light", "outline", "#ae9da1"),
    ("amber-dark", "surface", "#18120b"),
    ("amber-dark", "surface-low", "#211b13"),
    ("amber-dark", "surface-high", "#302921"),
    ("amber-dark", "primary", "#f6bc6f"),
    ("amber-dark", "on-primary", "#462b00"),
    ("amber-dark", "primary-container", "#643f00"),
    ("amber-dark", "on-primary-container", "#ffddb5"),
    ("amber-dark", "text", "#ede0d4"),
    ("amber-dark", "muted", "#d3c4b4"),
    ("amber-dark", "outline", "#4f4539"),
    ("amber-light", "surface", "#fbdbb5"),
    ("amber-light", "surface-low", "#f6d8b5"),
    ("amber-light", "surface-high", "#e7caa4"),
    ("amber-light", "primary", "#815611"),
    ("amber-light", "on-primary", "#ffffff"),
    ("amber-light", "primary-container", "#ffddb5"),
    ("amber-light", "on-primary-container", "#643f00"),
    ("amber-light", "text", "#322a20"),
    ("amber-light", "muted", "#4f4539"),
    ("amber-light", "outline", "#ac9f90"),
];

macro_rules! presets {
    ($($name:literal),+) => { &[$(include_str!(concat!("../../../public/themes/", $name, ".supermd-theme.json"))),+] };
}
const PRESETS: &[&str] = presets![
    "apricot-glow",
    "avengers-assembly",
    "avengers-ink",
    "blueprint",
    "catnap-paws",
    "copper-grid",
    "doctor-doom",
    "gotham-midnight",
    "ink-dots",
    "iron-man-reactor",
    "lazy-sunday-cats",
    "midnight-paws",
    "plum-linen",
    "rose-paper",
    "spider-city",
    "study-desk"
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
            // Qt's `fullTheme` defaults to Pure black.
            let differs = Some(skin.value.borrow()["fullscreen"].as_str().unwrap_or("black"))
                != skin.value.borrow()["scheme"].as_str();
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
        let path = glib::user_config_dir().join("super-md/native-gtk-theme.json");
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
            .then(|| value["fullscreen"].as_str().unwrap_or("black"))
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

    fn accent(value: &Value) -> &str {
        value["accent"].as_str().unwrap_or("system")
    }

    fn variant<'a>(value: &'a Value, scheme: &str) -> &'a Value {
        let available = &value["theme"]["variants"];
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
        let fixed = || {
            let key = format!("{accent}-{}", if scheme == "light" { "light" } else { "dark" });
            ACCENT_ROLES
                .iter()
                .find(|(name, known, _)| *name == key && *known == role)
                .map(|(_, _, color)| *color)
        };
        // Qt's fixed theme colour, else the desktop's.
        Cow::Borrowed(
            (accent != "system")
                .then(fixed)
                .flatten()
                .or_else(|| system_color(scheme, role))
                .unwrap_or(if scheme == "light" { light } else { dark }),
        )
    }

    fn apply(&self) {
        let value = self.value.borrow();
        let scheme = Self::scheme(&value);
        let theme = &value["theme"];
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
            if let Some(style) = artwork_style(
                theme,
                &variant["artwork"][area],
                if area == "reader" {
                    "smd_background"
                } else {
                    "smd_surface"
                },
            ) {
                writeln!(css, "{selector} {{ {style} }}").unwrap();
            }
        }
        self.provider.load_from_data(&css);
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
            ("fullscreen", n_("Fullscreen theme"), "black"),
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
        let accent = crate::choice::ChoiceField::from_strings(&ACCENTS.map(|(_, label)| tr(label)));
        accent.widget().update_property(&[gtk::accessible::Property::Description(tr("Theme color"))]);
        FADE_ROOT.with(|cell| cell.replace(Some(root.downgrade())));
        let chosen = Self::accent(&skin.value.borrow()).to_owned();
        let custom_index = ACCENTS.len() as u32 - 1;
        let seeded = crate::seed::seed_of(&chosen);
        accent.set_selected(match seeded {
            Some(_) => custom_index,
            None => ACCENTS.iter().position(|(id, _)| *id == chosen).unwrap_or(0) as u32,
        });
        accent.widget().set_sensitive(skin.value.borrow()["theme"]["variants"].is_null());
        // The custom colour picker, under the field while Custom is chosen.
        let custom_picker = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(260)
            .build();
        let build_picker = {
            let reference = skin.clone();
            let report = notify.clone();
            let field = accent.clone();
            move |seed: crate::seed::Rgb| -> gtk::Widget {
                let apply_to = reference.clone();
                let apply_report = report.clone();
                let reset_to = reference.clone();
                let reset_report = report.clone();
                let reset_field = field.clone();
                crate::seed_picker::picker(
                    seed,
                    Rc::new(move |rgb| apply_to.update("accent", json!(crate::seed::hex(rgb)), apply_report.as_ref())),
                    Rc::new(move || {
                        reset_to.update("accent", json!("system"), reset_report.as_ref());
                        reset_field.set_selected(0);
                    }),
                )
                .upcast()
            }
        };
        let build_picker = Rc::new(build_picker);
        if let Some(seed) = seeded {
            custom_picker.set_child(Some(&build_picker(seed)));
            custom_picker.set_reveal_child(true);
        }
        let reference = skin.clone();
        let report = notify.clone();
        let reveal = custom_picker.downgrade();
        let rebuild = build_picker.clone();
        accent.connect_selected_notify(move |field| {
            let Some((id, _)) = ACCENTS.get(field.selected() as usize) else { return };
            let current = Self::accent(&reference.value.borrow()).to_owned();
            let next = if *id == "custom" {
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
            if next != current {
                reference.update("accent", json!(next), report.as_ref());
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
        accent_row.append(accent.widget());
        accent_row.append(&custom_picker);
        accent_row.append(&crate::settings::note(tr(
            "System uses your desktop accent when available; otherwise app blue. Choose a color independently of light or dark mode.",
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
        let picker_field = accent.clone();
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
            picker_field.widget().set_sensitive(next["variants"].is_null());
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
                let path = glib::user_cache_dir().join("super-md/Theme authoring guide.md");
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
                .title(tr("Import Super MD theme"))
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

fn artwork_style(theme: &Value, art: &Value, surface: &str) -> Option<String> {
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
    let directory = glib::user_cache_dir().join("super-md/native-gtk-artwork");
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
    Some(format!("background-image: linear-gradient(alpha(@{surface}, {alpha}), alpha(@{surface}, {alpha})), url(\"{uri}\"); background-position: center, {position}; background-size: cover, {sizing}; background-repeat: no-repeat;"))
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
