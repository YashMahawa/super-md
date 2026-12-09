//! The Settings page, laid out like the Qt `SettingsPage.qml`: a full-window
//! page with a large title, section chips and a scrolling column. Settings
//! are grouped on tonal cards; only options this edition supports appear.
use gtk::{glib, prelude::*};
use crate::i18n::{n_, tr};

/// A section title (22 px, demibold), as in the Qt page.
pub(super) fn heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["settings-heading"])
        .build()
}

/// Muted explanatory text under a heading or setting.
pub(super) fn note(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .max_width_chars(72)
        .css_classes(["settings-note"])
        .build()
}

/// A tonal card that groups related rows.
pub(super) fn card() -> gtk::Box {
    // M3 Expressive grouped list: each row is its own tile, 2 px apart,
    // with large outer corners on the group and small inner ones.
    let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
    card.add_css_class("settings-card");
    card
}

/// A text button with a leading glyph, like Qt's `ActionButton` with
/// `glyph` set (40 px high, 14 px label).
pub(super) fn glyph_button(icon: &str, label: &str) -> gtk::Button {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    content.append(&gtk::Image::from_icon_name(icon));
    content.append(&gtk::Label::builder().label(label).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
    let button = gtk::Button::builder().child(&content).halign(gtk::Align::Start).build();
    button.add_css_class("settings-text-button");
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

/// A switch with a title and optional description; the whole row toggles.
pub(super) fn switch_row(
    title: &str,
    description: Option<&str>,
    active: bool,
    changed: impl Fn(bool) + 'static,
) -> gtk::Box {
    // M3 list item: text leads, the switch trails (Qt puts it first).
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("appearance-row");
    row.add_css_class("switch-row");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).build());
    if let Some(description) = description {
        text.append(&note(description));
    }
    let switch = gtk::Switch::builder()
        .active(active)
        .valign(gtk::Align::Center)
        .build();
    switch.update_property(&[gtk::accessible::Property::Label(title)]);
    switch.connect_active_notify(move |switch| changed(switch.is_active()));
    let click = gtk::GestureClick::new();
    let target = switch.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let Some(switch) = target.upgrade() else { return };
        let Some(row) = gesture.widget() else { return };
        // Clicks on the switch itself are handled by the switch.
        if let Some(bounds) = switch.compute_bounds(&row) {
            if bounds.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)) {
                return;
            }
        }
        switch.set_active(!switch.is_active());
    });
    row.add_controller(click);
    row.append(&text);
    row.append(&switch);
    row
}

fn about() -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
    section.append(&heading(tr("About")));
    let info = card();
    let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.add_css_class("appearance-row");
    row.append(
        &gtk::Label::builder()
            .label(trf!("Reze {version} (native GTK)", version = env!("CARGO_PKG_VERSION")))
            .xalign(0.0)
            .css_classes(["settings-strong"])
            .build(),
    );
    row.append(&note("© Yash Mahawar · MIT License"));
    row.append(&note(tr(
        "Rendered natively with GTK 4 and the Reze Typst engine: no web view. Preferences are kept in ~/.config/reze.",
    )));
    info.append(&row);
    section.append(&info);
    section
}

thread_local! {
    static NEXT_PAGE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Open Settings at `page` from anywhere in a note window.
pub(super) fn open_at(widget: &impl IsA<gtk::Widget>, page: &'static str) {
    NEXT_PAGE.with(|next| next.set(Some(page)));
    if widget.activate_action("note.settings", None).is_err() {
        NEXT_PAGE.with(|next| next.set(None));
    }
}

/// The page `open_at` asked for, once.
pub(super) fn take_next_page() -> Option<&'static str> {
    NEXT_PAGE.with(|next| next.take())
}

