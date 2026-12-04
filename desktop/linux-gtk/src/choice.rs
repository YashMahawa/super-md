//! Material 3 Expressive pick-lists that replace GTK's stock `DropDown` and
//! `FontDialogButton`, matching the Qt build's `ChoiceField.qml` and
//! `FontField.qml`: a tonal field with a caret, and a rounded menu surface.
use gtk::{glib, pango, prelude::*};
use crate::i18n::tr;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ROW_HEIGHT: i32 = 44;
const VISIBLE_ROWS: i32 = 7;

fn caret() -> gtk::Image {
    let icon = gtk::Image::from_icon_name("smd-caret-down-symbolic");
    icon.set_pixel_size(22);
    icon.add_css_class("choice-caret");
    icon
}

fn menu(anchor: &gtk::Button) -> gtk::Popover {
    let popover = gtk::Popover::builder()
        .has_arrow(false)
        .autohide(true)
        .position(gtk::PositionType::Bottom)
        .css_classes(["smd-menu"])
        .build();
    popover.set_parent(anchor);
    popover.set_offset(0, 6);
    let field = anchor.downgrade();
    popover.connect_show(move |_| {
        if let Some(field) = field.upgrade() {
            field.add_css_class("open");
        }
    });
    let field = anchor.downgrade();
    popover.connect_closed(move |_| {
        if let Some(field) = field.upgrade() {
            field.remove_css_class("open");
        }
    });
    popover
}

fn row(text: &str, chosen: bool, family: Option<&str>) -> gtk::Button {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    if let Some(family) = family {
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrString::new_family(family));
        label.set_attributes(Some(&attributes));
    }
    let check = gtk::Image::from_icon_name("smd-check-symbolic");
    check.set_pixel_size(20);
    check.set_opacity(if chosen { 1.0 } else { 0.0 });
    let contents = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    contents.append(&label);
    contents.append(&check);
    let button = gtk::Button::builder()
        .child(&contents)
        .css_classes(["menu-row"])
        .build();
    if chosen {
        button.add_css_class("chosen");
    }
    button.update_property(&[gtk::accessible::Property::Label(text)]);
    button
}

fn scroller(child: &gtk::Box, rows: usize) -> gtk::ScrolledWindow {
    let height = (rows.min(VISIBLE_ROWS as usize) as i32).max(1) * ROW_HEIGHT;
    gtk::ScrolledWindow::builder()
        .child(child)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(height)
        .min_content_height(height.min(ROW_HEIGHT * 3))
        .build()
}

struct Inner {
    label: gtk::Label,
    choices: Vec<String>,
    selected: Cell<u32>,
    handlers: RefCell<Vec<Rc<dyn Fn(&ChoiceField)>>>,
}

/// A single choice from a short list, like the Qt `ChoiceField`.
#[derive(Clone)]
// The button is held by the wrapper, not by `Inner`: the button's click
// handler owns `Inner`, which therefore lives exactly as long as the button.
pub(super) struct ChoiceField(Rc<Inner>, gtk::Button);

impl ChoiceField {
    pub(super) fn from_strings(choices: &[&str]) -> Self {
        let label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        // Value at the start and the caret at the end, like the Qt
        // `ChoiceField` (left padding 16, indicator in the right 44 px).
        let contents = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        contents.append(&label);
        contents.append(&caret());
        let button = gtk::Button::builder()
            .child(&contents)
            .css_classes(["choice-field"])
            .build();
        let field = Self(
            Rc::new(Inner {
                label,
                choices: choices.iter().map(|&text| text.to_owned()).collect(),
                selected: Cell::new(0),
                handlers: RefCell::new(Vec::new()),
            }),
            button,
        );
        field.refresh();
        let inner = field.0.clone();
        field.1.connect_clicked(move |button| ChoiceField(inner.clone(), button.clone()).open());
        field
    }

    pub(super) fn widget(&self) -> &gtk::Button {
        &self.1
    }

    pub(super) fn selected(&self) -> u32 {
        self.0.selected.get()
    }

    pub(super) fn set_selected(&self, index: u32) {
        let index = index.min(self.0.choices.len().saturating_sub(1) as u32);
        if self.0.selected.replace(index) != index {
            self.refresh();
            let handlers = self.0.handlers.borrow().clone();
            for handler in handlers {
                handler(self);
            }
        }
    }

    pub(super) fn connect_selected_notify(&self, handler: impl Fn(&ChoiceField) + 'static) {
        self.0.handlers.borrow_mut().push(Rc::new(handler));
    }

    fn refresh(&self) {
        let text = self.0.choices.get(self.selected() as usize).map_or("", String::as_str);
        self.0.label.set_text(text);
        // The value is the button's name; what it sets is its description.
        self.1.update_property(&[gtk::accessible::Property::Label(text)]);
        self.1.update_property(&[gtk::accessible::Property::HasPopup(true)]);
    }

