use crate::decorations::{self, Decoration, Kind, ReaderView};
use gtk::prelude::*;
use gtk::{glib, pango};
use smd_document::{live_layout, LiveDecoration, LiveStyle};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

pub(super) struct LiveEditor {
    buffer: gtk::TextBuffer,
    view: glib::WeakRef<gtk::TextView>,
    enabled: Cell<bool>,
    /// Styled but off the view (`pause`): no restyling until `resume`.
    paused: Cell<bool>,
    live: Cell<bool>,
    pending: RefCell<Option<glib::SourceId>>,
    /// A mouse button is down (or a double click may follow): the caret's
    /// line reveals its syntax only afterwards, so the words under the
    /// pointer do not move between the clicks of a double click.
    held: Cell<bool>,
    /// Where the last first click landed: a double or triple click
    /// selects there, even once the click's line shows its syntax.
    press_mark: gtk::TextMark,
    line_start: gtk::TextMark,
    line_end: gtk::TextMark,
    marker: gtk::TextTag,
    headings: [gtk::TextTag; 6],
    quote: gtk::TextTag,
    callout_title: gtk::TextTag,
    callout_top: gtk::TextTag,
    callout_bottom: gtk::TextTag,
    bold: gtk::TextTag,
    italic: gtk::TextTag,
    strike: gtk::TextTag,
    code: gtk::TextTag,
    /// Live's fenced code blocks: inset inside their card, with the fence
    /// lines quiet (`code_fence`), as Obsidian shows them.
    code_block: gtk::TextTag,
    code_fence: gtk::TextTag,
    math: gtk::TextTag,
    math_command: gtk::TextTag,
    link: gtk::TextTag,
    reveal: gtk::TextTag,
    blank: gtk::TextTag,
    properties: gtk::TextTag,
    /// Space below a heading (by level) or a callout, carried as space
    /// *above* the next line: see `after_ranges`.
    after_headings: [gtk::TextTag; 6],
    after_callout: gtk::TextTag,
    /// Callout title colours by callout kind, as Read draws them.
    title_kinds: RefCell<std::collections::HashMap<String, gtk::TextTag>>,
    /// Hanging list indents by (depth, visible marker width in pixels).
    lists: RefCell<std::collections::HashMap<(u8, i32), gtk::TextTag>>,
    /// Source's hanging indents by marker width in pixels.
    hangs: RefCell<std::collections::HashMap<i32, gtk::TextTag>>,
    /// Code colours in fenced blocks (`syntax::KINDS` order), as Read's.
    syntax: [gtk::TextTag; 7],
}