/// Present Settings over `root`. `sections` are (key, chip label, page).
pub(super) fn present(
    root: &gtk::Overlay,
    sections: Vec<(&'static str, &'static str, gtk::Widget)>,
    initial: &str,
    after_close: impl FnOnce() + 'static,
) {
    let app = root
        .root()
        .and_downcast::<gtk::Window>()
        .and_then(|window| window.application());
    // M3 Expressive navigation rail (as large-screen Android settings): the
    // sections on the left as icon pills, the chosen one scrolls on the right.
    let page = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    page.add_css_class("settings-page");
    let rail = gtk::Box::new(gtk::Orientation::Vertical, 4);
    rail.add_css_class("settings-rail");
    rail.append(&gtk::Label::builder().label(tr("Settings")).xalign(0.0).css_classes(["settings-title"]).build());
    let stack = gtk::Stack::builder()
        .vhomogeneous(false)
        .hhomogeneous(true)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(160)
        .build();
    let mut all = sections;
    all.push(("shortcuts", n_("Keyboard shortcuts"), crate::shortcuts::page(app).upcast()));
    all.push(("about", n_("About"), about().upcast()));
    let mut group: Option<gtk::ToggleButton> = None;
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .css_classes(["settings-scroll"])
        .build();
    for (key, label, widget) in all {
        stack.add_named(&widget, Some(key));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        content.append(&gtk::Image::from_icon_name(section_icon(key)));
        let label = tr(label);
        content.append(&gtk::Label::builder().label(label).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let item = gtk::ToggleButton::builder().child(&content).tooltip_text(label).build();
        item.add_css_class("settings-nav");
        crate::glass::install(&item);
        item.update_property(&[gtk::accessible::Property::Label(label)]);
        item.set_group(group.as_ref());
        group.get_or_insert_with(|| item.clone());
        item.set_active(key == initial);
        let pages = stack.clone();
        let scroller = scroll.downgrade();
        item.connect_toggled(move |item| {
            if item.is_active() {
                pages.set_visible_child_name(key);
                if let Some(scroll) = scroller.upgrade() {
                    scroll.vadjustment().set_value(0.0);
                }
            }
        });
        rail.append(&item);
    }
    stack.set_visible_child_name(initial);
    // The close button has its own bar above the scrolled column, so the
    // scrollbar (and the content) never run under or beside it.
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_hexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.add_css_class("settings-column");
    column.append(&stack);
    scroll.set_child(Some(&column));
    let close_button = crate::chrome::action_button("smd-close-symbolic", tr("Close settings"));
    close_button.add_css_class("icon-button");
    close_button.add_css_class("settings-close");
    close_button.set_halign(gtk::Align::End);
    close_button.set_valign(gtk::Align::Start);
    let bar = gtk::Box::builder().css_classes(["settings-close-bar"]).halign(gtk::Align::Fill).build();
    close_button.set_hexpand(true);
    bar.append(&close_button);
    body.append(&bar);
    body.append(&scroll);
    page.append(&rail);
    page.append(&body);
    let close = crate::chrome::dialog(root, tr("Settings"), &page, crate::chrome::DialogSize::Sheet(1040, 720), after_close);
    close_button.connect_clicked(move |_| close());
    glib::idle_add_local_once(move || {
        close_button.grab_focus();
    });
}

fn section_icon(key: &str) -> &'static str {
    match key {
        "appearance" => "smd-palette-symbolic",
        "reading" => "smd-book-symbolic",
        "writing" => "smd-edit-note-symbolic",
        "python" => "smd-code-symbolic",
        "updates" => "smd-download-symbolic",
        "storage" => "smd-drive-symbolic",
        "agents" => "smd-robot-symbolic",
        "language" => "smd-translate-symbolic",
        "accessibility" => "smd-accessibility-symbolic",
        "shortcuts" => "smd-keyboard-symbolic",
        _ => "smd-info-symbolic",
    }
}

/// Sections a caller adds wrap their rows in this column layout.
/// Closes the settings sheet holding `widget`, e.g. after it opened a note
/// that would otherwise appear behind the sheet.
pub(super) fn close_from(widget: &impl IsA<gtk::Widget>) {
    let mut node = widget.as_ref().parent();
    while let Some(current) = node {
        let mut child = current.first_child();
        while let Some(sibling) = child {
            child = sibling.next_sibling();
            // The close button sits in its bar above the scrolled column.
            let candidate = if sibling.has_css_class("settings-close-bar") { sibling.first_child().unwrap_or(sibling) } else { sibling };
            if candidate.has_css_class("settings-close") {
                if let Ok(button) = candidate.downcast::<gtk::Button>() {
                    button.emit_clicked();
                }
                return;
            }
        }
        node = current.parent();
    }
}

pub(super) fn section() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, 12)
}

