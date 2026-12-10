//! Source mode chrome matching the Qt build's CodeMirror editor: a gutter
//! with line numbers and heading fold chevrons, an active-line tint, and a
//! status bar (language, Ln/Col, Typewriter, Wrap lines, UTF-8).
use gtk::{glib, graphene, gsk, pango, prelude::*};
use crate::i18n::tr;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    ((1..=6).contains(&hashes) && line[hashes..].starts_with([' ', '\t'])).then_some(hashes)
}

/// Fences with more than this many lines start folded in Source.
const LONG_FENCE: usize = 40;

/// Fenced blocks of `text` (code, svg, mermaid, smd-* …) whose body has
/// more than `longer_than` lines, as (opening line, closing line). A fence
/// with no closing line is left alone.
fn long_fences(text: &str, longer_than: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut open: Option<(usize, u8, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start_matches([' ', '\t', '>']).trim_start();
        let marker = trimmed.bytes().next().filter(|&b| b == b'`' || b == b'~');
        let run = marker.map_or(0, |marker| trimmed.bytes().take_while(|&b| b == marker).count());
        match (open, marker) {
            (None, Some(marker)) if run >= 3 && !(marker == b'`' && trimmed[run..].contains('`')) => {
                open = Some((index, marker, run));
            }
            (Some((start, fence, length)), Some(marker))
                if marker == fence && run >= length && trimmed[run..].trim().is_empty() =>
            {
                if index - start - 1 > longer_than {
                    found.push((start, index));
                }
                open = None;
            }
            _ => {}
        }
    }
    found
}

fn line_text(buffer: &gtk::TextBuffer, line: i32) -> String {
    let Some(start) = buffer.iter_at_line(line) else { return String::new() };
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    buffer.text(&start, &end, true).to_string()
}

/// The Source editor's monospace face, as `fonts::apply` styles it.
pub(super) fn source_font() -> pango::FontDescription {
    let size = crate::fonts::ReadingFont::get().map_or(18.0, |font| font.size())
        * crate::settings::system_text_scale()
        * crate::fonts::SOURCE_SCALE;
    let mut font = pango::FontDescription::from_string("JetBrains Mono, JetBrainsMono Nerd Font Mono, Noto Sans Mono, monospace");
    font.set_absolute_size(size * f64::from(pango::SCALE));
    font
}

