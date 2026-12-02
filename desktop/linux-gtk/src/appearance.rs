use gtk::{gdk, gio, glib, prelude::*};
use serde_json::{json, Value};
use std::{
    cell::{OnceCell, RefCell},
    fmt::Write,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

thread_local! {
    static SKIN: OnceCell<Rc<Skin>> = const { OnceCell::new() };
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
            let color = Self::color(Self::variant(value, scheme), scheme, role, dark, light);
            let mut rgba = gdk::RGBA::parse(color).unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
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
                "primary",
                "#f2c492",
                "#79522d",
            );
            (scheme == "light", gdk::RGBA::parse(accent).unwrap())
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
            let scheme = Self::scheme(&value);
            let variant = Self::variant(&value, scheme);
            let color = |role: &str, fallback| {
                variant["colors"][role]
                    .as_str()
                    .and_then(parse_rgb)
                    .unwrap_or(fallback)
            };
            let dark = scheme != "light";
            Look {
                mode: MediaMode::read(
                    value[if vector { "diagrams" } else { "images" }]
                        .as_str()
                        .unwrap_or("auto"),
                ),
                dark,
                vector,
                paper: color("surface", if dark { [23, 18, 14] } else { [253, 247, 238] }),
                ink: color("text", if dark { [244, 232, 219] } else { [35, 27, 20] }),
            }
        })
    }

    /// Study fullscreen switches to the fullscreen theme, when one is set.
    pub(super) fn set_fullscreen(on: bool) {
        if FULLSCREEN.with(|cell| cell.replace(on)) == on {
            return;
        }
        if let Some(skin) = SKIN.with(|slot| slot.get().cloned()) {
            let differs = skin.value.borrow()["fullscreen"].as_str().is_some_and(|name| {
                Some(name) != skin.value.borrow()["scheme"].as_str()
            });
            if differs {
                skin.apply();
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

    fn scheme(value: &Value) -> &str {
        let fullscreen = FULLSCREEN.with(|cell| cell.get())
            .then(|| value["fullscreen"].as_str())
            .flatten()
            .filter(|name| SCHEMES.contains(name));
        fullscreen
            .or_else(|| value["scheme"].as_str())
            .filter(|name| SCHEMES.contains(name))
            .unwrap_or("dark")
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
        role: &str,
        dark: &'a str,
        light: &'a str,
    ) -> &'a str {
        if scheme == "black" {
            if let Some(color) = black_role(role) {
                return color;
            }
        }
        variant["colors"][role]
            .as_str()
            .filter(|ink| is_hex(ink))
            .or_else(|| system_color(scheme, role))
            .unwrap_or(if scheme == "light" { light } else { dark })
    }

    fn apply(&self) {
        let value = self.value.borrow();
        let scheme = Self::scheme(&value);
        let theme = &value["theme"];
        let variant = Self::variant(&value, scheme);
        let mut css = String::from(include_str!("style.css"));
        for &(token, role, dark, light) in ROLES {
            let color = Self::color(variant, scheme, role, dark, light);
            if matches!(token, "smd_background" | "smd_surface" | "smd_surface_high" | "smd_accent" | "smd_primary_container") {
                // A hair under opaque: GTK 4 then reports no opaque region to
                // the compositor, so Hyprland blurs the wallpaper behind the
                // window (as it does for the Qt build) instead of skipping it.
                writeln!(css, "@define-color {token} alpha({color}, 0.985);").unwrap();
            } else {
                writeln!(css, "@define-color {token} {color};").unwrap();
            }
        }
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
    }

    fn update(&self, key: &str, next: Value, notify: &dyn Fn(&str)) {
        self.value.borrow_mut()[key] = next;
        self.apply();
        if let Some(fonts) = crate::fonts::ReadingFont::get() {
            fonts.appearance_changed();
        }
        if let Err(error) = self.persist() {
            notify(&format!("Could not save appearance. {error}"));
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
        section.append(&crate::settings::heading("Appearance"));
        section.append(&crate::settings::note(
            "Fullscreen can have a different theme. Pure black suits OLED screens. Imported Super MD themes provide their own light and dark colours.",
        ));
        let theme_card = crate::settings::card();
        for (key, title) in [("scheme", "Workspace theme"), ("fullscreen", "Fullscreen theme")] {
            let theme_row = gtk::Box::new(gtk::Orientation::Vertical, 10);
            theme_row.add_css_class("appearance-row");
            theme_row.append(&gtk::Label::builder().label(title).xalign(0.0).build());
            let modes = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            modes.add_css_class("mode-switcher");
            modes.add_css_class("settings-modes");
            modes.set_homogeneous(true);
            let current = {
                let value = skin.value.borrow();
                value[key]
                    .as_str()
                    .filter(|name| SCHEMES.contains(name))
                    .or_else(|| value["scheme"].as_str())
                    .unwrap_or("dark")
                    .to_owned()
            };
            let mut group: Option<gtk::ToggleButton> = None;
            for (mode, label) in [("dark", "Dark"), ("light", "Light"), ("black", "Pure black")] {
                let button = gtk::ToggleButton::with_label(label);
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
        section.append(&theme_card);
        section.append(&crate::settings::heading("Custom theme"));
        let custom = crate::settings::card();
        let presets: Vec<Value> = PRESETS
            .iter()
            .filter_map(|input| serde_json::from_str(input).ok())
            .collect();
        let mut names = vec!["Built-in appearance"];
        names.extend(presets.iter().filter_map(|theme| theme["name"].as_str()));
        let picker = crate::choice::ChoiceField::from_strings(&names);
        let current = gtk::Label::builder().xalign(0.0).wrap(true).build();
        current.set_text(
            skin.value.borrow()["theme"]["name"]
                .as_str()
                .unwrap_or("Built-in appearance"),
        );
        if let Some(index) = names
            .iter()
            .position(|name| *name == current.text().as_str())
        {
            picker.set_selected(index as u32);
        }
        row(&custom, "Theme preset", picker.widget());
        let reference = skin.clone();
        let display = current.downgrade();
        let report = notify.clone();
        picker.connect_selected_notify(move |picker| {
            let next = presets
                .get(picker.selected().wrapping_sub(1) as usize)
                .cloned()
                .unwrap_or_default();
            if let Some(label) = display.upgrade() {
                label.set_text(next["name"].as_str().unwrap_or("Built-in appearance"));
            }
            reference.update("theme", next, report.as_ref());
        });
        let file = gtk::Button::with_label("Import theme…");
        file.add_css_class("pill");
        file.set_halign(gtk::Align::Start);
        row(&custom, "Active theme", &current);
        section.append(&custom);
        section.append(&file);
        section.append(&crate::settings::heading("Images & diagrams"));
        section.append(&crate::settings::note(
            "Auto adapts neutral ink and paper, preserving readable colours. Theme monochrome recolours the whole image. Separation keeps original colours and adds a readable backing. Original files and PDF exports are unchanged.",
        ));
        let media = crate::settings::card();
        section.append(&media);
        for (key, label) in [
            ("images", "Image appearance"),
            ("diagrams", "Diagram appearance"),
        ] {
            let choices = crate::assets::MediaMode::CHOICES;
            let field = crate::choice::ChoiceField::from_strings(&choices.map(|(title, _)| title));
            let state = skin.value.borrow()[key]
                .as_str()
                .unwrap_or("auto")
                .to_owned();
            field.set_selected(choices.iter().position(|(_, id)| state == *id).unwrap_or(2) as u32);
            row(&media, label, field.widget());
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
        let title = current.downgrade();
        file.connect_clicked(move |_| {
            let Some(parent) = parent.as_ref().and_then(glib::WeakRef::upgrade) else {
                return;
            };
            let dialog = gtk::FileDialog::builder()
                .title("Import Super MD theme")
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
            notify("The native theme validator is unavailable.");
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
            notify("Choose a theme JSON file under 2 MB.");
            return;
        };
        let Ok(worker) = gio::Subprocess::newv(
            &[engine.as_os_str(), std::ffi::OsStr::new("validate-theme")],
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_PIPE
                | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            notify("Could not start the native theme validator.");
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
                        label.set_text(theme["name"].as_str().unwrap_or("Imported theme"));
                    }
                    skin.update("theme", theme, notify.as_ref());
                    return;
                }
                if let Some(error) = response["error"].as_str() {
                    notify(error);
                    return;
                }
            }
            notify("Could not validate the theme.");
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

fn parse_rgb(color: &str) -> Option<[u8; 3]> {
    if !is_hex(color) {
        return None;
    }
    Some([
        u8::from_str_radix(&color[1..3], 16).ok()?,
        u8::from_str_radix(&color[3..5], 16).ok()?,
        u8::from_str_radix(&color[5..7], 16).ok()?,
    ])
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