impl LiveEditor {
    pub(super) fn attach(buffer: gtk::TextBuffer, view: &gtk::TextView) -> Rc<Self> {
        let start = buffer.start_iter();
        let editor = Rc::new(Self {
            line_start: buffer.create_mark(None, &start, true),
            line_end: buffer.create_mark(None, &start, false),
            buffer,
            view: view.downgrade(),
            enabled: Cell::new(false),
            paused: Cell::new(false),
            live: Cell::new(false),
            pending: RefCell::new(None),
            held: Cell::new(false),
            press_mark: gtk::TextMark::new(None, true),
            marker: gtk::TextTag::builder().invisible(true).build(),
            headings: decorations::HEADINGS
                .map(|(_, weight, _, _)| gtk::TextTag::builder().weight(weight).build()),
            quote: gtk::TextTag::builder()
                .accumulative_margin(true)
                .left_margin(24)
                .right_margin(24)
                .build(),
            callout_title: gtk::TextTag::builder().weight(700).build(),
            callout_top: gtk::TextTag::builder().pixels_above_lines(13).build(),
            // No space below of its own: `after_callout` puts it on the next line.
            callout_bottom: gtk::TextTag::new(None),
            bold: gtk::TextTag::builder().weight(700).build(),
            italic: gtk::TextTag::builder().style(pango::Style::Italic).build(),
            strike: gtk::TextTag::builder().strikethrough(true).build(),
            code: gtk::TextTag::builder().family("monospace").build(),
            code_block: gtk::TextTag::builder().left_margin(CODE_INSET).right_margin(CODE_INSET).accumulative_margin(true).build(),
            code_fence: gtk::TextTag::new(None),
            math: gtk::TextTag::builder().name("live-math").build(),
            math_command: gtk::TextTag::builder().name("live-math-command").build(),
            link: gtk::TextTag::new(None),
            reveal: gtk::TextTag::builder()
                .name("live-source-line")
                .invisible(false)
                .build(),
            // An empty line's newline sets its height: a short one gives the
            // reader's paragraph margin instead of a whole blank line.
            blank: gtk::TextTag::builder().scale(0.45).build(),
            // 1 px at most below a line that hides text: see `after_ranges`.
            properties: gtk::TextTag::builder().scale(0.8).family("monospace").pixels_below_lines(1).build(),
            after_headings: std::array::from_fn(|_| gtk::TextTag::new(None)),
            after_callout: gtk::TextTag::new(None),
            title_kinds: RefCell::new(std::collections::HashMap::new()),
            lists: RefCell::new(std::collections::HashMap::new()),
            hangs: RefCell::new(std::collections::HashMap::new()),
            syntax: std::array::from_fn(|_| gtk::TextTag::new(None)),
        });
        for tag in editor
            .tags()
            .map(|(_, tag)| tag)
            .into_iter()
            .chain([&editor.reveal, &editor.code_block, &editor.code_fence])
        {
            editor.buffer.tag_table().add(tag);
        }
        // Above the code tag, so a keyword's colour wins over code's own.
        for tag in &editor.syntax {
            editor.buffer.tag_table().add(tag);
        }
        // Lowest priority: a next line that sets its own space above (a
        // heading, a callout's top) keeps it.
        for tag in editor.after_headings.iter().chain([&editor.after_callout]) {
            editor.buffer.tag_table().add(tag);
            tag.set_priority(0);
        }
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_mark_set(move |buffer, cursor, mark| {
            if *mark == buffer.get_insert() {
                if let Some(editor) = weak.upgrade().filter(|editor| editor.live.get() && !editor.paused.get() && !editor.held.get()) {
                    editor.reveal_line(*cursor);
                }
            }
        });
        // A click shows its line's syntax as soon as the button is up (no
        // wait for a possible second click). Showing the syntax moves the
        // words, so a double or triple click selects the word or line
        // where the first click landed rather than what is under it now.
        let press = gtk::GestureClick::new();
        press.set_button(gtk::gdk::BUTTON_PRIMARY);
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&editor);
        press.connect_pressed(move |gesture, presses, x, y| {
            let Some(editor) = weak.upgrade() else { return };
            editor.held.set(true);
            let Some(view) = editor.view.upgrade() else { return };
            if presses == 1 {
                let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                if let Some(iter) = view.iter_at_location(bx, by) {
                    if editor.press_mark.buffer().is_none() {
                        editor.buffer.add_mark(&editor.press_mark, &iter);
                    } else {
                        editor.buffer.move_mark(&editor.press_mark, &iter);
                    }
                }
                return;
            }
            if !editor.live.get() || editor.press_mark.buffer().is_none() {
                return;
            }
            let at = editor.buffer.iter_at_mark(&editor.press_mark);
            let (start, end) = if presses == 2 { word_at(&at) } else { line_at(&at) };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            editor.buffer.select_range(&end, &start);
        });
        let weak = Rc::downgrade(&editor);
        let release = move || {
            let Some(editor) = weak.upgrade() else { return };
            editor.held.set(false);
            if editor.live.get() && !editor.paused.get() {
                editor.reveal_line(editor.buffer.iter_at_mark(&editor.buffer.get_insert()));
            }
        };
        let on_stop = release.clone();
        press.connect_released(move |_, _, _, _| release());
        press.connect_stopped(move |_| on_stop());
        view.add_controller(press);
        // GTK scrolls only until the caret's own box shows; on a heading
        // the caret sits in a hidden marker, so Ctrl+Home or arrowing up
        // left the large heading cut off at the top. Show its whole line.
        let weak = Rc::downgrade(&editor);
        view.connect_move_cursor(move |view, _, _, _| {
            let Some(editor) = weak.upgrade().filter(|editor| editor.live.get() && !editor.paused.get()) else { return };
            let view = view.downgrade();
            glib::idle_add_local_once(move || {
                let Some(view) = view.upgrade() else { return };
                let Some(adjustment) = view.vadjustment() else { return };
                let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
                let (top, height) = view.line_yrange(&cursor);
                let visible = view.visible_rect();
                if cursor.line() == 0 {
                    adjustment.set_value(adjustment.lower());
                } else if top < visible.y() && height < visible.height() {
                    adjustment.set_value(f64::from(top));
                }
            });
        });
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_changed(move |_| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.enabled.get() && !editor.paused.get()) {
                editor.schedule();
            }
        });
        editor
    }

    /// Live's text is put away to be shown again (`Projection::keep`):
    /// its decorations leave the view, its styling stays, so leaving and
    /// coming back don't restyle the whole note twice.
    pub(super) fn pause(&self) {
        if !self.enabled.get() || self.paused.replace(true) {
            return;
        }
        if let Some(timer) = self.pending.take() {
            timer.remove();
        }
        if self.live.get() {
            if let Some(view) = self.view.upgrade().and_downcast::<ReaderView>() {
                view.update_decorations(&self.buffer, Vec::new());
            }
        }
    }

    /// Paused (`pause`).
    pub(super) fn is_paused(&self) -> bool {
        self.paused.get()
    }

    /// Back on the view after `pause`: its decorations again.
    pub(super) fn resume(&self) {
        if !self.paused.replace(false) {
            return;
        }
        self.refresh();
        if self.live.get() {
            self.reveal_line(self.buffer.iter_at_mark(&self.buffer.get_insert()));
        }
    }

    pub(super) fn set_mode(&self, enabled: bool, live: bool) {
        self.paused.set(false);
        let previous_enabled = self.enabled.replace(enabled);
        let previous_live = self.live.replace(live);
        if previous_enabled == enabled && previous_live == live {
            return;
        }
        if enabled {
            self.marker.set_invisible(live);
            // A tag that merely *sets* visibility makes GTK lay out lines it
            // covers even when a Source fold hides them; unset it there.
            self.marker.set_property("invisible-set", live);
            for (tag, (scale, _, above, _)) in self.headings.iter().zip(decorations::HEADINGS) {
                tag.set_scale(if live { scale } else { 1.0 });
                tag.set_pixels_above_lines(if live {
                    (above * 0.45).round() as i32
                } else {
                    0
                });
                // Its space below rides on the next line: `after_ranges`.
                tag.set_pixels_below_lines(0);
            }
            self.colour();
            self.refresh();
            if live {
                self.reveal_line(self.buffer.iter_at_mark(&self.buffer.get_insert()));
            }
        } else {
            if previous_live {
                if let Some(view) = self.view.upgrade().and_downcast::<ReaderView>() {
                    view.update_decorations(&self.buffer, Vec::new());
                }
            }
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
                clear_tag(&self.buffer, tag, &start, &end);
            }
            for tag in self
                .lists
                .borrow()
                .values()
                .chain(self.title_kinds.borrow().values())
                .chain(self.hangs.borrow().values())
                .chain(self.syntax.iter())
            {
                clear_tag(&self.buffer, tag, &start, &end);
            }
        }
    }

    /// Syntax colours. Source follows the Qt CodeMirror theme (One Dark in
    /// dark schemes: coral headings, sage markers, muted underlined links).
    /// The character at `iter` is part of a link (Live and Source colouring).
    pub(super) fn is_link(&self, iter: &gtk::TextIter) -> bool {
        iter.has_tag(&self.link)
    }

    pub(super) fn colour(&self) {
        let live = self.live.get();
        let (light, accent) = crate::appearance::Skin::callout_appearance();
        let rgba = |hex: &str| gtk::gdk::RGBA::parse(hex).unwrap();
        let (heading, marker, link, code, math, command) = if light {
            (accent, rgba("#4f7a28"), rgba("#6a737d"), rgba("#2f6f5e"), rgba("#7a3e9d"), rgba("#1f6f8b"))
        } else {
            (rgba("#e06c75"), rgba("#98c379"), rgba("#7d8799"), rgba("#98c379"), rgba("#c678dd"), rgba("#56b6c2"))
        };
        // Live reveals the caret line's syntax as Obsidian does: markers in
        // a quiet but legible tone, maths source in the theme accent, both
        // derived from the theme so they read in light and dark alike.
        let (quiet, formula) = if live {
            let surface = crate::appearance::Skin::role("surface");
            let text = crate::appearance::Skin::role("text");
            let ink = crate::appearance::Skin::media_look(true).ink;
            let formula = gtk::gdk::RGBA::new(
                f32::from(ink[0]) / 255.0,
                f32::from(ink[1]) / 255.0,
                f32::from(ink[2]) / 255.0,
                1.0,
            );
            (legible_blend(&text, &surface, 0.42, 3.6), formula)
        } else {
            (marker, math)
        };
        for tag in &self.headings {
            tag.set_foreground_rgba((!live).then_some(&heading));
        }
        self.callout_title.set_foreground_rgba(Some(&accent));
        for (kind, tag) in self.title_kinds.borrow().iter() {
            tag.set_foreground_rgba(Some(&decorations::callout_color(kind)));
        }
        self.marker.set_foreground_rgba(Some(&quiet));
        self.properties.set_foreground_rgba(Some(&quiet));
        self.code.set_foreground_rgba((!live).then_some(&code));
        // Read's highlight.js colours, comments quiet and italic.
        let surface = crate::appearance::Skin::role("surface");
        let dark = 0.2126 * surface.red() + 0.7152 * surface.green() + 0.0722 * surface.blue() < 0.5;
        for (kind, tag) in crate::syntax::KINDS.iter().zip(&self.syntax) {
            if *kind == crate::syntax::Kind::Comment {
                let muted = crate::appearance::Skin::role("muted");
                tag.set_foreground_rgba(Some(&if dark { muted } else { rgba("#5d6675") }));
                tag.set_style(pango::Style::Italic);
            } else {
                tag.set_foreground(Some(crate::syntax::color(*kind, dark)));
            }
        }
        self.code_fence.set_foreground_rgba(Some(&quiet));
        self.math.set_foreground_rgba(Some(&formula));
        self.math_command.set_foreground_rgba(Some(&if live { formula } else { command }));
        // Live shows a link's whole source, so it takes the accent rather
        // than an underline across its URL.
        self.link.set_foreground_rgba(Some(if live { &formula } else { &link }));
        self.link.set_underline(if live { pango::Underline::None } else { pango::Underline::Low });
        // As Read's `.callout-title`: smaller, heavier, with room for the icon.
        let em = crate::fonts::ReadingFont::get().map_or(crate::fonts::DEFAULT_SIZE, |font| font.size());
        self.callout_title.set_scale(if live { 0.89 } else { 1.0 });
        self.callout_title.set_weight(if live { 820 } else { 700 });
        // Paragraph properties come from the line's first character, which
        // is the hidden `> [!kind]`, so the top line carries the indent.
        self.callout_top.set_indent(if live { (1.65 * 0.89 * em).round() as i32 } else { 0 });
        self.quote.set_left_margin(if live { 24 } else { 0 });
        self.quote.set_right_margin(if live { 24 } else { 0 });
    }

    fn tags(&self) -> impl Iterator<Item = (LiveStyle, &gtk::TextTag)> {
        [
            (LiveStyle::Marker, &self.marker),
            (LiveStyle::Bold, &self.bold),
            (LiveStyle::Italic, &self.italic),
            (LiveStyle::Strike, &self.strike),
            (LiveStyle::Code, &self.code),
            (LiveStyle::Math, &self.math),
            (LiveStyle::MathCommand, &self.math_command),
            (LiveStyle::Link, &self.link),
            (LiveStyle::Quote, &self.quote),
            (LiveStyle::CalloutTitle, &self.callout_title),
            (LiveStyle::CalloutTop, &self.callout_top),
            (LiveStyle::CalloutBottom, &self.callout_bottom),
            (LiveStyle::Blank, &self.blank),
            (LiveStyle::Properties, &self.properties),
        ]
        .into_iter()
        .chain(
            self.headings
                .iter()
                .enumerate()
                .map(|(index, tag)| (LiveStyle::Heading((index + 1) as u8), tag)),
        )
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
        let (spans, bands) = live_layout(&text, self.live.get());
        let blocks = if self.live.get() { fenced_blocks(&text, &spans) } else { Vec::new() };
        let mut boundaries: Vec<_> = spans
            .iter()
            .flat_map(|span| [span.bytes.start, span.bytes.end])
            .chain(blocks.iter().flat_map(|(block, fences)| {
                [block.start, block.end].into_iter().chain(fences.iter().flat_map(|fence| [fence.start, fence.end]))
            }))
            .chain(
                bands
                    .iter()
                    .flat_map(|band| [band.range().start, band.range().end]),
            )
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
        if self.live.get() {
            self.sync_lists(&text, &spans, &offset_at);
        }
        self.sync_hangs((!self.live.get()).then_some(text.as_str()));
        self.sync_syntax(&text, &spans);
        let block_ranges: Vec<_> = blocks.iter().map(|(block, _)| offset_at(block.start)..offset_at(block.end)).collect();
        let fence_ranges: Vec<_> = blocks
            .iter()
            .flat_map(|(_, fences)| fences.iter().map(|fence| offset_at(fence.start)..offset_at(fence.end)))
            .collect();
        self.update_tag(&self.code_block, &block_ranges);
        self.update_tag(&self.code_fence, &fence_ranges);
        self.sync_after(&spans, &offset_at);
        self.sync_title_kinds(&spans, &bands, &offset_at);
        if self.live.get() {
            if let Some(view) = self.view.upgrade().and_downcast::<ReaderView>() {
                let decorations = bands
                    .into_iter()
                    .map(|band| {
                        let (range, kind) = match band {
                            LiveDecoration::Rule(range) => (range, Kind::Rule),
                            LiveDecoration::HeadingRule(range) => (range, Kind::HeadingRule(-1.0)),
                            LiveDecoration::Callout(range, kind) => (
                                range,
                                Kind::Callout(
                                    decorations::callout_color(&kind),
                                    2.0,
                                    // Down over the padding the next line carries.
                                    2.0 - CALLOUT_BELOW as f32,
                                    Some(decorations::callout_icon(&kind)),
                                ),
                            ),
                            LiveDecoration::Bullet(range, depth) => (range, Kind::Bullet(depth)),
                        };
                        Decoration {
                            start: offset_at(range.start),
                            end: offset_at(range.end),
                            kind,
                        }
                    })
                    // The code card, on Read's code surface; the fence lines
                    // are its top and bottom padding.
                    .chain(block_ranges.iter().map(|range| Decoration {
                        start: range.start,
                        end: range.end,
                        kind: Kind::Code(0.0, 0.0),
                    }))
                    .collect();
                view.update_decorations(&self.buffer, decorations);
            }
        }
    }

    /// GTK 4 aborts (`gtk_text_iter_set_visible_line_index`: "byte index
    /// off the end of the line") when a click, hover, drag or drop lands in
    /// the space *below* a line that hides text: it takes the line's whole
    /// byte count, hidden bytes too, as a visible index. Live hides syntax
    /// on most lines, so no line here has 2 px or more below it: a heading's
    /// or a callout's space below is put above the line that follows (the
    /// view's own spacing goes above lines too: `apply_editor_spacing`).
    fn sync_after(&self, spans: &[smd_document::LiveSpan], offset_at: &dyn Fn(usize) -> i32) {
        let base = self.view.upgrade().map_or(0, |view| view.pixels_above_lines());
        let live = self.live.get();
        let set = |tag: &gtk::TextTag, pixels: i32| {
            if !tag.is_pixels_above_lines_set() || tag.pixels_above_lines() != pixels {
                tag.set_pixels_above_lines(pixels);
            }
        };
        for (index, (tag, (_, _, _, below))) in self.after_headings.iter().zip(decorations::HEADINGS).enumerate() {
            set(tag, base + (below * 0.45).round() as i32);
            let ranges = if live {
                self.after_ranges(spans, offset_at, |style| style == LiveStyle::Heading((index + 1) as u8))
            } else {
                Vec::new()
            };
            self.update_tag(tag, &ranges);
        }
        // Properties lines were half the view's spacing above, 2 px below.
        set(&self.properties, base / 2 + 1);
        set(&self.after_callout, base + CALLOUT_BELOW);
        let ranges = self.after_ranges(spans, offset_at, |style| style == LiveStyle::CalloutBottom);
        self.update_tag(&self.after_callout, &ranges);
    }

    /// The first character of the line after each span of `style`.
    fn after_ranges(
        &self,
        spans: &[smd_document::LiveSpan],
        offset_at: &dyn Fn(usize) -> i32,
        style: impl Fn(LiveStyle) -> bool,
    ) -> Vec<Range<i32>> {
        let total = self.buffer.char_count();
        let mut ranges: Vec<Range<i32>> = spans
            .iter()
            .filter(|span| style(span.style))
            .filter_map(|span| {
                let mut iter = self.buffer.iter_at_offset(offset_at(span.bytes.start));
                let next = iter.forward_line().then(|| iter.offset())?;
                (next < total).then_some(next..next + 1)
            })
            .collect();
        ranges.sort_unstable_by_key(|range| range.start);
        ranges.dedup();
        ranges
    }

    /// Read's list layout: 40 px per level. A bullet item hides its `-`
    /// (the view draws Read's disc); a numbered one keeps its number
    /// hanging in the margin, so wrapped lines align with the text.
    fn sync_lists(&self, text: &str, spans: &[smd_document::LiveSpan], offset_at: &dyn Fn(usize) -> i32) {
        let Some(view) = self.view.upgrade() else { return };
        let mut wanted: std::collections::HashMap<(u8, i32), Vec<Range<i32>>> = std::collections::HashMap::new();
        for span in spans {
            let LiveStyle::ListItem(depth, visible) = span.style else { continue };
            let width = if visible == 0 {
                0
            } else {
                let line = text[span.bytes.clone()].trim_start_matches([' ', '\t', '>']);
                let marker: String = line.chars().take(usize::from(visible)).collect();
                view.create_pango_layout(Some(&marker)).pixel_size().0
            };
            wanted
                .entry((depth.min(6), width))
                .or_default()
                .push(offset_at(span.bytes.start)..offset_at(span.bytes.end));
        }
        let mut lists = self.lists.borrow_mut();
        for &(depth, width) in wanted.keys() {
            lists.entry((depth, width)).or_insert_with(|| {
                let tag = gtk::TextTag::builder()
                    .accumulative_margin(true)
                    .left_margin((40 * i32::from(depth) - width).max(0))
                    .indent(-width)
                    .build();
                self.buffer.tag_table().add(&tag);
                tag
            });
        }
        for (key, tag) in lists.iter() {
            let mut ranges = wanted.remove(key).unwrap_or_default();
            ranges.sort_unstable_by_key(|range| range.start);
            self.update_tag(tag, &ranges);
        }
    }

    /// Fenced code coloured by its language, as Read colours it.
    fn sync_syntax(&self, text: &str, spans: &[smd_document::LiveSpan]) {
        let mut wanted: [Vec<Range<i32>>; 7] = Default::default();
        let (mut last_byte, mut last_char) = (0usize, 0i32);
        for (block, fences) in fenced_blocks(text, spans) {
            let Some(opening) = fences.first() else { continue };
            let body_start = (opening.end + 1).min(block.end);
            let body_end = fences.get(1).map_or(block.end, |closing| closing.start);
            if body_start >= body_end || body_end - body_start > 200_000 || body_start < last_byte {
                continue;
            }
            let language = text[opening.clone()]
                .trim_start_matches([' ', '`', '~'])
                .split(|c: char| c.is_whitespace() || c == '{')
                .next()
                .unwrap_or_default();
            last_char += text[last_byte..body_start].chars().count() as i32;
            last_byte = body_start;
            for (from, to, kind) in crate::syntax::spans(language, &text[body_start..body_end]) {
                if let Some(index) = crate::syntax::KINDS.iter().position(|known| *known == kind) {
                    wanted[index].push(last_char + from as i32..last_char + to as i32);
                }
            }
        }
        for (tag, mut ranges) in self.syntax.iter().zip(wanted) {
            ranges.sort_unstable_by_key(|range| range.start);
            self.update_tag(tag, &ranges);
        }
    }

    /// Source's hanging indents: a wrapped line under `- `, `1. `, `> `,
    /// `# ` or `- [ ] ` continues under the text, not under the marker.
    /// `None` (Live) takes them away.
    fn sync_hangs(&self, text: Option<&str>) {
        let Some(view) = self.view.upgrade() else { return };
        let mut wanted: std::collections::HashMap<i32, Vec<Range<i32>>> = std::collections::HashMap::new();
        let mut widths: std::collections::HashMap<&str, i32> = std::collections::HashMap::new();
        let font = crate::source_chrome::source_font();
        let mut offset = 0i32;
        for line in text.unwrap_or_default().split_inclusive('\n') {
            let length = line.chars().count() as i32;
            let prefix = hang_prefix(line);
            if prefix > 0 && prefix < line.trim_end_matches(['\n', '\r']).len() {
                let marker = &line[..prefix];
                let width = *widths
                    .entry(marker)
                    .or_insert_with(|| {
                        let layout = view.create_pango_layout(Some(marker));
                        layout.set_font_description(Some(&font));
                        layout.pixel_size().0
                    });
                if width > 0 {
                    wanted.entry(width).or_default().push(offset..offset + length);
                }
            }
            offset += length;
        }
        let mut hangs = self.hangs.borrow_mut();
        for &width in wanted.keys() {
            hangs.entry(width).or_insert_with(|| {
                // A negative indent keeps the first line at the margin and
                // moves the wrapped ones in by `width`.
                let tag = gtk::TextTag::builder().indent(-width).build();
                self.buffer.tag_table().add(&tag);
                tag
            });
        }
        for (width, tag) in hangs.iter() {
            let mut ranges = wanted.remove(width).unwrap_or_default();
            ranges.sort_unstable_by_key(|range| range.start);
            self.update_tag(tag, &ranges);
        }
    }

    /// Live colours each callout title by its kind (example purple, warning
    /// orange…) as Read does; Source keeps the single syntax colour.
    fn sync_title_kinds(&self, spans: &[smd_document::LiveSpan], bands: &[LiveDecoration], offset_at: &dyn Fn(usize) -> i32) {
        let mut wanted: std::collections::HashMap<String, Vec<Range<i32>>> = std::collections::HashMap::new();
        if self.live.get() {
            for span in spans.iter().filter(|span| span.style == LiveStyle::CalloutTitle) {
                let kind = bands.iter().find_map(|band| match band {
                    LiveDecoration::Callout(range, kind) if range.start <= span.bytes.start && span.bytes.start < range.end.max(range.start + 1) => Some(kind),
                    _ => None,
                });
                if let Some(kind) = kind {
                    wanted.entry(kind.clone()).or_default().push(offset_at(span.bytes.start)..offset_at(span.bytes.end));
                }
            }
        }
        let mut kinds = self.title_kinds.borrow_mut();
        for kind in wanted.keys() {
            kinds.entry(kind.clone()).or_insert_with(|| {
                let tag = gtk::TextTag::builder()
                    .foreground_rgba(&decorations::callout_color(kind))
                    .build();
                self.buffer.tag_table().add(&tag);
                tag
            });
        }
        for (kind, tag) in kinds.iter() {
            let mut ranges = wanted.remove(kind).unwrap_or_default();
            ranges.sort_unstable_by_key(|range| range.start);
            self.update_tag(tag, &ranges);
        }
    }

    fn update_tag(&self, tag: &gtk::TextTag, desired: &[Range<i32>]) {
        sync_tag(&self.buffer, tag, desired);
    }

    fn reveal_line(&self, mut cursor: gtk::TextIter) {
        cursor.set_line_offset(0);
        let mut line_end = cursor;
        line_end.forward_line();
        let old_start = self.buffer.iter_at_mark(&self.line_start);
        let old_end = self.buffer.iter_at_mark(&self.line_end);
        // Text typed into the line has no tags of its own: reapply unless
        // the whole line is still covered (a typed `]]` must show at once).
        let mut covered = old_start;
        if cursor == old_start
            && line_end == old_end
            && old_start.has_tag(&self.reveal)
            && (!covered.forward_to_tag_toggle(Some(&self.reveal)) || covered >= old_end)
        {
            return;
        }
        self.buffer.remove_tag(&self.reveal, &old_start, &old_end);
        self.buffer.move_mark(&self.line_start, &cursor);
        self.buffer.move_mark(&self.line_end, &line_end);
        self.buffer.apply_tag(&self.reveal, &cursor, &line_end);
    }
}

