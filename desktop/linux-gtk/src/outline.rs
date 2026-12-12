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
    selection: gtk::SingleSelection,
    list: gtk::ListView,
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
            crate::workspace::activate_on_click(item, &label);
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let entry = item.item().and_downcast::<gtk::StringObject>().unwrap();
            if let Some((level, title)) = entry.string().split_once('\t') {
                let label = item.child().and_downcast::<gtk::Label>().unwrap();
                label.set_label(title);
                crate::glass::tip(&label, title);
                let level = level.parse::<i32>().unwrap_or(1).clamp(1, 6);
                label.set_margin_start(8 + 14 * (level - 1));
                // Weight and tone step down with depth so the outline reads
                // as a hierarchy at a glance.
                for depth in 1..=3 {
                    label.remove_css_class(&format!("outline-h{depth}"));
                }
                label.add_css_class(&format!("outline-h{}", level.min(3)));
            }
        });
        let list = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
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
            selection: selection.clone(),
            list: list.clone(),
            entries: RefCell::new(Vec::new()),
            reader: reader.downgrade(),
            editor_offset: editor_offset.clone(),
        });
        let target = Rc::downgrade(&outline);
        let editor_view = editor.clone();
        let editor = editor.downgrade();
        let reader_view = reader.clone();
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
        // The heading of the section in view stays highlighted while
        // reading or writing, as a "you are here" marker.
        {
            // Opening Contents marks the section already in view.
            let target = Rc::downgrade(&outline);
            let views = [editor_view.downgrade(), reader_view.downgrade()];
            outline.widget.connect_map(move |_| {
                let Some(outline) = target.upgrade() else { return };
                for view in views.iter().filter_map(glib::WeakRef::upgrade) {
                    if view.is_mapped() {
                        outline.follow(&view);
                    }
                }
                // Once laid out, bring the marked heading into view.
                let target = Rc::downgrade(&outline);
                glib::idle_add_local_once(move || {
                    if let Some(outline) = target.upgrade() {
                        let selected = outline.selection.selected();
                        if selected != gtk::INVALID_LIST_POSITION {
                            outline.list.scroll_to(selected, gtk::ListScrollFlags::NONE, None);
                        }
                    }
                });
            });
        }
        for view in [editor_view, reader_view] {
            let pending = Rc::new(std::cell::Cell::new(false));
            let target = Rc::downgrade(&outline);
            let watch = move |view: &gtk::TextView| {
                let Some(adjustment) = view.vadjustment() else { return };
                let (target, pending, weak) = (target.clone(), pending.clone(), view.downgrade());
                adjustment.connect_value_changed(move |_| {
                    if pending.replace(true) {
                        return;
                    }
                    let (target, pending, weak) = (target.clone(), pending.clone(), weak.clone());
                    glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                        pending.set(false);
                        if let (Some(outline), Some(view)) = (target.upgrade(), weak.upgrade()) {
                            outline.follow(&view);
                        }
                    });
                });
            };
            watch(&view);
            view.connect_vadjustment_notify(move |view| watch(view));
        }
        outline
    }

    /// Highlight the heading of the section at the top of `view`.
    fn follow(&self, view: &gtk::TextView) {
        if !view.is_mapped() {
            return;
        }
        let Some(adjustment) = view.vadjustment() else { return };
        let (iter, _) = view.line_at_y(adjustment.value() as i32 + 32);
        let index = self.index_at(view, iter.offset());
        let position = index.map_or(gtk::INVALID_LIST_POSITION, |index| index as u32);
        if self.selection.selected() == position {
            return;
        }
        self.selection.set_selected(position);
        if let Some(index) = index.filter(|_| self.widget.is_mapped()) {
            self.list.scroll_to(index as u32, gtk::ListScrollFlags::NONE, None);
        }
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
                let id = heading_id(&heading.title, &mut counts);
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
        let index = self.index_at(view, offset)?;
        let row = self.rows.string(index as u32)?;
        Some(row.split_once('\t').map_or(row.to_string(), |(_, title)| title.to_owned()))
    }

    fn index_at(&self, view: &gtk::TextView, offset: i32) -> Option<usize> {
        let reading = self.reader.upgrade().as_ref() == Some(view);
        let buffer = view.buffer();
        let entries = self.entries.borrow();
        entries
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
            .last()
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

pub(super) fn heading_id(title: &str, counts: &mut std::collections::HashMap<String, usize>) -> String {
    let slug = heading_slug(title);
    let prior = counts.entry(slug.clone()).or_default();
    let id = if *prior == 0 { slug } else { format!("{slug}-{prior}") };
    *prior += 1;
    id
}

pub(super) fn heading_slug(title: &str) -> String {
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