/// Settings › Language: the interface language and spell-check dictionaries.
pub(super) fn language_page() -> gtk::Widget {
    let section = section();
    section.append(&heading(tr("Language")));
    let languages = card();
    let row = gtk::Box::new(gtk::Orientation::Vertical, 10);
    row.add_css_class("appearance-row");
    row.append(&gtk::Label::builder().label(tr("Interface language")).xalign(0.0).build());
    let system = crate::i18n::resolve("system");
    let mut names = vec![trf!("System ({language})", language = system.native)];
    names.extend(crate::i18n::LANGUAGES.iter().map(|language| language.native.to_owned()));
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let field = crate::choice::ChoiceField::from_strings(&names);
    field.widget().update_property(&[gtk::accessible::Property::Description(tr("Interface language"))]);
    let saved = crate::i18n::saved_choice();
    let index = crate::i18n::LANGUAGES.iter().position(|language| language.code == saved).map_or(0, |index| index + 1);
    field.set_selected(index as u32);
    row.append(field.widget());
    let restart = note(tr("Restart Reze to apply."));
    restart.add_css_class("settings-strong");
    restart.set_visible(crate::i18n::resolve(&saved).code != crate::i18n::current().code);
    row.append(&restart);
    let shown = restart.downgrade();
    field.connect_selected_notify(move |field| {
        let choice = match field.selected() {
            0 => "system",
            index => crate::i18n::LANGUAGES[index as usize - 1].code,
        };
        crate::i18n::save_choice(choice);
        if let Some(label) = shown.upgrade() {
            label.set_visible(crate::i18n::resolve(choice).code != crate::i18n::current().code);
            label.announce(label.text().as_str(), gtk::AccessibleAnnouncementPriority::Medium);
        }
    });
    languages.append(&row);
    section.append(&languages);
    section.append(&note(tr(
        "Notes can be written in any language and script. Right-to-left paragraphs (Arabic, Hebrew, Urdu) align on their own.",
    )));

    section.append(&heading(tr("Spell-check dictionaries")));
    let dictionaries = card();
    let available = crate::spell::available_dictionaries();
    let chosen = crate::spell::chosen_languages();
    if available.is_empty() {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        row.add_css_class("appearance-row");
        row.append(&note(tr("No dictionaries are installed.")));
        dictionaries.append(&row);
    }
    for tag in available {
        let active = chosen.iter().any(|known| known.eq_ignore_ascii_case(&tag));
        let title = crate::spell::dictionary_name(&tag);
        let key = tag.clone();
        dictionaries.append(&switch_row(&title, Some(&tag), active, move |on| {
            let mut list = crate::spell::chosen_languages();
            list.retain(|known| !known.eq_ignore_ascii_case(&key));
            if on {
                list.push(key.clone());
            }
            crate::spell::set_chosen_languages(&list);
        }));
    }
    section.append(&dictionaries);
    section.append(&note(tr(
        "Words are checked against every chosen dictionary that covers their script. Add hunspell or aspell dictionaries for more languages. A note’s lang property (for example lang: de) overrides this choice.",
    )));
    section.upcast()
}

const TEXT_SCALES: [(f64, &str); 4] = [(1.0, n_("Default")), (1.15, n_("Large")), (1.3, n_("Larger")), (1.5, n_("Largest"))];

fn accessibility_file() -> glib::KeyFile {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file
}

/// The chosen interface text size (1.0 is the design size).
pub(super) fn interface_scale() -> f64 {
    accessibility_file()
        .double("Accessibility", "TextScale")
        .ok()
        .filter(|scale| (1.0..=1.5).contains(scale))
        .unwrap_or(1.0)
}

fn strong_focus() -> bool {
    accessibility_file().boolean("Accessibility", "StrongFocus").unwrap_or(false)
}

/// The desktop's text scaling (GNOME "Large text", `gtk-xft-dpi`).
pub(super) fn system_text_scale() -> f64 {
    gtk::Settings::default()
        .map(|settings| settings.gtk_xft_dpi())
        .filter(|dpi| *dpi > 0)
        .map_or(1.0, |dpi| (f64::from(dpi) / (96.0 * 1024.0)).clamp(0.75, 3.0))
}