    fn open(&self) {
        let popover = menu(&self.1);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let mut current = None;
        for (index, text) in self.0.choices.iter().enumerate() {
            let chosen = index as u32 == self.selected();
            let item = row(text, chosen, None);
            let field = self.clone();
            let owner = popover.downgrade();
            item.connect_clicked(move |_| {
                if let Some(popover) = owner.upgrade() {
                    popover.popdown();
                }
                field.set_selected(index as u32);
            });
            if chosen {
                current = Some(item.clone());
            }
            list.append(&item);
        }
        popover.set_child(Some(&scroller(&list, self.0.choices.len())));
        crate::glass::frost(&popover, 23.0, "surface-low");
        let width = self.1.width().clamp(180, 440);
        popover.set_size_request(width, -1);
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
        if let Some(current) = current {
            current.grab_focus();
        }
    }
}

struct FontInner {
    label: gtk::Label,
    family: RefCell<String>,
    handlers: RefCell<Vec<Rc<dyn Fn(&str)>>>,
}

/// A searchable font family picker, like the Qt `FontField`: search sits
/// inside the menu and only an explicit choice changes the value.
#[derive(Clone)]
pub(super) struct FontField(Rc<FontInner>, gtk::Button);

impl FontField {
    pub(super) fn new(family: &str) -> Self {
        let label = gtk::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        // Like every other pick-list here: the family at the start (in its
        // own face) and the caret at the end.
        label.set_hexpand(true);
        label.set_xalign(0.0);
        let contents = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        contents.append(&label);
        contents.append(&caret());
        let button = gtk::Button::builder()
            .child(&contents)
            .css_classes(["font-field", "settings-tonal"])
            .build();
        let field = Self(
            Rc::new(FontInner {
                label,
                family: RefCell::new(String::new()),
                handlers: RefCell::new(Vec::new()),
            }),
            button,
        );
        field.show(family);
        // The click handler owns the state, so it lives as long as the button.
        let inner = field.0.clone();
        field.1.connect_clicked(move |button| FontField(inner.clone(), button.clone()).open());
        field
    }

    pub(super) fn widget(&self) -> &gtk::Button {
        &self.1
    }

    pub(super) fn family(&self) -> String {
        self.0.family.borrow().clone()
    }

    /// Show `family` without notifying (for resets driven elsewhere).
    pub(super) fn show(&self, family: &str) {
        self.0.family.replace(family.to_owned());
        self.0.label.set_text(family);
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrString::new_family(family));
        self.0.label.set_attributes(Some(&attributes));
        self.1
            .update_property(&[gtk::accessible::Property::Label(&trf!("Font: {family}", family = family))]);
    }

    pub(super) fn connect_chosen(&self, handler: impl Fn(&str) + 'static) {
        self.0.handlers.borrow_mut().push(Rc::new(handler));
    }

    fn choose(&self, family: &str) {
        self.show(family);
        let handlers = self.0.handlers.borrow().clone();
        for handler in handlers {
            handler(family);
        }
    }

    fn open(&self) {
        let popover = menu(&self.1);
        let mut families: Vec<String> = self
            .1
            .pango_context()
            .list_families()
            .iter()
            .map(|family| family.name().to_string())
            .collect();
        families.sort_by_key(|name| name.to_lowercase());
        families.dedup();
        let query = gtk::Entry::builder()
            .placeholder_text(tr("Search fonts"))
            .css_classes(["menu-search"])
            .build();
        query.update_property(&[gtk::accessible::Property::Label(tr("Search fonts"))]);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let current = self.family();
        let mut rows = Vec::with_capacity(families.len());
        let mut chosen_row = None;
        for family in &families {
            let chosen = family.eq_ignore_ascii_case(&current);
            let item = row(family, chosen, Some(family));
            let field = self.clone();
            let owner = popover.downgrade();
            let name = family.clone();
            item.connect_clicked(move |_| {
                if let Some(popover) = owner.upgrade() {
                    popover.popdown();
                }
                field.choose(&name);
            });
            if chosen {
                chosen_row = Some(item.clone());
            }
            list.append(&item);
            rows.push((family.to_lowercase(), item));
        }
        let rows = Rc::new(rows);
        let filtered = rows.clone();
        query.connect_changed(move |entry| {
            let text = entry.text().to_lowercase();
            for (name, item) in filtered.iter() {
                item.set_visible(text.is_empty() || name.contains(text.as_str()));
            }
        });
        let first = rows.clone();
        query.connect_activate(move |_| {
            if let Some((_, item)) = first.iter().find(|(_, item)| item.is_visible()) {
                item.emit_clicked();
            }
        });
        let scroll = scroller(&list, VISIBLE_ROWS as usize + 1);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 8);
        layout.append(&query);
        layout.append(&scroll);
        popover.set_child(Some(&layout));
        crate::glass::frost(&popover, 23.0, "surface-low");
        popover.set_size_request(self.1.width().clamp(260, 440), -1);
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
        query.grab_focus();
        if let Some(chosen) = chosen_row {
            // Bring the current family into view once laid out.
            glib::idle_add_local_once(move || {
                if let Some(scroll) = chosen.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
                    if let Some(bounds) = chosen.compute_bounds(&scroll.child().unwrap()) {
                        scroll.vadjustment().set_value(f64::from(bounds.y()) - f64::from(ROW_HEIGHT) * 2.0);
                    }
                }
            });
        }
    }
}
