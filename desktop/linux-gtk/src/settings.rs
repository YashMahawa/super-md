//! The Settings page, laid out like the Qt `SettingsPage.qml`: a full-window
//! page with a large title, section chips and a scrolling column. Settings
//! are grouped on tonal cards; only options this edition supports appear.
use gtk::{glib, prelude::*};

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
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("settings-card");
    card
}

/// A switch with a title and optional description; the whole row toggles.
pub(super) fn switch_row(
    title: &str,
    description: Option<&str>,
    active: bool,
    changed: impl Fn(bool) + 'static,
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.add_css_class("appearance-row");
    row.add_css_class("switch-row");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).build());
    if let Some(description) = description {
        text.append(&note(description));
    }
    row.append(&text);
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
    row.append(&switch);
    row
}

fn humanize(action: &str) -> String {
    let name = action.split_once('.').map_or(action, |(_, name)| name);
    let named = match name {
        "search-workspace" => "Quick switcher",
        "reopen-tab" => "Reopen closed tab",
        "save-as" => "Save as",
        "latex-repair" => "Review LaTeX repairs",
        "insert-media" => "Insert image or link",
        "zoom-in" => "Zoom in",
        "zoom-out" => "Zoom out",
        "zoom-reset" => "Reset zoom",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_owned();
    }
    let mut words = name.replace('-', " ");
    if let Some(first) = words.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    words
}

fn keycap(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes(["keycap"])
        .build()
}

fn shortcuts(app: Option<gtk::Application>) -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
    section.append(&heading("Keyboard shortcuts"));
    section.append(&note("Shortcuts active in every Super MD window."));
    let list = card();
    let mut entries: Vec<(String, Vec<String>)> = app
        .map(|app| {
            app.list_action_descriptions()
                .iter()
                .filter_map(|action| {
                    let labels: Vec<String> = app
                        .accels_for_action(action)
                        .iter()
                        .filter_map(|accel| gtk::accelerator_parse(accel))
                        .map(|(key, mods)| gtk::accelerator_get_label(key, mods).to_string())
                        .collect();
                    (!labels.is_empty()).then(|| (humanize(action), labels))
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    entries.dedup();
    for (label, accels) in entries {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("appearance-row");
        row.append(&gtk::Label::builder().label(&label).xalign(0.0).hexpand(true).build());
        let keys = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for accel in accels.iter().take(2) {
            keys.append(&keycap(accel));
        }
        row.append(&keys);
        list.append(&row);
    }
    section.append(&list);
    section
}

fn about() -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
    section.append(&heading("About"));
    let info = card();
    let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.add_css_class("appearance-row");
    row.append(
        &gtk::Label::builder()
            .label(format!("Super MD {} (native GTK)", env!("CARGO_PKG_VERSION")))
            .xalign(0.0)
            .css_classes(["settings-strong"])
            .build(),
    );
    row.append(&note("© Yash Mahawar · MIT License"));
    row.append(&note(
        "Rendered natively with GTK 4 and the Super MD Typst engine: no web view. Preferences are kept in ~/.config/super-md.",
    ));
    info.append(&row);
    section.append(&info);
    section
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
    let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
    page.add_css_class("settings-page");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.append(
        &gtk::Label::builder()
            .label("Settings")
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["settings-title"])
            .build(),
    );
    let close_button = crate::chrome::action_button("smd-close-symbolic", "Close settings");
    close_button.add_css_class("icon-button");
    header.append(&close_button);
    page.append(&header);
    let chips = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(12)
        .column_spacing(4)
        .row_spacing(4)
        .halign(gtk::Align::Start)
        .css_classes(["settings-chips"])
        .build();
    let stack = gtk::Stack::builder()
        .vhomogeneous(false)
        .hhomogeneous(true)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(160)
        .build();
    let mut all = sections;
    all.push(("shortcuts", "Keyboard shortcuts", shortcuts(app).upcast()));
    all.push(("about", "About", about().upcast()));
    let mut group: Option<gtk::ToggleButton> = None;
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    for (key, label, widget) in all {
        stack.add_named(&widget, Some(key));
        let chip = gtk::ToggleButton::with_label(label);
        chip.add_css_class("settings-chip");
        chip.set_group(group.as_ref());
        group.get_or_insert_with(|| chip.clone());
        chip.set_active(key == initial);
        let pages = stack.clone();
        let scroller = scroll.downgrade();
        chip.connect_toggled(move |chip| {
            if chip.is_active() {
                pages.set_visible_child_name(key);
                if let Some(scroll) = scroller.upgrade() {
                    scroll.vadjustment().set_value(0.0);
                }
            }
        });
        let holder = gtk::FlowBoxChild::new();
        holder.set_focusable(false);
        holder.set_halign(gtk::Align::Start);
        holder.set_child(Some(&chip));
        chips.insert(&holder, -1);
    }
    stack.set_visible_child_name(initial);
    page.append(&chips);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.add_css_class("settings-column");
    column.append(&stack);
    scroll.set_child(Some(&column));
    page.append(&scroll);
    let close = crate::chrome::dialog(root, "Settings", &page, crate::chrome::DialogSize::Sheet(840, 820), after_close);
    close_button.connect_clicked(move |_| close());
    glib::idle_add_local_once(move || {
        close_button.grab_focus();
    });
}

/// Sections a caller adds wrap their rows in this column layout.
pub(super) fn section() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, 12)
}