/// A Live code card's text inset from its edges.
const CODE_INSET: i32 = 16;

/// Fenced code blocks (``` or ~~~) among Live's code spans: each block's
/// byte range, and its opening and closing fence lines.
fn fenced_blocks(text: &str, spans: &[smd_document::LiveSpan]) -> Vec<(Range<usize>, Vec<Range<usize>>)> {
    spans
        .iter()
        .filter(|span| span.style == LiveStyle::Code)
        .filter_map(|span| {
            let block = text.get(span.bytes.clone())?;
            let fence = block.trim_start_matches(' ');
            if !(fence.starts_with("```") || fence.starts_with("~~~")) || !block.contains('\n') {
                return None;
            }
            let body = block.trim_end_matches(['\r', '\n']);
            let end = span.bytes.start + body.len();
            let first = body.find('\n').map_or(end, |at| span.bytes.start + at);
            let mut fences = vec![span.bytes.start..first];
            if let Some(at) = body.rfind('\n') {
                let last = body[at + 1..].trim_start_matches(' ');
                if last.starts_with("```") || last.starts_with("~~~") {
                    fences.push(span.bytes.start + at + 1..end);
                }
            }
            Some((span.bytes.start..end, fences))
        })
        .collect()
}

/// A callout's padding below its last line, as Read's.
pub(super) const CALLOUT_BELOW: i32 = 13;

