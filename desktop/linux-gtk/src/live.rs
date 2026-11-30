use gtk::prelude::*;
use gtk::{glib, pango};
use smd_document::{live_spans, LiveStyle};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

pub(super) struct LiveEditor {
    buffer: gtk::TextBuffer,
    enabled: Cell<bool>,
    live: Cell<bool>,
    pending: RefCell<Option<glib::SourceId>>,
    line_start: gtk::TextMark,
    line_end: gtk::TextMark,
    marker: gtk::TextTag,
    heading: gtk::TextTag,
    bold: gtk::TextTag,
    italic: gtk::TextTag,
    strike: gtk::TextTag,
    code: gtk::TextTag,
    math: gtk::TextTag,
    math_command: gtk::TextTag,
    link: gtk::TextTag,
    reveal: gtk::TextTag,
}

impl LiveEditor {
    pub(super) fn attach(buffer: gtk::TextBuffer) -> Rc<Self> {
        let start = buffer.start_iter();
        let editor = Rc::new(Self {
            line_start: buffer.create_mark(None, &start, true),
            line_end: buffer.create_mark(None, &start, false),
            buffer,
            enabled: Cell::new(false),
            live: Cell::new(false),
            pending: RefCell::new(None),
            marker: gtk::TextTag::builder().invisible(true).build(),
            heading: gtk::TextTag::builder().scale(1.28).weight(700).build(),
            bold: gtk::TextTag::builder().weight(700).build(),
            italic: gtk::TextTag::builder().style(pango::Style::Italic).build(),
            strike: gtk::TextTag::builder().strikethrough(true).build(),
            code: gtk::TextTag::builder().family("monospace").build(),
            math: gtk::TextTag::builder().foreground("#d7b3f2").build(),
            math_command: gtk::TextTag::builder().foreground("#8ed6e6").build(),
            link: gtk::TextTag::builder().foreground("#9ad8d0").build(),
            reveal: gtk::TextTag::builder().invisible(false).build(),
        });
        for tag in editor
            .tags()
            .map(|(_, tag)| tag)
            .into_iter()
            .chain([&editor.reveal])
        {
            editor.buffer.tag_table().add(tag);
        }
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_mark_set(move |buffer, cursor, mark| {
            if *mark == buffer.get_insert() {
                if let Some(editor) = weak.upgrade().filter(|editor| editor.live.get()) {
                    editor.reveal_line(*cursor);
                }
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_changed(move |_| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.enabled.get()) {
                editor.schedule();
            }
        });
        editor
    }

    pub(super) fn set_mode(&self, enabled: bool, live: bool) {
        let previous_enabled = self.enabled.replace(enabled);
        let previous_live = self.live.replace(live);
        if previous_enabled == enabled && previous_live == live {
            return;
        }
        if enabled {
            self.marker.set_invisible(live);
            let accent = gtk::gdk::RGBA::new(0.95, 0.74, 0.52, 1.0);
            self.heading.set_scale(if live { 1.28 } else { 1.0 });
            self.heading.set_foreground_rgba((!live).then_some(&accent));
            self.marker.set_foreground_rgba((!live).then_some(&accent));
            let code_ink = gtk::gdk::RGBA::new(0.62, 0.82, 0.71, 1.0);
            self.code.set_foreground_rgba((!live).then_some(&code_ink));
            self.refresh();
            if live {
                self.reveal_line(self.buffer.iter_at_mark(&self.buffer.get_insert()));
            }
        } else {
            if let Some(timer) = self.pending.take() {
                timer.remove();
            }
            let (start, end) = self.buffer.bounds();
            for tag in self
                .tags()
                .map(|(_, tag)| tag)
                .into_iter()
                .chain([&self.reveal])
            {
                self.buffer.remove_tag(tag, &start, &end);
            }
        }
    }

    fn tags(&self) -> [(LiveStyle, &gtk::TextTag); 9] {
        [
            (LiveStyle::Marker, &self.marker),
            (LiveStyle::Heading, &self.heading),
            (LiveStyle::Bold, &self.bold),
            (LiveStyle::Italic, &self.italic),
            (LiveStyle::Strike, &self.strike),
            (LiveStyle::Code, &self.code),
            (LiveStyle::Math, &self.math),
            (LiveStyle::MathCommand, &self.math_command),
            (LiveStyle::Link, &self.link),
        ]
    }

    fn schedule(self: &Rc<Self>) {
        if let Some(timer) = self.pending.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        self.pending.replace(Some(glib::timeout_add_local_once(
            Duration::from_millis(100),
            move || {
                if let Some(editor) = weak.upgrade() {
                    editor.pending.take();
                    editor.refresh();
                    if editor.live.get() {
                        editor.reveal_line(editor.buffer.iter_at_mark(&editor.buffer.get_insert()));
                    }
                }
            },
        )));
    }

    fn refresh(&self) {
        let (start, end) = self.buffer.bounds();
        let text = self.buffer.slice(&start, &end, true);
        let spans = live_spans(&text);
        let mut boundaries: Vec<_> = spans
            .iter()
            .flat_map(|span| [span.bytes.start, span.bytes.end])
            .collect();
        boundaries.sort_unstable();
        boundaries.dedup();
        let (mut last, mut offset) = (0, 0);
        let offsets: Vec<_> = boundaries
            .iter()
            .map(|&byte| {
                offset += text[last..byte].chars().count() as i32;
                last = byte;
                offset
            })
            .collect();
        let offset_at = |byte| offsets[boundaries.binary_search(&byte).unwrap()];
        for (style, tag) in self.tags() {
            let mut ranges: Vec<_> = spans
                .iter()
                .filter(|span| span.style == style)
                .map(|span| offset_at(span.bytes.start)..offset_at(span.bytes.end))
                .collect();
            ranges.sort_unstable_by_key(|range| range.start);
            let mut merged: Vec<Range<i32>> = Vec::with_capacity(ranges.len());
            for range in ranges {
                if let Some(previous) = merged
                    .last_mut()
                    .filter(|previous| previous.end >= range.start)
                {
                    previous.end = previous.end.max(range.end);
                } else {
                    merged.push(range);
                }
            }
            self.update_tag(tag, &merged);
        }
    }

    fn update_tag(&self, tag: &gtk::TextTag, desired: &[Range<i32>]) {
        let mut iter = self.buffer.start_iter();
        let mut current = Vec::new();
        while !iter.is_end() {
            if !iter.has_tag(tag) && !iter.forward_to_tag_toggle(Some(tag)) {
                break;
            }
            let start = iter.offset();
            if !iter.forward_to_tag_toggle(Some(tag)) {
                iter = self.buffer.end_iter();
            }
            current.push(start..iter.offset());
        }
        // GTK shifts existing tags alongside an edit. Preserve the matching
        // prefix and suffix so changing one word doesn't restyle the note.
        let prefix = current
            .iter()
            .zip(desired)
            .take_while(|(a, b)| a == b)
            .count();
        let current = &current[prefix..];
        let desired = &desired[prefix..];
        let suffix = current
            .iter()
            .rev()
            .zip(desired.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let current = &current[..current.len() - suffix];
        let desired = &desired[..desired.len() - suffix];
        let Some(start) = current
            .first()
            .into_iter()
            .chain(desired.first())
            .map(|range| range.start)
            .min()
        else {
            return;
        };
        let end = current
            .last()
            .into_iter()
            .chain(desired.last())
            .map(|range| range.end)
            .max()
            .unwrap();
        let iter_at = |offset| self.buffer.iter_at_offset(offset);
        self.buffer.remove_tag(tag, &iter_at(start), &iter_at(end));
        for range in desired {
            self.buffer
                .apply_tag(tag, &iter_at(range.start), &iter_at(range.end));
        }
    }

    fn reveal_line(&self, mut cursor: gtk::TextIter) {
        cursor.set_line_offset(0);
        let mut line_end = cursor;
        line_end.forward_line();
        let old_start = self.buffer.iter_at_mark(&self.line_start);
        let old_end = self.buffer.iter_at_mark(&self.line_end);
        if cursor == old_start && line_end == old_end && old_start.has_tag(&self.reveal) {
            return;
        }
        self.buffer.remove_tag(&self.reveal, &old_start, &old_end);
        self.buffer.move_mark(&self.line_start, &cursor);
        self.buffer.move_mark(&self.line_end, &line_end);
        self.buffer.apply_tag(&self.reveal, &cursor, &line_end);
    }
}
