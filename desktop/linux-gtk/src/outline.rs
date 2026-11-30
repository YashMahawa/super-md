use gtk::{pango, prelude::*};
use std::{cell::RefCell, rc::Rc};

pub(super) struct Heading {
    pub level: u8,
    pub title: String,
    pub source: usize,
    pub preview: i32,
}

struct Entry {
    source: i32,
    preview: Option<gtk::TextMark>,
}

pub(super) struct Outline {
    pub widget: gtk::ScrolledWindow,
    rows: gtk::StringList,
    entries: RefCell<Vec<Entry>>,
}

impl Outline {
    pub(super) fn new(
        editor: &gtk::TextView,
        reader: &gtk::TextView,
        editor_offset: impl Fn(i32) -> i32 + 'static,
    ) -> Rc<Self> {
        let rows = gtk::StringList::new(&[]);
        let selection = gtk::SingleSelection::new(Some(rows.clone()));
        selection.set_autoselect(false);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let label = gtk::Label::builder()
                .ellipsize(pango::EllipsizeMode::End)
                .xalign(0.0)
                .build();
            label.add_css_class("outline-entry");
            item.set_child(Some(&label));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let entry = item.item().and_downcast::<gtk::StringObject>().unwrap();
            if let Some((level, title)) = entry.string().split_once('\t') {
                let label = item.child().and_downcast::<gtk::Label>().unwrap();
                label.set_label(title);
                label.set_tooltip_text(Some(title));
                label
                    .set_margin_start(8 + 11 * level.parse::<i32>().unwrap_or(1).saturating_sub(1));
            }
        });
        let list = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .single_click_activate(true)
            .build();
        list.add_css_class("outline-list");
        let widget = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let outline = Rc::new(Self {
            widget,
            rows,
            entries: RefCell::new(Vec::new()),
        });
        let target = Rc::downgrade(&outline);
        let editor = editor.downgrade();
        let reader = reader.downgrade();
        list.connect_activate(move |_, index| {
            let (Some(outline), Some(editor), Some(reader)) =
                (target.upgrade(), editor.upgrade(), reader.upgrade())
            else {
                return;
            };
            let entries = outline.entries.borrow();
            let Some(entry) = entries.get(index as usize) else {
                return;
            };
            if reader.is_mapped() {
                if let (Some(mark), Some(reader)) = (
                    entry.preview.as_ref(),
                    reader.downcast_ref::<crate::decorations::ReaderView>(),
                ) {
                    reader.jump(&reader.buffer().iter_at_mark(mark), 0.06);
                    reader.grab_focus();
                }
            } else if editor.is_mapped() {
                let buffer = editor.buffer();
                let mut iter = buffer.iter_at_offset(editor_offset(entry.source));
                buffer.place_cursor(&iter);
                editor.scroll_to_iter(&mut iter, 0.0, true, 0.0, 0.06);
                editor.grab_focus();
            }
        });
        outline
    }

    pub(super) fn install(
        &self,
        note: &str,
        reading_buffer: Option<&gtk::TextBuffer>,
        headings: Vec<Heading>,
    ) {
        let mut previous = 0;
        let mut source = 0;
        let (labels, entries): (Vec<_>, Vec<_>) = headings
            .into_iter()
            .map(|heading| {
                source += note[previous..heading.source].chars().count() as i32;
                previous = heading.source;
                let preview = reading_buffer.map(|buffer| {
                    buffer.create_mark(None, &buffer.iter_at_offset(heading.preview), true)
                });
                (
                    format!("{}\t{}", heading.level, heading.title),
                    Entry { source, preview },
                )
            })
            .unzip();
        self.entries.replace(entries);
        self.rows.splice(
            0,
            self.rows.n_items(),
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
}