/// The word around `at`, or the one character there if it is not in a word.
fn word_at(at: &gtk::TextIter) -> (gtk::TextIter, gtk::TextIter) {
    let (mut start, mut end) = (*at, *at);
    if at.inside_word() || at.ends_word() {
        if !start.starts_word() {
            start.backward_word_start();
        }
        if !end.ends_word() || end == start {
            end.forward_word_end();
        }
    } else {
        end.forward_char();
    }
    (start, end)
}

/// The whole line of `at`, its newline included.
fn line_at(at: &gtk::TextIter) -> (gtk::TextIter, gtk::TextIter) {
    let mut start = *at;
    start.set_line_offset(0);
    let mut end = start;
    end.forward_line();
    (start, end)
}

/// `text` faded `amount` of the way towards `surface`, but never below
/// `minimum` contrast on it.
fn legible_blend(text: &gtk::gdk::RGBA, surface: &gtk::gdk::RGBA, amount: f32, minimum: f64) -> gtk::gdk::RGBA {
    let rgb = |c: &gtk::gdk::RGBA| [c.red(), c.green(), c.blue()].map(|v| f64::from(v) * 255.0);
    let (fg, bg) = (rgb(text), rgb(surface));
    let mut amount = amount;
    loop {
        let mix = [0, 1, 2].map(|i| fg[i] + (bg[i] - fg[i]) * f64::from(amount));
        if amount <= 0.0 || crate::svg_theme::contrast(mix, bg) >= minimum {
            return gtk::gdk::RGBA::new((mix[0] / 255.0) as f32, (mix[1] / 255.0) as f32, (mix[2] / 255.0) as f32, 1.0);
        }
        amount -= 0.04;
    }
}