/// Scale every `font-size: Npx` in the stylesheet by the interface and
/// desktop text scale, so chrome text grows with them (never below 14 px).
pub(super) fn scale_css(css: &str) -> String {
    let scale = interface_scale() * system_text_scale();
    let extra = if strong_focus() {
        // GTK marks the whole focus chain :focus-visible, so ring only the
        // focused widget itself.
        "\n.supermd-window *:focus:focus-visible, .step-cards:focus:focus-visible { outline: 3px solid @smd_accent; outline-offset: 2px; }\n\
         .supermd-window button:focus:focus-visible, .supermd-window entry:focus-within { outline: 3px solid @smd_accent; outline-offset: 1px; }\n"
    } else {
        ""
    };
    if (scale - 1.0).abs() < 0.01 {
        return format!("{css}{extra}");
    }
    static SIZE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let size = SIZE.get_or_init(|| regex::Regex::new(r"font-size:\s*([0-9.]+)px").unwrap());
    let scaled = size.replace_all(css, |found: &regex::Captures| {
        let px: f64 = found[1].parse().unwrap_or(15.0);
        format!("font-size: {:.1}px", (px * scale).max(14.0))
    });
    format!("{scaled}{extra}")
}

/// Re-apply interface text size and focus styling (also when the desktop's
/// text scaling changes).
pub(super) fn apply_accessibility() {
    thread_local! {
        static WATCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !WATCHING.with(|watching| watching.replace(true)) {
        if let Some(settings) = gtk::Settings::default() {
            settings.connect_gtk_xft_dpi_notify(|_| apply_accessibility());
        }
    }
    crate::appearance::refresh();
    if let Some(font) = crate::fonts::ReadingFont::get() {
        font.appearance_changed();
    }
}

/// Settings › Accessibility.
pub(super) fn accessibility_page(notify: std::rc::Rc<dyn Fn(&str)>) -> gtk::Widget {
    let section = section();
    section.append(&heading(tr("Accessibility")));
    let options = card();
    let row = gtk::Box::new(gtk::Orientation::Vertical, 10);
    row.add_css_class("appearance-row");
    row.append(&gtk::Label::builder().label(tr("Interface text size")).xalign(0.0).build());
    let sizes = gtk::Box::builder().spacing(2).homogeneous(true).accessible_role(gtk::AccessibleRole::Group).build();
    sizes.add_css_class("mode-switcher");
    sizes.add_css_class("settings-modes");
    sizes.update_property(&[gtk::accessible::Property::Label(tr("Interface text size"))]);
    let current = interface_scale();
    let mut group: Option<gtk::ToggleButton> = None;
    for (scale, label) in TEXT_SCALES {
        let button = gtk::ToggleButton::with_label(tr(label));
        button.set_group(group.as_ref());
        group.get_or_insert_with(|| button.clone());
        button.set_active((scale - current).abs() < 0.01);
        button.connect_toggled(move |button| {
            if button.is_active() {
                crate::fonts::update_settings(|file| file.set_double("Accessibility", "TextScale", scale));
                apply_accessibility();
            }
        });
        sizes.append(&button);
    }
    row.append(&sizes);
    row.append(&note(tr(
        "Menus, buttons and settings grow with this and with your desktop’s text scaling. Note text follows Reading › Text size.",
    )));
    options.append(&row);
    options.append(&switch_row(
        tr("Strong focus rings"),
        Some(tr("A thicker, fully opaque outline around whatever the keyboard focus is on.")),
        strong_focus(),
        |on| {
            crate::fonts::update_settings(|file| file.set_boolean("Accessibility", "StrongFocus", on));
            apply_accessibility();
        },
    ));
    let reduce = switch_row(
        tr("Reduce motion"),
        Some(tr("Turns off springs, slides and fades. Also follows your desktop’s animation setting.")),
        !crate::appearance::motion(),
        move |on| crate::appearance::set_motion(!on, notify.as_ref()),
    );
    if let Some(switch) = reduce.last_child().and_downcast::<gtk::Switch>() {
        crate::appearance::watch_motion(&switch, true);
    }
    options.append(&reduce);
    section.append(&options);
    section.append(&note(tr(
        "Every control can be reached with Tab and the arrow keys; Ctrl+, opens Settings. Screen readers announce buttons, switches and messages.",
    )));
    section.upcast()
}