/// The editor's monospace face (see `fonts::apply`) for line numbers.
fn gutter_font() -> pango::FontDescription {
    let size = crate::fonts::ReadingFont::get().map_or(18.0, |font| font.size()) * crate::fonts::SOURCE_SCALE;
    let mut font = pango::FontDescription::from_string("JetBrains Mono, JetBrainsMono Nerd Font Mono, Noto Sans Mono, monospace");
    font.set_absolute_size(size * 0.92 * f64::from(pango::SCALE));
    font
}

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Gutter {
        pub view: RefCell<Option<glib::WeakRef<gtk::TextView>>>,
        pub(crate) chrome: RefCell<Weak<super::SourceChrome>>,
        pub width: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Gutter {
        const NAME: &'static str = "SuperMdSourceGutter";
        type Type = super::Gutter;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Gutter {}

    impl WidgetImpl for Gutter {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                let width = self.width.get().max(48);
                (width, width, -1, -1)
            } else {
                (0, 0, -1, -1)
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(chrome) = self.chrome.borrow().upgrade() {
                chrome.draw_gutter(&self.obj(), snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct Gutter(ObjectSubclass<imp::Gutter>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

pub(super) struct SourceChrome {
    view: glib::WeakRef<gtk::TextView>,
    buffer: gtk::TextBuffer,
    gutter: Gutter,
    active: gtk::TextTag,
    folded: gtk::TextTag,
    /// Folded heading and fence lines, tracked by marks at their line starts.
    folds: RefCell<Vec<gtk::TextMark>>,
    /// Long fences as (opening line, closing line); `None` once the text changes.
    fences: RefCell<Option<Vec<(i32, i32)>>>,
    enabled: Cell<bool>,
    typewriter: Cell<bool>,
    wrap: Cell<bool>,
    position: gtk::Label,
    pub(super) status: gtk::Box,
    typewriter_button: gtk::ToggleButton,
    pane: glib::WeakRef<gtk::ScrolledWindow>,
}

thread_local! {
    static CHROMES: RefCell<Vec<Weak<SourceChrome>>> = const { RefCell::new(Vec::new()) };
}

/// The saved typewriter-scrolling preference (off by default, as in Qt).
pub(super) fn typewriter() -> bool {
    settings_flag("Typewriter", false)
}

thread_local! {
    static TYPEWRITER_ON: Cell<Option<bool>> = const { Cell::new(None) };
}

/// The preference without reading the settings file: Live asks on every
/// caret move.
pub(super) fn typewriter_on() -> bool {
    TYPEWRITER_ON.with(|on| {
        on.get().unwrap_or_else(|| {
            let saved = typewriter();
            on.set(Some(saved));
            saved
        })
    })
}

/// Turn typewriter scrolling on or off in every open editor and remember it.
pub(super) fn set_typewriter(on: bool) {
    crate::fonts::update_settings(|file| file.set_boolean("Source", "Typewriter", on));
    TYPEWRITER_ON.with(|cached| cached.set(Some(on)));
    CHROMES.with(|chromes| {
        chromes.borrow_mut().retain(|chrome| {
            let Some(chrome) = chrome.upgrade() else { return false };
            if chrome.typewriter_button.is_active() != on {
                chrome.typewriter_button.set_active(on);
            }
            true
        });
    });
}

fn settings_flag(key: &str, default: bool) -> bool {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file.boolean("Source", key).unwrap_or(default)
}

impl SourceChrome {
    pub(super) fn attach(view: &gtk::TextView, pane: &gtk::ScrolledWindow) -> Rc<Self> {
        let buffer = view.buffer();
        let active = gtk::TextTag::builder().name("source-active-line").build();
        let folded = gtk::TextTag::builder()
            .name("source-folded")
            .invisible(true)
            .pixels_above_lines(0)
            .pixels_below_lines(0)
            .pixels_inside_wrap(0)
            .build();
        buffer.tag_table().add(&active);
        buffer.tag_table().add(&folded);
        let gutter: Gutter = glib::Object::new();
        gutter.add_css_class("source-gutter");
        let position = gtk::Label::builder().label(trf!("Ln {line}, Col {column}", line = 1, column = 1)).css_classes(["source-position"]).build();
        let status = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        status.add_css_class("source-status");
        status.append(&gtk::Label::builder().label("Markdown").css_classes(["source-language"]).build());
        status.append(&position);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        status.append(&spacer);
        let typewriter_button = gtk::ToggleButton::with_label(tr("Typewriter"));
        crate::glass::tip(&typewriter_button, tr("Toggle typewriter scrolling (Ctrl+Alt+T)"));
        let wrap_button = gtk::ToggleButton::with_label(tr("Wrap lines"));
        crate::glass::tip(&wrap_button, tr("Toggle line wrapping"));
        status.append(&typewriter_button);
        status.append(&wrap_button);
        status.append(&gtk::Label::builder().label("UTF-8").css_classes(["source-encoding"]).build());
        status.set_visible(false);
        let chrome = Rc::new(Self {
            view: view.downgrade(),
            buffer: buffer.clone(),
            gutter: gutter.clone(),
            active,
            folded,
            folds: RefCell::new(Vec::new()),
            fences: RefCell::new(None),
            enabled: Cell::new(false),
            typewriter: Cell::new(settings_flag("Typewriter", false)),
            wrap: Cell::new(settings_flag("Wrap", true)),
            position,
            status,
            typewriter_button: typewriter_button.clone(),
            pane: pane.downgrade(),
        });
        {
            use gtk::subclass::prelude::ObjectSubclassIsExt;
            gutter.imp().view.replace(Some(view.downgrade()));
            gutter.imp().chrome.replace(Rc::downgrade(&chrome));
        }
        CHROMES.with(|chromes| chromes.borrow_mut().push(Rc::downgrade(&chrome)));
        typewriter_button.set_active(chrome.typewriter.get());
        wrap_button.set_active(chrome.wrap.get());
        let weak = Rc::downgrade(&chrome);
        typewriter_button.connect_toggled(move |button| {
            if let Some(chrome) = weak.upgrade() {
                chrome.typewriter.set(button.is_active());
                crate::fonts::update_settings(|file| file.set_boolean("Source", "Typewriter", button.is_active()));
                TYPEWRITER_ON.with(|cached| cached.set(Some(button.is_active())));
                chrome.follow_cursor();
            }
        });
        let weak = Rc::downgrade(&chrome);
        wrap_button.connect_toggled(move |button| {
            if let Some(chrome) = weak.upgrade() {
                chrome.wrap.set(button.is_active());
                crate::fonts::update_settings(|file| file.set_boolean("Source", "Wrap", button.is_active()));
                chrome.apply_wrap();
            }
        });
        let weak = Rc::downgrade(&chrome);
        buffer.connect_mark_set(move |_, at, mark| {
            let name = mark.name();
            if matches!(name.as_deref(), Some("insert" | "find-active-start")) {
                if let Some(chrome) = weak.upgrade().filter(|chrome| chrome.enabled.get()) {
                    // The caret or a find match never sits in folded text.
                    if at.has_tag(&chrome.folded) {
                        chrome.unfold_around(at.offset());
                    }
                    if name.as_deref() == Some("insert") {
                        chrome.cursor_moved();
                    }
                }
            }
        });
        let weak = Rc::downgrade(&chrome);
        buffer.connect_changed(move |_| {
            if let Some(chrome) = weak.upgrade() {
                chrome.fences.replace(None);
            }
            if let Some(chrome) = weak.upgrade().filter(|chrome| chrome.enabled.get()) {
                chrome.update_width();
                chrome.cursor_moved();
            }
        });
        let weak = gutter.downgrade();
        pane.vadjustment().connect_value_changed(move |_| {
            if let Some(gutter) = weak.upgrade() {
                gutter.queue_draw();
            }
        });
        // A resize rewraps lines and GtkTextView revalidates their heights
        // in idle passes, which changes the adjustment's bounds (not its
        // value): redraw then too, or numbers stay at the old line heights.
        for adjustment in [pane.vadjustment(), pane.hadjustment()] {
            let weak = gutter.downgrade();
            adjustment.connect_changed(move |_| {
                if let Some(gutter) = weak.upgrade() {
                    gutter.queue_draw();
                }
            });
        }
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&chrome);
        click.connect_pressed(move |_, _, _, y| {
            if let Some(chrome) = weak.upgrade() {
                chrome.click(y);
            }
        });
        gutter.add_controller(click);
        chrome
    }

    /// Source mode on or off (Live and Read hide the code chrome).
    pub(super) fn set_enabled(&self, enabled: bool) {
        let Some(view) = self.view.upgrade() else { return };
        if self.enabled.replace(enabled) == enabled && enabled == view.gutter(gtk::TextWindowType::Left).is_some() {
            return;
        }
        if enabled {
            view.add_css_class("source-code");
            view.set_gutter(gtk::TextWindowType::Left, Some(&self.gutter));
            self.fold_long_fences();
            self.update_width();
            self.cursor_moved();
        } else {
            view.remove_css_class("source-code");
            view.set_gutter(gtk::TextWindowType::Left, gtk::Widget::NONE);
            let (start, end) = self.buffer.bounds();
            crate::live::clear_tag(&self.buffer, &self.active, &start, &end);
            crate::live::clear_tag(&self.buffer, &self.folded, &start, &end);
            for mark in self.folds.take() {
                self.buffer.delete_mark(&mark);
            }
        }
        self.status.set_visible(enabled);
        // The zoom surface lays Source out differently (see `reflows`).
        view.queue_resize();
        self.apply_wrap();
        self.restyle();
    }

    /// Theme-dependent colours (accent tint for the active line).
    pub(super) fn restyle(&self) {
        let mut tint = crate::appearance::Skin::role("primary");
        tint.set_alpha(0.07);
        self.active.set_paragraph_background_rgba(Some(&tint));
        self.gutter.queue_draw();
    }

    fn apply_wrap(&self) {
        let Some(view) = self.view.upgrade() else { return };
        let wrap = !self.enabled.get() || self.wrap.get();
        view.set_wrap_mode(if wrap { gtk::WrapMode::WordChar } else { gtk::WrapMode::None });
        if let Some(pane) = self.pane.upgrade() {
            pane.set_hscrollbar_policy(if wrap { gtk::PolicyType::Never } else { gtk::PolicyType::Automatic });
        }
    }

    fn update_width(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let Some(view) = self.view.upgrade() else { return };
        let digits = self.buffer.line_count().max(1).to_string().len().max(2) as i32;
        let layout = view.create_pango_layout(Some(&"8".repeat(digits as usize)));
        layout.set_font_description(Some(&gutter_font()));
        let (width, _) = layout.pixel_size();
        // Padding as CodeMirror: 16 px before, 10 px after the numbers, then
        // a fold column.
        let total = 16 + width + 10 + 22;
        if self.gutter.imp().width.replace(total) != total {
            self.gutter.queue_resize();
        }
        self.gutter.queue_draw();
    }

    fn cursor_moved(&self) {
        let insert = self.buffer.iter_at_mark(&self.buffer.get_insert());
        self.position.set_text(&trf!("Ln {line}, Col {column}", line = insert.line() + 1, column = insert.line_offset() + 1));
        let (start, end) = self.buffer.bounds();
        crate::live::clear_tag(&self.buffer, &self.active, &start, &end);
        if !self.buffer.has_selection() {
            let mut line_start = insert;
            line_start.set_line_offset(0);
            let mut line_end = line_start;
            line_end.forward_line();
            self.buffer.apply_tag(&self.active, &line_start, &line_end);
        }
        self.gutter.queue_draw();
        self.follow_cursor();
    }

    fn follow_cursor(&self) {
        if !self.typewriter.get() || !self.enabled.get() {
            return;
        }
        let Some(view) = self.view.upgrade() else { return };
        let mark = self.buffer.get_insert();
        glib::idle_add_local_once(move || {
            view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.5);
        });
    }

    fn fold_end(&self, line: i32, level: usize) -> i32 {
        let count = self.buffer.line_count();
        let mut next = line + 1;
        let mut fenced = false;
        while next < count {
            let text = line_text(&self.buffer, next);
            if text.trim_start().starts_with("```") || text.trim_start().starts_with("~~~") {
                fenced = !fenced;
            }
            if !fenced && heading_level(&text).is_some_and(|other| other <= level) {
                break;
            }
            next += 1;
        }
        next
    }

    fn is_folded(&self, line: i32) -> Option<usize> {
        self.folds
            .borrow()
            .iter()
            .position(|mark| self.buffer.iter_at_mark(mark).line() == line)
    }

    fn long_fence_lines(&self) -> Vec<(i32, i32)> {
        self.fences
            .borrow_mut()
            .get_or_insert_with(|| {
                let (start, end) = self.buffer.bounds();
                long_fences(&self.buffer.text(&start, &end, true), LONG_FENCE)
                    .into_iter()
                    .map(|(open, close)| (open as i32, close as i32))
                    .collect()
            })
            .clone()
    }

    /// The text a fold at `line` hides: from the end of a heading line to
    /// the end of its section, or a long fence's body.
    /// Whole lines are hidden, newlines too: a line that keeps a visible
    /// newline keeps its height and leaves a gap under the fold.
    fn fold_range(&self, line: i32) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let from = self.buffer.iter_at_line(line + 1).filter(|from| from.line() == line + 1)?;
        let end_line = if let Some(level) = heading_level(&line_text(&self.buffer, line)) {
            self.fold_end(line, level)
        } else {
            // The closing fence stays in sight under the opening one.
            let (_, close) = self.long_fence_lines().into_iter().find(|(open, _)| *open == line)?;
            close
        };
        let to = self.buffer.iter_at_line(end_line).filter(|to| to.line() == end_line).unwrap_or_else(|| self.buffer.end_iter());
        (from.offset() < to.offset()).then_some((from, to))
    }

    /// Hide every folded range again (after one opens, so a fold nested
    /// in it stays folded, or after an edit moved the text).
    fn refold(&self) {
        let (start, end) = self.buffer.bounds();
        crate::live::clear_tag(&self.buffer, &self.folded, &start, &end);
        let mut folds = self.folds.borrow_mut();
        folds.retain(|mark| {
            let line = self.buffer.iter_at_mark(mark).line();
            let keep = self.fold_range(line).map(|(from, to)| self.buffer.apply_tag(&self.folded, &from, &to)).is_some();
            if !keep {
                self.buffer.delete_mark(mark);
            }
            keep
        });
    }

    fn fold(&self, line: i32) {
        let Some((from, _)) = self.fold_range(line) else { return };
        let start = self.buffer.iter_at_line(line).unwrap_or(from);
        self.folds.borrow_mut().push(self.buffer.create_mark(None, &start, true));
        self.refold();
        // Keep the caret out of hidden text: at the end of the fold's line.
        let insert = self.buffer.iter_at_mark(&self.buffer.get_insert());
        if insert.has_tag(&self.folded) {
            let mut end = start;
            end.forward_to_line_end();
            self.buffer.place_cursor(&end);
        }
    }

    /// Long fences start folded, unless the caret is in one.
    fn fold_long_fences(&self) {
        let caret = self.buffer.iter_at_mark(&self.buffer.get_insert()).line();
        for (open, close) in self.long_fence_lines() {
            if self.is_folded(open).is_none() && !(open < caret && caret <= close) {
                self.fold(open);
            }
        }
        self.gutter.queue_draw();
    }

    /// Open every fold that hides the character at `offset`.
    fn unfold_around(&self, offset: i32) {
        let hiding: Vec<i32> = self
            .folds
            .borrow()
            .iter()
            .map(|mark| self.buffer.iter_at_mark(mark).line())
            .filter(|&fold| {
                self.fold_range(fold).is_some_and(|(from, to)| from.offset() <= offset && offset < to.offset().max(from.offset() + 1))
            })
            .collect();
        for fold in hiding {
            if let Some(index) = self.is_folded(fold) {
                let mark = self.folds.borrow_mut().remove(index);
                self.buffer.delete_mark(&mark);
            }
        }
        self.refold();
        self.gutter.queue_draw();
    }

    fn click(&self, y: f64) {
        let Some(view) = self.view.upgrade() else { return };
        let (_, buffer_y) = view.window_to_buffer_coords(gtk::TextWindowType::Left, 0, y as i32);
        let (iter, _) = view.line_at_y(buffer_y);
        let line = iter.line();
        if let Some(index) = self.is_folded(line) {
            let mark = self.folds.borrow_mut().remove(index);
            self.buffer.delete_mark(&mark);
            self.refold();
        } else {
            self.fold(line);
        }
        self.gutter.queue_draw();
    }

    fn draw_gutter(&self, gutter: &Gutter, snapshot: &gtk::Snapshot) {
        let Some(view) = self.view.upgrade() else { return };
        let width = gutter.width() as f32;
        let visible = view.visible_rect();
        let (mut iter, _) = view.line_at_y(visible.y());
        let insert_line = self.buffer.iter_at_mark(&self.buffer.get_insert()).line();
        let muted = crate::appearance::Skin::role("muted");
        let primary = crate::appearance::Skin::role("primary");
        let font = gutter_font();
        let mut bold = font.clone();
        bold.set_weight(pango::Weight::Semibold);
        let number_right = width - 32.0;
        let fences = self.long_fence_lines();
        loop {
            let (line_y, _) = view.line_yrange(&iter);
            if line_y > visible.y() + visible.height() {
                break;
            }
            let location = view.iter_location(&iter);
            let (_, window_y) = view.buffer_to_window_coords(gtk::TextWindowType::Left, 0, location.y());
            let line = iter.line();
            let current = line == insert_line;
            let layout = view.create_pango_layout(Some(&(line + 1).to_string()));
            layout.set_font_description(Some(if current { &bold } else { &font }));
            let (text_width, text_height) = layout.pixel_size();
            let y = window_y as f32 + (location.height() - text_height) as f32 / 2.0;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(number_right - text_width as f32, y));
            snapshot.append_layout(&layout, if current { &primary } else { &muted });
            snapshot.restore();
            if heading_level(&line_text(&self.buffer, line)).is_some()
                || fences.iter().any(|(open, _)| *open == line)
            {
                let folded = self.is_folded(line).is_some();
                let cx = width - 16.0;
                let cy = window_y as f32 + location.height() as f32 / 2.0 + 3.0;
                let path = gsk::PathBuilder::new();
                if folded {
                    path.move_to(cx - 2.5, cy - 5.0);
                    path.line_to(cx + 2.5, cy);
                    path.line_to(cx - 2.5, cy + 5.0);
                } else {
                    path.move_to(cx - 5.0, cy - 2.5);
                    path.line_to(cx, cy + 2.5);
                    path.line_to(cx + 5.0, cy - 2.5);
                }
                let stroke = gsk::Stroke::new(1.8);
                stroke.set_line_cap(gsk::LineCap::Round);
                stroke.set_line_join(gsk::LineJoin::Round);
                snapshot.append_stroke(&path.to_path(), &stroke, &muted);
            }
            if !view.forward_display_line_end(&mut iter) && iter.is_end() {
                break;
            }
            // Advance to the next logical line (skipping folded text).
            if !iter.forward_line() {
                break;
            }
            while iter.has_tag(&self.folded) && !iter.is_end() {
                if !iter.forward_line() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod fence_tests {
    use super::long_fences;

    fn note(body: usize, fence: &str, info: &str) -> String {
        let mut text = format!("# Title\n\n{fence}{info}\n");
        for line in 0..body {
            text.push_str(&format!("line {line}\n"));
        }
        text.push_str(fence);
        text.push_str("\nafter\n");
        text
    }

    #[test]
    fn long_fences_fold_short_ones_do_not() {
        assert_eq!(long_fences(&note(41, "```", "mermaid"), 40), [(2, 44)]);
        assert_eq!(long_fences(&note(41, "~~~~", "smd-plot"), 40), [(2, 44)]);
        assert!(long_fences(&note(40, "```", "python"), 40).is_empty());
    }

    #[test]
    fn a_fence_closes_only_on_its_own_marker() {
        let text = "````svg\n```\n~~~\nx\n````\n";
        assert_eq!(long_fences(text, 2), [(0, 4)]);
        assert!(long_fences("```\na\nb\nc\n", 1).is_empty(), "an unclosed fence stays open");
        assert!(long_fences("``inline`` code\na\nb\n``\n", 1).is_empty());
    }
}