/// Make `tag` cover exactly `desired` (sorted, merged character ranges),
/// touching only what differs. GTK re-lays out every line a size-affecting
/// tag is added to or removed from, so restyling the whole buffer for a
/// one-character edit would re-wrap a long note on every keystroke.
pub(super) fn sync_tag(buffer: &gtk::TextBuffer, tag: &gtk::TextTag, desired: &[Range<i32>]) {
    sync_tag_in(buffer, tag, desired, 0..buffer.char_count());
}

/// `sync_tag` within `window` only: ranges outside it are left as they are,
/// and those crossing its edges are treated as clipped to it.
pub(super) fn sync_tag_in(buffer: &gtk::TextBuffer, tag: &gtk::TextTag, desired: &[Range<i32>], window: Range<i32>) {
    let mut iter = buffer.iter_at_offset(window.start);
    let mut current = Vec::new();
    while iter.offset() < window.end {
        if !iter.has_tag(tag) && (!iter.forward_to_tag_toggle(Some(tag)) || iter.offset() >= window.end) {
            break;
        }
        let start = iter.offset();
        if !iter.forward_to_tag_toggle(Some(tag)) {
            iter = buffer.end_iter();
        }
        current.push(start..iter.offset().min(window.end));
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
    let iter_at = |offset| buffer.iter_at_offset(offset);
    buffer.remove_tag(tag, &iter_at(start), &iter_at(end));
    for range in desired {
        buffer
            .apply_tag(tag, &iter_at(range.start), &iter_at(range.end));
    }
}

/// Remove `tag` between `start` and `end` only where it is applied. A bare
/// `remove_tag` over a range invalidates the layout of all of it, even
/// where the tag is absent: over a whole long note that is a full re-wrap.
pub(super) fn clear_tag(buffer: &gtk::TextBuffer, tag: &gtk::TextTag, start: &gtk::TextIter, end: &gtk::TextIter) {
    let mut iter = *start;
    let limit = end.offset();
    while iter.offset() < limit {
        if !iter.has_tag(tag) && (!iter.forward_to_tag_toggle(Some(tag)) || iter.offset() >= limit) {
            return;
        }
        let from = iter;
        if !iter.forward_to_tag_toggle(Some(tag)) || iter.offset() > limit {
            iter = *end;
        }
        buffer.remove_tag(tag, &from, &iter);
    }
}

#[cfg(test)]
mod tag_sync_tests {
    use super::{clear_tag, sync_tag, sync_tag_in};
    use gtk::prelude::*;

    fn ranges(buffer: &gtk::TextBuffer, tag: &gtk::TextTag) -> Vec<std::ops::Range<i32>> {
        let mut iter = buffer.start_iter();
        let mut out = Vec::new();
        while !iter.is_end() {
            if !iter.has_tag(tag) && !iter.forward_to_tag_toggle(Some(tag)) {
                break;
            }
            let start = iter.offset();
            if !iter.forward_to_tag_toggle(Some(tag)) {
                iter = buffer.end_iter();
            }
            out.push(start..iter.offset());
        }
        out
    }

    #[gtk::test]
    fn syncs_and_clears_only_where_needed() {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text("alpha beta gamma delta epsilon zeta");
        let tag = buffer.create_tag(Some("mark"), &[]).unwrap();
        sync_tag(&buffer, &tag, &[0..5, 11..16, 23..30]);
        assert_eq!(ranges(&buffer, &tag), vec![0..5, 11..16, 23..30]);
        // A window keeps what lies outside it.
        sync_tag_in(&buffer, &tag, &[6..10], 6..20);
        assert_eq!(ranges(&buffer, &tag), vec![0..5, 6..10, 23..30]);
        let (start, end) = buffer.bounds();
        clear_tag(&buffer, &tag, &buffer.iter_at_offset(3), &buffer.iter_at_offset(25));
        assert_eq!(ranges(&buffer, &tag), vec![0..3, 25..30]);
        clear_tag(&buffer, &tag, &start, &end);
        assert!(ranges(&buffer, &tag).is_empty());
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::LiveEditor;
    use gtk::prelude::*;

    fn pump(view: &gtk::TextView) {
        let context = gtk::glib::MainContext::default();
        for _ in 0..200 {
            while context.iteration(false) {}
            if view.is_mapped() && view.height() > 100 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        while context.iteration(false) {}
    }

    /// GTK aborts when a pointer lands in the space below a line that hides
    /// text; every point of Live's page must map to an iter.
    #[gtk::test]
    fn every_point_of_a_live_page_hit_tests() {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text(
            "# A heading long enough to wrap onto a second line in a narrow window\n\n\
             Some **bold** text with a [link](https://example.com) and `code`.\n\n\
             > [!note] Title\n> Body of the callout with **bold**.\n\n\
             ## Second heading\nText right under it.\n",
        );
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&buffer));
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_pixels_above_lines(6);
        let window = gtk::Window::new();
        window.set_default_size(360, 600);
        window.set_child(Some(&view));
        window.present();
        let editor = LiveEditor::attach(buffer.clone(), view.upcast_ref());
        editor.set_mode(true, true);
        // The caret's line shows its syntax; put it at the end.
        buffer.place_cursor(&buffer.end_iter());
        pump(view.upcast_ref());
        assert_eq!(view.pixels_below_lines(), 0);
        let rect = view.visible_rect();
        for y in rect.y()..rect.y() + rect.height() {
            for x in (0..rect.width()).step_by(9) {
                let _ = view.iter_at_position(x, y);
            }
        }
        window.destroy();
    }
}

/// The bytes a wrapped Source line hangs under: its indent, quote markers,
/// then a heading's hashes, a list marker and a task box.
pub(super) fn hang_prefix(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut at = 0;
    let spaces = |at: &mut usize| {
        while *at < bytes.len() && matches!(bytes[*at], b' ' | b'\t') {
            *at += 1;
        }
    };
    spaces(&mut at);
    while at < bytes.len() && bytes[at] == b'>' {
        at += 1;
        spaces(&mut at);
    }
    let marker_end = |end: usize| (end < bytes.len() && matches!(bytes[end], b' ' | b'\t')).then_some(end + 1);
    let hashes = bytes[at..].iter().take_while(|&&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        if let Some(end) = marker_end(at + hashes) {
            at = end;
            spaces(&mut at);
            return at;
        }
    }
    let digits = bytes[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    let list = if at < bytes.len() && matches!(bytes[at], b'-' | b'*' | b'+') {
        marker_end(at + 1)
    } else if (1..=9).contains(&digits) && matches!(bytes.get(at + digits), Some(b'.' | b')')) {
        marker_end(at + digits + 1)
    } else {
        None
    };
    if let Some(end) = list {
        at = end;
        spaces(&mut at);
        if bytes.len() >= at + 4 && bytes[at] == b'[' && matches!(bytes[at + 1], b' ' | b'x' | b'X') && bytes[at + 2] == b']' && matches!(bytes[at + 3], b' ' | b'\t') {
            at += 4;
            spaces(&mut at);
        }
    }
    at
}

#[cfg(test)]
mod hang_tests {
    use super::hang_prefix;

    fn marker(line: &str) -> &str {
        &line[..hang_prefix(line)]
    }

    #[test]
    fn wrapped_lines_hang_under_the_text() {
        assert_eq!(marker("- item"), "- ");
        assert_eq!(marker("* item"), "* ");
        assert_eq!(marker("1. item"), "1. ");
        assert_eq!(marker("12) item"), "12) ");
        assert_eq!(marker("> quote"), "> ");
        assert_eq!(marker("> > - deep"), "> > - ");
        assert_eq!(marker("# Title"), "# ");
        assert_eq!(marker("###### Six"), "###### ");
        assert_eq!(marker("- [ ] task"), "- [ ] ");
        assert_eq!(marker("  - [x] done"), "  - [x] ");
        assert_eq!(marker("    continued"), "    ");
    }

    #[test]
    fn plain_text_does_not_hang() {
        assert_eq!(marker("plain text"), "");
        assert_eq!(marker("#hashtag"), "");
        assert_eq!(marker("####### seven"), "");
        assert_eq!(marker("-dash"), "");
        assert_eq!(marker("3.14 is pi"), "");
    }
}


#[cfg(test)]
mod syntax_tests {
    use super::LiveEditor;
    use gtk::prelude::*;

    /// Fenced code is coloured in Source and Live by its language, with
    /// Read's colours; prose and unknown languages are left alone.
    #[gtk::test]
    fn fenced_code_is_coloured_in_both_editors() {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text("def x\n\n```python\ndef area(r):\n    return 2  # two\n```\n\n```text\ndef plain\n```\n");
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&buffer));
        let editor = LiveEditor::attach(buffer.clone(), view.upcast_ref());
        for live in [false, true] {
            editor.set_mode(true, live);
            let at = |offset: i32| {
                let iter = buffer.iter_at_offset(offset);
                crate::syntax::KINDS
                    .iter()
                    .zip(&editor.syntax)
                    .find(|(_, tag)| iter.has_tag(*tag))
                    .map(|(kind, _)| *kind)
            };
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
            let offset = |needle: &str| text[..text.find(needle).unwrap()].chars().count() as i32;
            assert_eq!(at(offset("def area")), Some(crate::syntax::Kind::Keyword), "live {live}");
            assert_eq!(at(offset("area(")), Some(crate::syntax::Kind::Function));
            assert_eq!(at(offset("2  #")), Some(crate::syntax::Kind::Number));
            assert_eq!(at(offset("# two")), Some(crate::syntax::Kind::Comment));
            assert_eq!(at(0), None, "prose is not code");
            assert_eq!(at(offset("def plain")), None, "no grammar for text");
            assert_eq!(at(offset("```python") + 3), None, "the fence line stays as it is");
            editor.set_mode(false, false);
        }
    }
}

#[cfg(test)]
mod click_tests {
    use super::{line_at, word_at};
    use gtk::prelude::*;

    #[gtk::test]
    fn a_double_click_takes_the_word_a_triple_the_line() {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text("Some **bold** words\nnext");
        let text = |(start, end): (gtk::TextIter, gtk::TextIter)| buffer.text(&start, &end, true).to_string();
        assert_eq!(text(word_at(&buffer.iter_at_offset(8))), "bold");
        assert_eq!(text(word_at(&buffer.iter_at_offset(0))), "Some");
        assert_eq!(text(word_at(&buffer.iter_at_offset(4))), "Some", "at a word's end");
        assert_eq!(text(word_at(&buffer.iter_at_offset(5))), "*");
        assert_eq!(text(line_at(&buffer.iter_at_offset(8))), "Some **bold** words\n");
    }
}
