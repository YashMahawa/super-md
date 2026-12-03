use gtk::{glib, pango, prelude::*};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub(super) struct Heading {
    pub level: u8,
    pub title: String,
    pub source: usize,
    pub preview: i32,
}

struct Entry {
    id: String,
    source: i32,
    preview: Option<gtk::TextMark>,
}

pub(super) struct Outline {
    pub widget: gtk::ScrolledWindow,
    rows: gtk::StringList,
    entries: RefCell<Vec<Entry>>,
    reader: glib::WeakRef<gtk::TextView>,
    editor_offset: Rc<dyn Fn(i32) -> i32>,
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
        let editor_offset: Rc<dyn Fn(i32) -> i32> = Rc::new(editor_offset);
        let outline = Rc::new(Self {
            widget,
            rows,
            entries: RefCell::new(Vec::new()),
            reader: reader.downgrade(),
            editor_offset: editor_offset.clone(),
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
            jump(entry, &editor, &reader, &*editor_offset);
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
        let mut counts = HashMap::new();
        let (labels, entries): (Vec<_>, Vec<_>) = headings
            .into_iter()
            .map(|heading| {
                source += note[previous..heading.source].chars().count() as i32;
                previous = heading.source;
                let preview = reading_buffer.map(|buffer| {
                    buffer.create_mark(None, &buffer.iter_at_offset(heading.preview), true)
                });
                let slug = heading_slug(&heading.title);
                let prior = counts.entry(slug.clone()).or_insert(0);
                let id = if *prior == 0 {
                    slug
                } else {
                    format!("{slug}-{prior}")
                };
                *prior += 1;
                (
                    format!("{}\t{}", heading.level, heading.title),
                    Entry {
                        id,
                        source,
                        preview,
                    },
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

    /// Title of the last heading at or before `offset` in `view`'s buffer.
    pub(super) fn section_at(&self, view: &gtk::TextView, offset: i32) -> Option<String> {
        let reading = self.reader.upgrade().as_ref() == Some(view);
        let buffer = view.buffer();
        let entries = self.entries.borrow();
        let index = entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let at = if reading {
                    buffer.iter_at_mark(entry.preview.as_ref()?).offset()
                } else {
                    (self.editor_offset)(entry.source)
                };
                (at <= offset).then_some(index)
            })
            .last()?;
        let row = self.rows.string(index as u32)?;
        Some(row.split_once('\t').map_or(row.to_string(), |(_, title)| title.to_owned()))
    }

    pub(super) fn open_heading(
        &self,
        fragment: &str,
        editor: &gtk::TextView,
        reader: &gtk::TextView,
        editor_offset: impl Fn(i32) -> i32,
    ) -> bool {
        let fragment = fragment.trim();
        if fragment.is_empty() {
            return false;
        }
        let entries = self.entries.borrow();
        let slug = heading_slug(fragment);
        let entry = entries
            .iter()
            .find(|entry| entry.id == fragment)
            .or_else(|| entries.iter().find(|entry| entry.id == slug));
        if let Some(entry) = entry {
            jump(entry, editor, reader, editor_offset);
            true
        } else {
            false
        }
    }
}

fn jump(
    entry: &Entry,
    editor: &gtk::TextView,
    reader: &gtk::TextView,
    editor_offset: impl Fn(i32) -> i32,
) {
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
        let iter = buffer.iter_at_offset(editor_offset(entry.source));
        editor.grab_focus();
        buffer.place_cursor(&iter);
        let reader = editor
            .downcast_ref::<crate::decorations::ReaderView>()
            .unwrap();
        reader.jump(&iter, 0.06);
        let target = reader.downgrade();
        // A caret move can reveal Markdown and change the scroll range in Live.
        glib::timeout_add_local_once(std::time::Duration::from_millis(90), move || {
            if let Some(reader) = target.upgrade().filter(|reader| reader.is_mapped()) {
                reader.keep_jump_visible();
            }
        });
    }
}

fn heading_slug(title: &str) -> String {
    let normalized = glib::normalize(title, glib::NormalizeMode::AllCompose);
    let clean: String = normalized
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '_' | '-'))
        .collect();
    let slug: String = clean
        .trim()
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .collect();
    if slug.is_empty() {
        "section".into()
    } else {
        slug
    }
}
