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
    // M3 Expressive navigation rail (as large-screen Android settings): the
    // sections on the left as icon pills, the chosen one scrolls on the right.
    let page = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    page.add_css_class("settings-page");
    let rail = gtk::Box::new(gtk::Orientation::Vertical, 4);
    rail.add_css_class("settings-rail");
    rail.append(&gtk::Label::builder().label("Settings").xalign(0.0).css_classes(["settings-title"]).build());
    let stack = gtk::Stack::builder()
        .vhomogeneous(false)
        .hhomogeneous(true)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(160)
        .build();
    let mut all = sections;
    all.push(("shortcuts", "Keyboard shortcuts", crate::shortcuts::page(app).upcast()));
    all.push(("about", "About", about().upcast()));
    let mut group: Option<gtk::ToggleButton> = None;
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .build();
    for (key, label, widget) in all {
        stack.add_named(&widget, Some(key));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        content.append(&gtk::Image::from_icon_name(section_icon(key)));
        content.append(&gtk::Label::builder().label(label).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let item = gtk::ToggleButton::builder().child(&content).build();
        item.add_css_class("settings-nav");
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
    let body = gtk::Overlay::new();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.add_css_class("settings-column");
    column.append(&stack);
    scroll.set_child(Some(&column));
    body.set_child(Some(&scroll));
    let close_button = crate::chrome::action_button("smd-close-symbolic", "Close settings");
    close_button.add_css_class("icon-button");
    close_button.add_css_class("settings-close");
    close_button.set_halign(gtk::Align::End);
    close_button.set_valign(gtk::Align::Start);
    body.add_overlay(&close_button);
    page.append(&rail);
    page.append(&body);
    let close = crate::chrome::dialog(root, "Settings", &page, crate::chrome::DialogSize::Sheet(1040, 720), after_close);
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
        "shortcuts" => "smd-keyboard-symbolic",
        _ => "smd-info-symbolic",
    }
}

/// Sections a caller adds wrap their rows in this column layout.
pub(super) fn section() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, 12)
}
