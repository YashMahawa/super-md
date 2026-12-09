//! GTK edits a view buffer containing text and paintables. Its edit signals
//! apply the corresponding operations to the Markdown buffer's native history.
use crate::{
    assets::{Image, Look},
    formula_texture::FormulaTexture,
    live::LiveEditor,
    note,
};
use gtk::{gdk, gio, glib, prelude::*};
use crate::i18n::tr;
use smd_document::{LiveElement, MathSnippet};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

/// Typeset formulas: their kept SVGs (about 11 KB each), parsed trees and
/// rasters. A long maths note (ECE, ~830 formulas) fits, so scrolling back
/// never typesets again; past it, what was seen longest ago goes first.
const BUDGET: u32 = 12 * 1024 * 1024;
const MEDIA_BUDGET: u32 = 16 * 1024 * 1024;
const MAX_BATCH: usize = 24;
const FIND_MARKS: [&str; 2] = ["live-find-start", "live-find-end"];
type Elements = Vec<(Range<i32>, LiveElement)>;

#[derive(Clone)]
struct Media {
    source: Image,
    look: Look,
    title: String,
}

enum PendingMedia {
    Resolved(Media),
    Mermaid(std::sync::Arc<str>, Look),
}

#[derive(Clone)]
struct Visual {
    glyph: FormulaTexture,
    rise: i32,
    media: Option<Media>,
    /// The `Projection::generation` it was last near the viewport in.
    seen: Cell<u64>,
}

impl Visual {
    /// Memory it holds: its bitmap, or its vector's raster, parsed tree and
    /// SVG, plus a diagram's source.
    fn cost(&self) -> usize {
        let source = match self.media.as_ref().map(|media| &media.source) {
            Some(Image::Svg(svg)) => svg.len(),
            _ => 0,
        };
        self.glyph.cost() + source + 256
    }
}

/// Counts for `SUPERMD_DEBUG_MEMORY`: what the cache dropped and what had
/// to be typeset or decoded again because of it.
#[derive(Default)]
struct CacheStats {
    evicted: u64,
    formulas: u64,
    media: u64,
    again: u64,
    /// Hashes of everything decoded so far (only while debugging).
    decoded: HashSet<u64>,
}

struct Placement {
    view: gtk::TextMark,
    start: gtk::TextMark,
    end: gtk::TextMark,
    element: LiveElement,
    table: Option<crate::table::Table>,
    deck: Option<Rc<crate::step_cards::Deck>>,
    /// A display formula's sideways scroller.
    math: Option<gtk::ScrolledWindow>,
}

pub(super) struct Projection {
    view: glib::WeakRef<gtk::TextView>,
    source: gtk::TextBuffer,
    file: gio::File,
    format: note::Format,
    buffer: gtk::TextBuffer,
    styling: Rc<LiveEditor>,
    placements: RefCell<Vec<Placement>>,
    cached: RefCell<HashMap<LiveElement, Option<Visual>>>,
    /// Bumped on every refresh; off-screen entries least recently near
    /// the viewport are evicted first.
    generation: Cell<u64>,
    stats: RefCell<CacheStats>,
    /// Paper the cache was drawn for: it survives mode switches, not themes.
    cached_paper: Cell<Option<gdk::RGBA>>,
    rise_tags: RefCell<HashMap<i32, gtk::TextTag>>,
    display: gtk::TextTag,
    elements: RefCell<Elements>,
    /// `<img width height>` sizes (CSS pixels) of raw-HTML pictures.
    html_sizes: RefCell<HashMap<LiveElement, crate::graphics::PictureSize>>,
    active: Cell<bool>,
    applying: Cell<bool>,
    mirroring: Cell<bool>,
    /// A note change (undo, redo, a change made elsewhere) was carried
    /// into Live's text in place: no rebuild for it.
    followed: Cell<bool>,
    rebuild: Cell<bool>,
    scanning: Cell<bool>,
    source_version: Cell<u64>,
    parsed_version: Cell<Option<u64>>,
    pending: RefCell<Option<glib::SourceId>>,
    worker: RefCell<Option<crate::formula_job::Job>>,
    /// Formula jobs failed in a row, and when to ask again: a failure is never cached.
    failures: Cell<u32>,
    retry_at: Cell<Option<Instant>>,
    loading_media: Cell<bool>,
    palette_version: Cell<u64>,
    defer_reveal: Cell<Option<Instant>>,
    size: Cell<f64>,
    /// The source version the projected text was kept for when Live was
    /// left: coming back to an unchanged note shows it again at once,
    /// instead of a blank page while it is parsed and projected anew.
    kept: Cell<Option<u64>>,
    /// The widgets anchored in the kept text (tables, step decks, formula
    /// scrollers): GTK lets go of them when the text is unmounted, and
    /// they go back on its anchors unchanged, so nothing moves.
    kept_children: RefCell<Vec<(gtk::TextChildAnchor, gtk::Widget)>>,
    /// Where Live was left: the source offset of its top line and the
    /// pixels scrolled into it.
    kept_place: Cell<Option<(i32, i32)>>,
    /// A return to kept Live text is holding its place: refreshes wait,
    /// as one now would project around estimated line positions and take
    /// back the formulas on screen.
    holding: Cell<bool>,
}

impl Projection {
    /// Whether Live is rewriting its text or has a rewrite queued.
    pub(super) fn settling(&self) -> bool {
        self.active.get() && (self.applying.get() || self.pending.borrow().is_some())
    }

    pub(super) fn is_active(&self) -> bool {
        self.active.get()
    }

    pub(super) fn source_buffer(&self) -> &gtk::TextBuffer {
        &self.source
    }

    pub(super) fn find_range(&self) -> Option<Range<i32>> {
        let start = self
            .source
            .iter_at_mark(&self.source.mark(FIND_MARKS[0])?)
            .offset();
        let end = self
            .source
            .iter_at_mark(&self.source.mark(FIND_MARKS[1])?)
            .offset();
        Some(start..end)
    }

    pub(super) fn clear_find(self: &Rc<Self>) {
        let mut changed = false;
        for name in FIND_MARKS {
            if let Some(mark) = self.source.mark(name) {
                self.source.delete_mark(&mark);
                changed = true;
            }
        }
        if changed {
            self.schedule();
        }
    }

    pub(super) fn reveal_find(self: &Rc<Self>, range: Range<i32>) -> Range<i32> {
        self.clear_find();
        for (name, offset, left_gravity) in [
            (FIND_MARKS[0], range.start, false),
            (FIND_MARKS[1], range.end, true),
        ] {
            self.source.create_mark(
                Some(name),
                &self.source.iter_at_offset(offset),
                left_gravity,
            );
        }
        self.applying.set(true);
        let installed = self.placements.take();
        let mut kept = Vec::with_capacity(installed.len());
        for entry in installed {
            let bounds = self.source_bounds(&entry);
            if bounds.start < range.end && range.start < bounds.end {
                self.unproject(entry, bounds);
            } else {
                kept.push(entry);
            }
        }
        self.placements.replace(kept);
        self.restore_selection();
        self.applying.set(false);
        self.schedule();
        self.to_view(range.start)..self.to_view(range.end)
    }

    pub(super) fn new(
        view: &gtk::TextView,
        source: &gtk::TextBuffer,
        file: gio::File,
        format: note::Format,
    ) -> Rc<Self> {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_enable_undo(false);
        let styling = LiveEditor::attach(buffer.clone(), view);
        let display = gtk::TextTag::builder()
            .justification(gtk::Justification::Center)
            .build();
        buffer.tag_table().add(&display);
        let projection = Rc::new(Self {
            view: view.downgrade(),
            source: source.clone(),
            file,
            format,
            buffer,
            styling,
            placements: RefCell::new(Vec::new()),
            cached: RefCell::new(HashMap::new()),
            generation: Cell::new(0),
            stats: RefCell::new(CacheStats::default()),
            rise_tags: RefCell::new(HashMap::new()),
            display,
            elements: RefCell::new(Vec::new()),
            html_sizes: RefCell::new(HashMap::new()),
            active: Cell::new(false),
            applying: Cell::new(false),
            mirroring: Cell::new(false),
            followed: Cell::new(false),
            rebuild: Cell::new(false),
            scanning: Cell::new(false),
            source_version: Cell::new(0),
            parsed_version: Cell::new(None),
            pending: RefCell::new(None),
            worker: RefCell::new(None),
            failures: Cell::new(0),
            retry_at: Cell::new(None),
            loading_media: Cell::new(false),
            palette_version: Cell::new(0),
            cached_paper: Cell::new(None),
            defer_reveal: Cell::new(None),
            kept: Cell::new(None),
            kept_children: RefCell::default(),
            kept_place: Cell::new(None),
            holding: Cell::new(false),
            size: Cell::new(crate::fonts::DEFAULT_SIZE),
        });
        projection.connect(view);
        projection
    }

    fn connect(self: &Rc<Self>, view: &gtk::TextView) {
        let weak = Rc::downgrade(self);
        self.buffer.connect_begin_user_action(move |_| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.can_mirror()) {
                editor.source.begin_user_action();
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_end_user_action(move |_| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.can_mirror()) {
                editor.source.end_user_action();
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_insert_text(move |_, location, text| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.can_mirror()) {
                let mut source = editor
                    .source
                    .iter_at_offset(editor.to_source(location.offset()));
                editor.mirroring.set(true);
                editor.source.insert(&mut source, text);
                editor.mirroring.set(false);
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_delete_range(move |_, start, end| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.can_mirror()) {
                let (first, last) = (start.offset(), end.offset());
                let mut start = editor.source.iter_at_offset(editor.to_source(first));
                let mut end = editor.source.iter_at_offset(editor.to_source(last));
                editor.placements.borrow_mut().retain(|entry| {
                    let position = editor.buffer.iter_at_mark(&entry.view).offset();
                    if (first..last).contains(&position) {
                        editor.delete_marks(entry);
                        false
                    } else {
                        true
                    }
                });
                editor.mirroring.set(true);
                editor.source.delete(&mut start, &mut end);
                editor.mirroring.set(false);
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_mark_set(move |buffer, _, mark| {
            if *mark == buffer.get_insert() || *mark == buffer.selection_bound() {
                if let Some(editor) = weak.upgrade().filter(|editor| editor.can_mirror()) {
                    editor.sync_selection();
                    editor.schedule();
                    // Typewriter scrolling: the caret's line stays mid-view,
                    // after the block it entered has shown its source.
                    if *mark == buffer.get_insert() && crate::source_chrome::typewriter_on() {
                        if let Some(view) = editor.view.upgrade() {
                            let mark = buffer.get_insert();
                            glib::timeout_add_local_once(Duration::from_millis(60), move || {
                                view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.5);
                            });
                        }
                    }
                }
            }
        });
        // Undo, redo and changes made elsewhere reach Live as the same small
        // edits, made before the note's own (its offsets are still those of
        // the text Live shows): only what they touch shows its source,
        // and every other block stays drawn.
        let weak = Rc::downgrade(self);
        self.source.connect_insert_text(move |_, location, text| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.can_follow()) {
                editor.follow_insert(location.offset(), text);
            }
        });
        let weak = Rc::downgrade(self);
        self.source.connect_delete_range(move |_, start, end| {
            if let Some(editor) = weak.upgrade().filter(|editor| editor.can_follow()) {
                editor.follow_delete(start.offset(), end.offset());
            }
        });
        let weak = Rc::downgrade(self);
        self.source.connect_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor
                    .source_version
                    .set(editor.source_version.get().wrapping_add(1));
                let followed = editor.followed.take();
                if editor.active.get() {
                    if !editor.mirroring.get() && !followed {
                        editor.rebuild.set(true);
                    }
                    editor.schedule();
                }
            }
        });
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        key.connect_key_pressed(move |_, key, _, state| {
            if state.contains(gdk::ModifierType::CONTROL_MASK)
                && !state.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK)
                && matches!(key, gdk::Key::z | gdk::Key::Z | gdk::Key::y)
            {
                if let Some(editor) = weak.upgrade().filter(|editor| editor.active.get()) {
                    editor.history(
                        key == gdk::Key::y || state.contains(gdk::ModifierType::SHIFT_MASK),
                    );
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        view.add_controller(key);
        let weak = Rc::downgrade(self);
        view.connect_map(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.schedule();
            }
        });
        if let Some(adjustment) = view.vadjustment() {
            let weak = Rc::downgrade(self);
            adjustment.connect_value_changed(move |_| {
                if let Some(editor) = weak.upgrade().filter(|editor| !editor.applying.get()) {
                    editor.schedule();
                }
            });
        }
    }

    /// The character at `iter` (in the Live view) is part of a link.
    pub(super) fn on_link(&self, iter: &gtk::TextIter) -> bool {
        self.styling.is_link(iter)
    }

    pub(super) fn toggle(self: &Rc<Self>, active: bool, size: f64) {
        if self.active.get() == active {
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if active {
            let paper = Some(crate::appearance::Skin::role("surface"));
            let kept = self.kept.take() == Some(self.source_version.get())
                && self.size.get() == size
                && self.cached_paper.get() == paper
                && self.parsed_version.get() == Some(self.source_version.get());
            if !kept {
                // Drop the stale text before Live is active: emptying it
                // while active would be mirrored into the note itself.
                self.clear();
            }
            self.active.set(true);
            self.size.set(size);
            if kept {
                // The note is as Live left it: mount the projected text
                // with its tables and formulas as they were, so the page
                // never shows blank or raw and its lines keep their heights
                // (the reading place is put back on them).
                // The place to show: the top of Source when it was on
                // screen (it may have scrolled), else where Live was left.
                let place = if view.is_mapped() && view.buffer() == self.source {
                    let viewport = view.visible_rect();
                    let (line, origin) = view.line_at_y(viewport.y());
                    Some((line.offset(), viewport.y() - origin))
                } else {
                    self.kept_place.get()
                };
                self.applying.set(true);
                self.restore_selection();
                self.applying.set(false);
                view.set_buffer(Some(&self.buffer));
                for (anchor, child) in self.kept_children.take() {
                    if !anchor.is_deleted() && child.parent().is_none() {
                        view.add_child_at_anchor(&child, &anchor);
                    }
                }
                flush_displays(&view);
                if self.styling.is_paused() {
                    self.styling.resume();
                } else {
                    self.styling.set_mode(true, true);
                }
                // GTK measures the remounted lines lazily: hold the place
                // every frame until they settle, or the first frames show
                // another part of the note.
                if let (Some((source, offset)), Some(reader)) =
                    (place, view.downcast_ref::<crate::decorations::ReaderView>())
                {
                    reader.jump_keeping(&self.buffer.iter_at_offset(self.to_view(source)), offset);
                    self.holding.set(true);
                }
                // No refresh: the placements fit the place being restored,
                // and one now would project around the scroll position
                // before that (scrolling schedules one).
                crate::memory::mode_shown("kept");
                return;
            }
            if self.styling.is_paused() {
                // Its kept text is gone: style the new text from scratch.
                self.styling.set_mode(false, false);
            }
            if self.cached_paper.replace(paper) != paper {
                self.cached.borrow_mut().clear();
            }
            self.reset_buffer(&view);
            view.set_buffer(Some(&self.buffer));
            flush_displays(&view);
            self.styling.set_mode(true, true);
            // Raw `$…$` source would show for the parse and formula round
            // trip; keep the page blank (its themed paper) until the first
            // projection lands, or briefly at most.
            view.set_opacity(0.0);
            let weak = view.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(400), move || {
                if let Some(view) = weak.upgrade() {
                    if view.opacity() < 1.0 {
                        crate::memory::mode_shown("blank wait ended");
                    }
                    view.set_opacity(1.0);
                }
            });
            self.schedule();
        } else {
            let lap = crate::memory::Laps::start();
            self.sync_selection();
            self.active.set(false);
            self.clear_find();
            lap.mark("find");
            // Text that will be kept keeps its styling too (`keep`).
            if self.rebuild.get() || self.parsed_version.get() != Some(self.source_version.get()) {
                self.styling.set_mode(false, false);
            } else {
                self.styling.pause();
            }
            lap.mark("styling");
            if let Some(timer) = self.pending.take() {
                timer.remove();
            }
            let children = self.anchored_children();
            lap.mark("children");
            self.kept_place.set(Some(self.scroll_anchor(&view)));
            // Off the view while still mounted, so they go back on their
            // anchors whole.
            for (_, child) in &children {
                if child.parent().as_ref() == Some(view.upcast_ref()) {
                    view.remove(child);
                }
            }
            view.set_buffer(Some(&self.source));
            lap.mark("set_buffer");
            // Before `clear` frees the Live text's lines.
            flush_displays(&view);
            view.set_opacity(1.0);
            lap.mark("flush");
            self.keep(children);
            lap.mark("keep");
            lap.report();
        }
    }

    /// Drop rendered formulas and media while Live is hidden; they are
    /// typeset again when it is shown. True if anything was held.
    pub(super) fn release(&self) -> bool {
        if self.active.get() || self.cached.borrow().is_empty() && self.kept.get().is_none() {
            return false;
        }
        if self.kept.get().is_some() {
            self.clear();
        }
        self.cached.borrow_mut().clear();
        true
    }

    pub(super) fn appearance(self: &Rc<Self>, size: f64) {
        self.size.set(size);
        self.cached.borrow_mut().clear();
        if !self.active.get() && self.kept.get().is_some() {
            self.clear();
        }
        if self.active.get() {
            self.palette_version
                .set(self.palette_version.get().wrapping_add(1));
            self.styling.colour();
            if let Some(view) = self.view.upgrade() {
                self.reset_buffer(&view);
            }
            self.schedule();
        }
    }

    pub(super) fn history(self: &Rc<Self>, redo: bool) {
        if self.active.get() {
            self.sync_selection();
        }
        if redo {
            self.source.redo();
        } else {
            self.source.undo();
        }
        if self.active.get() && self.rebuild.get() {
            if let Some(view) = self.view.upgrade() {
                self.reset_buffer(&view);
            }
        } else if self.active.get() {
            let applying = self.applying.replace(true);
            self.restore_selection();
            self.applying.set(applying);
        }
    }

    /// Whether a note change not typed in Live can be carried into it.
    fn can_follow(&self) -> bool {
        self.active.get() && !self.mirroring.get() && !self.applying.get() && !self.rebuild.get()
    }

    /// Show the source of every projected block that the note's change
    /// over `first..last` touches (`first == last`: an insertion there,
    /// which touches a block only strictly inside it).
    fn unproject_touched(&self, first: i32, last: i32) {
        let installed = self.placements.take();
        let mut kept = Vec::with_capacity(installed.len());
        for entry in installed {
            let bounds = self.source_bounds(&entry);
            let touched = if first == last {
                bounds.start < first && first < bounds.end
            } else {
                bounds.start < last && first < bounds.end
            };
            if touched {
                self.unproject(entry, bounds);
            } else {
                kept.push(entry);
            }
        }
        self.placements.replace(kept);
    }

    fn follow_insert(&self, offset: i32, text: &str) {
        let applying = self.applying.replace(true);
        self.unproject_touched(offset, offset);
        let mut at = self.buffer.iter_at_offset(self.to_view(offset));
        self.buffer.insert(&mut at, text);
        self.applying.set(applying);
        self.followed.set(true);
    }

    fn follow_delete(&self, first: i32, last: i32) {
        let applying = self.applying.replace(true);
        self.unproject_touched(first, last);
        let mut start = self.buffer.iter_at_offset(self.to_view(first));
        let mut end = self.buffer.iter_at_offset(self.to_view(last));
        self.buffer.delete(&mut start, &mut end);
        self.applying.set(applying);
        self.followed.set(true);
    }

    pub(super) fn text_at(&self, first: i32, last: i32) -> Option<glib::GString> {
        self.active.get().then(|| {
            self.source.text(
                &self.source.iter_at_offset(self.to_source(first)),
                &self.source.iter_at_offset(self.to_source(last)),
                true,
            )
        })
    }

    fn can_mirror(&self) -> bool {
        self.active.get() && !self.applying.get() && !self.rebuild.get()
    }

    pub(super) fn to_view(&self, source: i32) -> i32 {
        let max_view = self.buffer.char_count();
        let mut shift = 0;
        for entry in self.placements.borrow().iter() {
            let start = self.source.iter_at_mark(&entry.start).offset();
            if source <= start {
                break;
            }
            let position = self.buffer.iter_at_mark(&entry.view).offset();
            let end = self.source.iter_at_mark(&entry.end).offset();
            if source < end {
                return position.clamp(0, max_view);
            }
            shift = end - position - 1;
        }
        (source - shift).clamp(0, max_view)
    }

    /// Whether `buffer` is this projection's view (the editor is in Live).
    pub(super) fn shows(&self, buffer: &gtk::TextBuffer) -> bool {
        &self.buffer == buffer
    }

    pub(super) fn to_source(&self, position: i32) -> i32 {
        let max_source = self.source.char_count();
        let mut shift = 0;
        for entry in self.placements.borrow().iter() {
            let start = self.buffer.iter_at_mark(&entry.view).offset();
            if position <= start {
                break;
            }
            shift = self.source.iter_at_mark(&entry.end).offset() - start - 1;
        }
        (position + shift).clamp(0, max_source)
    }

    fn sync_selection(&self) {
        let cursor = self.to_source(self.buffer.cursor_position());
        let bound = self.to_source(
            self.buffer
                .iter_at_mark(&self.buffer.selection_bound())
                .offset(),
        );
        self.source.select_range(
            &self.source.iter_at_offset(cursor),
            &self.source.iter_at_offset(bound),
        );
    }

    fn reset_buffer(&self, view: &gtk::TextView) {
        // For edits that originated in Source (including undo), the source mark
        // already reflects the actual insertion point.
        let mounted = view.buffer() == self.buffer;
        let scroll = mounted.then(|| self.scroll_anchor(view));
        self.applying.set(true);
        self.delete_all_placements();
        let (start, end) = self.source.bounds();
        self.buffer.set_text(&self.source.text(&start, &end, true));
        self.restore_selection();
        self.rebuild.set(false);
        self.applying.set(false);
        if let Some(anchor) = scroll {
            self.restore_anchor(view, anchor);
        }
    }

    fn restore_selection(&self) {
        let cursor = self.to_view(self.source.cursor_position());
        let bound = self.to_view(
            self.source
                .iter_at_mark(&self.source.selection_bound())
                .offset(),
        );
        self.buffer.select_range(
            &self.buffer.iter_at_offset(cursor),
            &self.buffer.iter_at_offset(bound),
        );
    }

    fn delete_marks(&self, entry: &Placement) {
        self.buffer.delete_mark(&entry.view);
        self.source.delete_mark(&entry.start);
        self.source.delete_mark(&entry.end);
    }

    fn delete_all_placements(&self) {
        for entry in self.placements.take() {
            self.delete_marks(&entry);
        }
    }

    /// The widgets anchored in the Live text, with their anchors.
    fn anchored_children(&self) -> Vec<(gtk::TextChildAnchor, gtk::Widget)> {
        let (start, end) = self.buffer.bounds();
        // `slice`, not `text`: only it keeps the anchors' U+FFFC.
        let text = self.buffer.slice(&start, &end, true);
        let mut children = Vec::new();
        for (offset, _) in text.chars().enumerate().filter(|(_, c)| *c == '\u{FFFC}') {
            if let Some(anchor) = self.buffer.iter_at_offset(offset as i32).child_anchor() {
                for child in anchor.widgets() {
                    children.push((anchor.clone(), child));
                }
            }
        }
        children
    }

    /// Keep the projected text for a return to Live (`kept`).
    fn keep(&self, children: Vec<(gtk::TextChildAnchor, gtk::Widget)>) {
        if self.rebuild.get() || self.parsed_version.get() != Some(self.source_version.get()) {
            self.clear();
            return;
        }
        self.kept_children.replace(children);
        self.kept.set(Some(self.source_version.get()));
    }

    fn clear(&self) {
        self.kept.set(None);
        self.kept_children.take();
        // Never mirrored into the note: this only drops Live's copy.
        let applying = self.applying.replace(true);
        self.delete_all_placements();
        self.buffer.set_text("");
        self.applying.set(applying);
        self.elements.borrow_mut().clear();
        self.parsed_version.set(None);
        self.palette_version
            .set(self.palette_version.get().wrapping_add(1));
        self.defer_reveal.set(None);
    }

    fn schedule(self: &Rc<Self>) {
        if !self.active.get() || self.pending.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.pending.replace(Some(glib::timeout_add_local_once(
            Duration::from_millis(45),
            move || {
                if let Some(editor) = weak.upgrade() {
                    editor.pending.take();
                    editor.refresh();
                }
            },
        )));
    }

    fn refresh(self: &Rc<Self>) {
        if self.holding.get() {
            let held = self
                .view
                .upgrade()
                .and_downcast::<crate::decorations::ReaderView>()
                .is_some_and(|reader| reader.jump_held());
            if held && self.active.get() {
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(Duration::from_millis(60), move || {
                    if let Some(editor) = weak.upgrade() {
                        editor.schedule();
                    }
                });
                return;
            }
            self.holding.set(false);
        }
        let Some(view) = self
            .view
            .upgrade()
            .filter(|view| {
                view.is_mapped()
                    && view.width() > 0
                    && view.height() > 0
                    && self.active.get()
            })
        else {
            // Shown but not sized yet (a zoomed page is allocated a frame
            // later): try again, or Live stays raw until the next edit.
            if self.view.upgrade().is_some_and(|view| view.is_mapped()) {
                self.schedule();
            }
            return;
        };
        if self.rebuild.get() {
            self.reset_buffer(&view);
        }
        if self.parsed_version.get() != Some(self.source_version.get()) {
            self.parse();
            return;
        }
        let viewport = view.visible_rect();
        let offset = |y| self.to_source(view.line_at_y(y).0.offset());
        let nearby = offset((viewport.y() - viewport.height()).max(0))
            ..=offset(viewport.y() + 2 * viewport.height()).saturating_add(512);
        let active = if self.buffer.has_selection() {
            None
        } else {
            let mut line = self.source.iter_at_offset(self.source.cursor_position());
            line.set_line_offset(0);
            let start = line.offset();
            line.forward_line();
            Some(start..line.offset())
        };
        let intersects_active = |range: &Range<i32>| {
            active
                .as_ref()
                .is_some_and(|line| line.start < range.end && range.start < line.end)
        };
        let found = self.find_range();
        let defer_media = self
            .defer_reveal
            .get()
            .is_some_and(|time| time > Instant::now());
        let elements = self.elements.borrow();
        let first = elements.partition_point(|(range, _)| range.end <= *nearby.start());
        let nearby_elements = elements[first..]
            .iter()
            .take_while(|(range, _)| range.start <= *nearby.end());
        let desired: HashMap<_, _> = nearby_elements
            .clone()
            .filter(|(range, element)| {
                !found
                    .as_ref()
                    .is_some_and(|hit| hit.start < range.end && range.start < hit.end)
                    && (!intersects_active(range)
                        || defer_media
                            && matches!(
                                element,
                                LiveElement::Diagram { .. } | LiveElement::Visual { .. } | LiveElement::Image { .. }
                            ))
            })
            .map(|(range, element)| (range.start, (range, element)))
            .collect();

        self.applying.set(true);
        let mut changed = false;
        let installed = self.placements.take();
        let mut live = Vec::with_capacity(installed.len());
        let mut occupied = HashSet::new();
        for entry in installed {
            let bounds = self.source_bounds(&entry);
            if desired
                .get(&bounds.start)
                .is_some_and(|(range, element)| **range == bounds && **element == entry.element)
            {
                occupied.insert(bounds.start);
                live.push(entry);
            } else {
                self.unproject(entry, bounds);
                changed = true;
            }
        }
        self.placements.replace(live);
        let mut formulas = Vec::new();
        let mut media = Vec::new();
        let mut known = HashSet::new();
        let mut order: Vec<_> = desired.into_values().collect();
        order.sort_unstable_by_key(|(range, _)| range.start);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let nearby_keys: HashSet<_> = nearby_elements.map(|(_, element)| element).collect();
        {
            let cached = self.cached.borrow();
            for key in &nearby_keys {
                if let Some(Some(visual)) = cached.get(*key) {
                    visual.seen.set(generation);
                }
            }
        }
        self.evict(&nearby_keys);
        for (range, element) in order {
            if occupied.contains(&range.start) {
                continue;
            }
            if let LiveElement::Steps(source) = element {
                self.project_steps(&view, range, element, source);
                changed = true;
                continue;
            }
            if let LiveElement::Table(rows) = element {
                self.project_table(
                    &view,
                    range,
                    element,
                    crate::table::Model::from_blocks(rows),
                );
                changed = true;
                continue;
            }
            match self.cached.borrow().get(element) {
                Some(Some(visual)) => {
                    self.project(range, element, visual);
                    changed = true;
                }
                Some(None) => {}
                None if known.insert(element) => match element {
                    LiveElement::Formula(formula) if formulas.len() < MAX_BATCH => {
                        formulas.push(formula.clone())
                    }
                    LiveElement::Formula(_) => {}
                    _ if media.len() < 2 => media.push(element.clone()),
                    _ => {}
                },
                None => {}
            }
        }
        drop(elements);
        if changed {
            self.restore_selection();
        }
        self.applying.set(false);
        if changed {
            view.downcast_ref::<crate::decorations::ReaderView>()
                .unwrap()
                .keep_jump_visible();
        }
        if formulas.is_empty() && media.is_empty() {
            if view.opacity() < 1.0 {
                crate::memory::mode_shown("projected");
            }
            view.set_opacity(1.0);
        }
        self.request(formulas);
        self.request_media(&view, media);
    }

    fn parse(self: &Rc<Self>) {
        if self.scanning.replace(true) {
            return;
        }
        let (start, end) = self.source.bounds();
        let text = self.source.text(&start, &end, true).to_string();
        let version = self.source_version.get();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // Raw-HTML `<img>` pictures show too (a README's logo).
            let elements = gio::spawn_blocking(move || {
                let elements = smd_document::live_elements_html(&text);
                let sizes = html_picture_sizes(&text, &elements);
                (elements, sizes)
            })
            .await;
            if let Some(editor) = weak.upgrade() {
                editor.scanning.set(false);
                if editor.active.get() && editor.source_version.get() == version {
                    let (elements, sizes) = elements.unwrap_or_default();
                    editor.html_sizes.replace(sizes);
                    editor.elements.replace(elements);
                    editor.parsed_version.set(Some(version));
                }
                editor.schedule();
            }
        });
    }

    fn request(self: &Rc<Self>, batch: Vec<MathSnippet>) {
        if batch.is_empty() || self.worker.borrow().is_some() {
            return;
        }
        let Some(engine) = crate::engine_path() else {
            return;
        };
        if let Some(wait) = self
            .retry_at
            .get()
            .map(|at| at.saturating_duration_since(Instant::now()))
            .filter(|wait| !wait.is_zero())
        {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(wait, move || {
                if let Some(editor) = weak.upgrade() {
                    editor.schedule();
                }
            });
            return;
        }
        let Some(owner) = self.view.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let keys = batch.clone();
        let process = crate::formula_job::start(&engine, &batch, &owner, move |result| {
            let Some(editor) = weak.upgrade() else { return };
            editor.worker.take();
            let Some(images) = result else {
                // Left uncached, so the formulas are asked for again.
                let failures = editor.failures.get() + 1;
                editor.failures.set(failures);
                editor
                    .retry_at
                    .set(Some(Instant::now() + crate::formula_job::backoff(failures)));
                editor.schedule();
                return;
            };
            editor.failures.set(0);
            editor.retry_at.set(None);
            let Some(view) = editor.view.upgrade().filter(|_| editor.active.get()) else {
                return;
            };
            let mut budget = BUDGET.saturating_sub(editor.bytes(false));
            let mut cached = editor.cached.borrow_mut();
            let mut paintables = crate::graphics::formula_paintables(
                &images,
                &view.color(),
                editor.size.get() / crate::fonts::DEFAULT_SIZE,
                f64::from(view.scale_factor().clamp(2, 4)),
                &mut budget,
                true,
            )
            .into_iter();
            for key in keys {
                let value = paintables.next().flatten().map(|(glyph, rise)| Visual {
                    glyph,
                    rise,
                    media: None,
                    seen: Cell::new(editor.generation.get()),
                });
                let element = LiveElement::Formula(key);
                editor.note_decoded(&element, false);
                cached.insert(element, value);
            }
            drop(cached);
            editor.report();
            editor.schedule();
        });
        self.worker.replace(Some(process));
    }

    fn bytes(&self, media: bool) -> u32 {
        self.cached
            .borrow()
            .values()
            .filter_map(Option::as_ref)
            .filter(|visual| visual.media.is_some() == media)
            .map(Visual::cost)
            .sum::<usize>()
            .min(u32::MAX as usize) as u32
    }

    /// Bring formulas and media each under their budget by dropping the
    /// entries away from the viewport that were near it longest ago; what
    /// was seen recently stays, so scrolling back does not decode again.
    fn evict(&self, nearby: &HashSet<&LiveElement>) {
        let mut evicted = 0;
        for (media, budget) in [(false, BUDGET), (true, MEDIA_BUDGET)] {
            let budget = budget as usize;
            let mut cached = self.cached.borrow_mut();
            let mut total = 0;
            for visual in cached.values().filter_map(Option::as_ref) {
                if visual.media.is_some() == media {
                    total += visual.cost();
                }
            }
            if total <= budget {
                continue;
            }
            let mut oldest: Vec<(u64, LiveElement)> = cached
                .iter()
                .filter(|(key, _)| !nearby.contains(key))
                .filter_map(|(key, visual)| Some((key, visual.as_ref()?)))
                .filter(|(_, visual)| visual.media.is_some() == media)
                .map(|(key, visual)| (visual.seen.get(), key.clone()))
                .collect();
            oldest.sort_unstable_by_key(|(seen, _)| *seen);
            // First what can come back without typesetting or decoding
            // again: rasters and parsed trees (kept SVGs re-parse).
            for (_, key) in &oldest {
                if total <= budget {
                    break;
                }
                if let Some(Some(visual)) = cached.get(key) {
                    total = total.saturating_sub(visual.glyph.release());
                }
            }
            // Then whole entries, oldest first.
            for (_, key) in oldest {
                if total <= budget {
                    break;
                }
                if let Some(Some(visual)) = cached.remove(&key) {
                    total = total.saturating_sub(visual.cost());
                }
                evicted += 1;
            }
        }
        if evicted > 0 {
            self.stats.borrow_mut().evicted += evicted;
            self.report();
        }
    }

    /// Count a typeset formula or decoded picture (`SUPERMD_DEBUG_MEMORY`).
    fn note_decoded(&self, element: &LiveElement, media: bool) {
        if !crate::memory::debugging() {
            return;
        }
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        element.hash(&mut hasher);
        let mut stats = self.stats.borrow_mut();
        if media {
            stats.media += 1;
        } else {
            stats.formulas += 1;
        }
        if !stats.decoded.insert(hasher.finish()) {
            stats.again += 1;
        }
    }

    fn report(&self) {
        if !crate::memory::debugging() {
            return;
        }
        let stats = self.stats.borrow();
        eprintln!(
            "live-cache: entries {} formulas {} KB media {} KB | evicted {} decoded {} formulas {} media, {} again",
            self.cached.borrow().len(),
            self.bytes(false) / 1024,
            self.bytes(true) / 1024,
            stats.evicted,
            stats.formulas,
            stats.media,
            stats.again,
        );
    }

    fn request_media(self: &Rc<Self>, view: &gtk::TextView, batch: Vec<LiveElement>) {
        if batch.is_empty() || self.loading_media.replace(true) {
            return;
        }
        let mut budget = MEDIA_BUDGET.saturating_sub(self.bytes(true));
        let width =
            f64::from((view.width() - view.left_margin() - view.right_margin()).clamp(100, 1700));
        let make_media = |source: Image, title| {
            let look = crate::appearance::Skin::media_look(source.is_vector());
            PendingMedia::Resolved(Media {
                source,
                look,
                title,
            })
        };
        let input: Vec<_> = batch
            .into_iter()
            .map(|element| {
                let source = match &element {
                    LiveElement::Diagram {
                        source,
                        mermaid: false,
                    } => Some(make_media(Image::Svg(source.clone()), tr("SVG diagram").into())),
                    LiveElement::Diagram {
                        source,
                        mermaid: true,
                    } => Some(PendingMedia::Mermaid(
                        source.clone(),
                        crate::appearance::Skin::media_look(true),
                    )),
                    LiveElement::Image { target, title, .. } => {
                        Image::resolve_titled(&self.file, &self.format, target, title).map(|source| {
                            make_media(
                                source,
                                if title.is_empty() {
                                    tr("Image").into()
                                } else {
                                    title.to_string()
                                },
                            )
                        })
                    }
                    LiveElement::Visual { kind, source } => smd_document::render_visual_block_with(
                        kind,
                        source,
                        &crate::appearance::Skin::visual_palette(),
                    )
                    .ok()
                    .map(|svg| {
                        let (look, _) = crate::appearance::Skin::media_look(true).mermaid();
                        PendingMedia::Resolved(Media {
                            source: Image::Svg(svg.into()),
                            look,
                            title: if kind.as_ref() == "smd-chart" { tr("Chart") } else { tr("Diagram") }.into(),
                        })
                    }),
                    LiveElement::Formula(_) | LiveElement::Table(_) | LiveElement::Steps(_) => None,
                };
                (element, source)
            })
            .collect();
        let version = self.palette_version.get();
        let font_scale = self.size.get() / crate::fonts::DEFAULT_SIZE;
        let sizes: HashMap<_, _> = {
            let known = self.html_sizes.borrow();
            input.iter().filter_map(|(element, _)| known.get(element).map(|size| (element.clone(), *size))).collect()
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let output = gio::spawn_blocking(move || {
                input
                    .into_iter()
                    .map(|(element, source)| {
                        let sized = sizes.get(&element).copied();
                        let result = source.and_then(|source| {
                            let media = match source {
                                PendingMedia::Resolved(media) => media,
                                PendingMedia::Mermaid(source, look) => {
                                    let (look, palette) = look.mermaid();
                                    Media {
                                    source: Image::Svg(
                                        smd_document::mermaid::render_with(&source, &palette)?.into(),
                                    ),
                                    look,
                                    title: tr("Mermaid diagram").into(),
                                }}
                            };
                            let (width, height) = if matches!(media.source, Image::YouTube { .. }) {
                                // A card keeps a video's usual size.
                                (width.min(if element.display() { 560.0 } else { 260.0 }), 360.0)
                            } else if element.display() {
                                (width, 950.0)
                            } else {
                                (width.min(260.0), 150.0)
                            };
                            // `<img width height>`: that size at the reading
                            // scale, as in Read (the aspect comes from the file).
                            let wanted = |aspect: f64| {
                                let (w, h) = sized?;
                                let css = match (w, h) {
                                    (Some(w), _) => f64::from(w),
                                    (None, Some(h)) if aspect > 0.0 => f64::from(h) * aspect,
                                    _ => return None,
                                };
                                Some((css * font_scale).clamp(8.0, width))
                            };
                            if let Some(tree) = media.source.vector_tree(media.look) {
                                // Vector diagrams: fit the box, drawn as GSK paths.
                                let size = tree.size();
                                if let Some(wanted) = wanted(f64::from(size.width()) / f64::from(size.height())) {
                                    let logical = (wanted, wanted * f64::from(size.height()) / f64::from(size.width()));
                                    return Some((LiveRender::Vector(tree, logical), media));
                                }
                                // As in Read: a small diagram never grows past its
                                // text scale, so its labels don't dwarf the note's.
                                let mut cap = (f64::from(size.width()) * 1.25 * font_scale).max(100.0);
                                if size.width() < size.height() {
                                    cap = cap.min(f64::from(size.width()).max(100.0));
                                }
                                let width = if element.display() { width.min(cap) } else { width };
                                let fit = (width / f64::from(size.width())).min(height / f64::from(size.height()));
                                let logical = (f64::from(size.width()) * fit, f64::from(size.height()) * fit);
                                return Some((LiveRender::Vector(tree, logical), media));
                            }
                            // A bitmap fits the box its width or height asks for.
                            let (width, height) = match sized {
                                Some((Some(w), _)) => ((f64::from(w) * font_scale).clamp(8.0, width), height),
                                Some((None, Some(h))) => (width, (f64::from(h) * font_scale).clamp(8.0, height)),
                                _ => (width, height),
                            };
                            let texture = media.source.themed(width, height, budget, media.look)?;
                            budget = budget.saturating_sub(
                                texture.width() as u32 * texture.height() as u32 * 4,
                            );
                            Some((LiveRender::Raster(texture), media))
                        });
                        (element, result)
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            if let Some(editor) = weak.upgrade() {
                editor.loading_media.set(false);
                if editor.active.get() && editor.palette_version.get() == version {
                    let mut cached = editor.cached.borrow_mut();
                    for (element, media) in output.unwrap_or_default() {
                        let visual = media.map(|(rendered, media)| Visual {
                            glyph: {
                                let glyph = match rendered {
                                    LiveRender::Raster(texture) => {
                                        let picture = FormulaTexture::picture(texture);
                                        if media.source.is_gif() {
                                            picture.animate(media.source.clone());
                                        }
                                        picture
                                    }
                                    LiveRender::Vector(tree, (width, height)) => FormulaTexture::vector(
                                        crate::formula_texture::VectorTexture::new(std::rc::Rc::new(tree), width, height),
                                    ),
                                };
                                glyph.set_framed(true);
                                glyph
                            },
                            rise: 0,
                            media: Some(media),
                            seen: Cell::new(editor.generation.get()),
                        });
                        editor.note_decoded(&element, true);
                        cached.insert(element, visual);
                    }
                    drop(cached);
                    editor.report();
                }
                editor.schedule();
            }
        });
    }

    /// The picture drawn by `target`: its source and look, for copying.
    pub(super) fn media_for(&self, target: &gdk::Paintable) -> Option<(Image, Look)> {
        let cached = self.cached.borrow();
        cached
            .values()
            .filter_map(Option::as_ref)
            .filter(|visual| visual.glyph.upcast_ref::<gdk::Paintable>() == target)
            .find_map(|visual| visual.media.as_ref().map(|media| (media.source.clone(), media.look)))
    }

    pub(super) fn click_media(
        self: &Rc<Self>,
        root: &gtk::Overlay,
        presses: i32,
        x: f64,
        y: f64,
    ) -> bool {
        let Some(view) = self.view.upgrade().filter(|_| self.active.get()) else {
            return false;
        };
        let Some(iter) = crate::links::iter_at(&view, x, y) else {
            return false;
        };
        let Some(target) = iter.paintable() else {
            return false;
        };
        let cached = self.cached.borrow();
        let Some(visual) = cached.values().filter_map(Option::as_ref).find(|visual| {
            visual.media.is_some() && visual.glyph.upcast_ref::<gdk::Paintable>() == &target
        }) else {
            return false;
        };
        // One click opens the viewer, as in Qt and in Read mode; the press
        // is claimed so the caret (and the image's source) stays put. The
        // keyboard still walks into the image to edit its Markdown.
        if presses == 1 {
            if let Some(media) = visual.media.as_ref() {
                let image: gdk::Paintable = match visual.glyph.bitmap() {
                    Some(bitmap) => bitmap.upcast(),
                    None => visual.glyph.clone().upcast(),
                };
                crate::diagram_viewer::present(
                    root,
                    image,
                    media.source.clone(),
                    media.look,
                    &media.title,
                    None,
                );
                return true;
            }
        }
        false
    }

    fn project(&self, source: &Range<i32>, element: &LiveElement, visual: &Visual) {
        // Inline maths takes the colour of the text around it (a heading,
        // a callout title, a coloured span).
        let base = self.view.upgrade().map_or(gdk::RGBA::BLACK, |view| view.color());
        let ink = crate::formula_texture::ink_at(&self.buffer.iter_at_offset(self.to_view(source.start)), base);
        let tinted = (!element.display()).then(|| visual.glyph.tinted(&ink, &base)).flatten();
        // A display formula sits in its own sideways scroller, so one
        // wider than the column is never clipped (as in Read).
        let view = self.view.upgrade();
        let slot: Rc<RefCell<Option<gtk::TextChildAnchor>>> = Rc::default();
        let scroller = view
            .as_ref()
            .filter(|_| element.display() && matches!(element, LiveElement::Formula(_)))
            .map(|view| {
                let scroller = display_scroller(view, &self.buffer, &visual.glyph, &slot);
                if let LiveElement::Formula(snippet) = element {
                    let source = crate::math_wrap::Source::new(
                        snippet.tex.clone(),
                        view.color(),
                        self.size.get() / crate::fonts::DEFAULT_SIZE,
                        visual.glyph.clone().upcast(),
                    );
                    crate::math_wrap::attach(&scroller, source);
                    crate::decorations::fit_display_formula(&scroller, view.width() - view.left_margin() - view.right_margin());
                }
                scroller
            });
        let mark = self.replace_range(source, element, |start| {
            let position = start.offset();
            match (&scroller, &view) {
                (Some(scroller), Some(view)) => {
                    let anchor = self.buffer.create_child_anchor(start);
                    view.add_child_at_anchor(scroller, &anchor);
                    slot.replace(Some(anchor));
                }
                _ => self.buffer.insert_paintable(start, tinted.as_ref().unwrap_or(&visual.glyph)),
            }
            let left = self.buffer.iter_at_offset(position);
            if element.display() {
                self.buffer.apply_tag(&self.display, &left, start);
            } else {
                let mut tags = self.rise_tags.borrow_mut();
                let tag = tags.entry(visual.rise).or_insert_with(|| {
                    let tag = gtk::TextTag::builder().rise(visual.rise).build();
                    self.buffer.tag_table().add(&tag);
                    tag
                });
                self.buffer.apply_tag(tag, &left, start);
            }
            None
        });
        if scroller.is_some() {
            if let Some(entry) = self.placements.borrow_mut().iter_mut().find(|entry| entry.start == mark) {
                entry.math = scroller;
            }
        }
    }

    fn project_table(
        self: &Rc<Self>,
        view: &gtk::TextView,
        source: &Range<i32>,
        element: &LiveElement,
        mut model: crate::table::Model,
    ) {
        // Copy gives the table's Markdown exactly as written.
        let (from, to) = (self.source.iter_at_offset(source.start), self.source.iter_at_offset(source.end));
        model.set_source(self.source.text(&from, &to, true).trim_end_matches(['\r', '\n']).to_owned());
        let table = model.mount(view, self.size.get());
        table.resize(view.width() - view.left_margin() - view.right_margin());
        let widget = gtk::Overlay::new();
        widget.add_css_class("live-table");
        widget.set_child(Some(&table.frame));
        // Beside Copy in the table's tools: a pencil puts the caret into
        // the table's source.
        let edit = crate::chrome::action_button("smd-edit-note-symbolic", tr("Edit table Markdown"));
        edit.add_css_class("media-copy");
        edit.set_focus_on_click(false);
        edit.set_cursor_from_name(Some("pointer"));
        table.tools.append(&edit);
        let mark = self.replace_range(source, element, |start| {
            let anchor = self.buffer.create_child_anchor(start);
            view.add_child_at_anchor(&widget, &anchor);
            Some(table)
        });
        let weak = Rc::downgrade(self);
        let mark = mark.downgrade();
        let content = view.downgrade();
        let open = Rc::new(move || {
            if let (Some(editor), Some(view), Some(mark)) =
                (weak.upgrade(), content.upgrade(), mark.upgrade())
            {
                if mark.is_deleted() {
                    return;
                }
                let offset = editor.source.iter_at_mark(&mark).offset();
                editor
                    .buffer
                    .place_cursor(&editor.buffer.iter_at_offset(editor.to_view(offset)));
                editor.refresh();
                view.grab_focus();
                let mut iter = editor.buffer.iter_at_offset(editor.to_view(offset));
                view.scroll_to_iter(&mut iter, 0.12, false, 0.0, 0.0);
            }
        });
        let edit_source = open.clone();
        edit.connect_clicked(move |_| edit_source());
        let edit_source = open.clone();
        crate::table::own_clicks(&edit, move || edit_source());
        // The table is a widget, not text: a click on it (or on its tools)
        // stays in it, so the caret never lands in the table and its
        // source never flashes up. A double click edits, as the pencil.
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.connect_pressed(move |gesture, presses, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if presses == 2 && gesture.current_button() == gtk::gdk::BUTTON_PRIMARY {
                open();
            }
        });
        widget.add_controller(click);
    }

    /// Re-fit display formulas to the room the zoom gives them.
    pub(super) fn refit_math(&self) {
        let Some(view) = self.view.upgrade() else { return };
        let width = view.width() - view.left_margin() - view.right_margin();
        for placement in self.placements.borrow().iter() {
            if let Some(math) = &placement.math {
                crate::decorations::fit_display_formula(math, width);
            }
        }
    }

    pub(super) fn resize_tables(&self, width: i32) {
        for placement in self.placements.borrow().iter() {
            if let Some(table) = &placement.table {
                table.resize(width);
            }
            if let Some(deck) = &placement.deck {
                deck.resize(width);
            }
            if let Some(math) = &placement.math {
                crate::decorations::fit_display_formula(math, width);
            }
        }
    }

    /// A step deck in Live: the slide card while the caret is elsewhere,
    /// with a button that puts the caret into its source.
    fn project_steps(self: &Rc<Self>, view: &gtk::TextView, source: &Range<i32>, element: &LiveElement, text: &str) {
        let context = crate::step_cards::Context {
            file: self.file.clone(),
            format: self.format.clone(),
            size: self.size.get(),
        };
        let Some(deck) = crate::step_cards::Deck::new(text, &context) else { return };
        deck.resize(view.width() - view.left_margin() - view.right_margin());
        let widget = gtk::Overlay::new();
        widget.add_css_class("live-table");
        widget.add_css_class("live-steps");
        widget.set_child(Some(&deck.widget()));
        let edit = crate::chrome::action_button("smd-code-symbolic", tr("Edit step Markdown"));
        edit.add_css_class("icon-button");
        edit.add_css_class("table-edit");
        edit.set_halign(gtk::Align::End);
        edit.set_valign(gtk::Align::Start);
        edit.set_margin_top(6);
        edit.set_margin_end(56);
        widget.add_overlay(&edit);
        let mark = self.replace_range(source, element, |start| {
            let anchor = self.buffer.create_child_anchor(start);
            view.add_child_at_anchor(&widget, &anchor);
            None
        });
        if let Some(entry) = self
            .placements
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.start == mark)
        {
            entry.deck = Some(deck);
        }
        let weak = Rc::downgrade(self);
        let mark = mark.downgrade();
        let content = view.downgrade();
        edit.connect_clicked(move |_| {
            if let (Some(editor), Some(view), Some(mark)) = (weak.upgrade(), content.upgrade(), mark.upgrade()) {
                if mark.is_deleted() {
                    return;
                }
                // Reveal the source, then put the caret on its first line
                // inside the fence.
                let offset = editor.source.iter_at_mark(&mark).offset();
                editor.buffer.place_cursor(&editor.buffer.iter_at_offset(editor.to_view(offset)));
                editor.refresh();
                let mut inside = editor.source.iter_at_offset(offset);
                inside.forward_line();
                let mut iter = editor.buffer.iter_at_offset(editor.to_view(inside.offset()));
                editor.buffer.place_cursor(&iter);
                view.grab_focus();
                view.scroll_to_iter(&mut iter, 0.12, false, 0.0, 0.0);
            }
        });
    }

    fn replace_range(
        &self,
        source: &Range<i32>,
        element: &LiveElement,
        insert: impl FnOnce(&mut gtk::TextIter) -> Option<crate::table::Table>,
    ) -> gtk::TextMark {
        let position = self.to_view(source.start);
        let mut start = self.buffer.iter_at_offset(position);
        let mut end = self.buffer.iter_at_offset(self.to_view(source.end));
        self.buffer.delete(&mut start, &mut end);
        let table = insert(&mut start);
        let left = self.buffer.iter_at_offset(position);
        let entry = Placement {
            view: self.buffer.create_mark(None, &left, false),
            start: self
                .source
                .create_mark(None, &self.source.iter_at_offset(source.start), false),
            end: self
                .source
                .create_mark(None, &self.source.iter_at_offset(source.end), true),
            element: element.clone(),
            table,
            deck: None,
            math: None,
        };
        let source_mark = entry.start.clone();
        let mut installed = self.placements.borrow_mut();
        let index = installed
            .partition_point(|item| self.buffer.iter_at_mark(&item.view).offset() < position);
        installed.insert(index, entry);
        source_mark
    }

    fn unproject(&self, entry: Placement, source: Range<i32>) {
        let mut start = self.buffer.iter_at_mark(&entry.view);
        let mut end = start;
        end.forward_char();
        let original = self.source.text(
            &self.source.iter_at_offset(source.start),
            &self.source.iter_at_offset(source.end),
            true,
        );
        self.buffer.delete(&mut start, &mut end);
        self.buffer.insert(&mut start, &original);
        self.delete_marks(&entry);
    }

    fn source_bounds(&self, entry: &Placement) -> Range<i32> {
        self.source.iter_at_mark(&entry.start).offset()
            ..self.source.iter_at_mark(&entry.end).offset()
    }

    fn scroll_anchor(&self, view: &gtk::TextView) -> (i32, i32) {
        let viewport = view.visible_rect();
        let (line, origin) = view.line_at_y(viewport.y());
        (self.to_source(line.offset()), viewport.y() - origin)
    }

    fn restore_anchor(&self, view: &gtk::TextView, (source, position): (i32, i32)) {
        if let Some(adjustment) = view.vadjustment() {
            let iter = self.buffer.iter_at_offset(self.to_view(source));
            let (y, _) = view.line_yrange(&iter);
            let next = f64::from(y + position);
            if (adjustment.value() - next).abs() > 1.0 {
                adjustment.set_value(next.max(0.0));
            }
        }
    }
}

impl Drop for Projection {
    fn drop(&mut self) {
        self.delete_all_placements();
        if let Some(worker) = self.worker.take() {
            worker.cancel();
        }
    }
}

/// A Live display formula in its own sideways scroller; a click puts the
/// caret on it (revealing its source), as clicking the formula text did.
fn display_scroller(
    view: &gtk::TextView,
    buffer: &gtk::TextBuffer,
    glyph: &impl IsA<gdk::Paintable>,
    anchor: &Rc<RefCell<Option<gtk::TextChildAnchor>>>,
) -> gtk::ScrolledWindow {
    let picture = gtk::Picture::builder()
        .paintable(glyph)
        .can_shrink(false)
        .content_fit(gtk::ContentFit::Fill)
        .halign(gtk::Align::Center)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&picture)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .css_classes(["display-math-scroll"])
        .build();
    crate::wide::make(&scroller);
    // Live's arrows move the caret: the block pans only while focused.
    scroller.set_focusable(false);
    crate::decorations::fit_display_formula(&scroller, view.width() - view.left_margin() - view.right_margin());
    let click = gtk::GestureClick::new();
    let buffer = buffer.downgrade();
    let target = view.downgrade();
    let slot = anchor.clone();
    click.connect_released(move |_, _, _, _| {
        let (Some(buffer), Some(view)) = (buffer.upgrade(), target.upgrade()) else { return };
        if let Some(anchor) = slot.borrow().as_ref().filter(|anchor| !anchor.is_deleted()) {
            buffer.place_cursor(&buffer.iter_at_child_anchor(anchor));
            view.grab_focus();
        }
    });
    scroller.add_controller(click);
    scroller
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(buffer: &gtk::TextBuffer) -> String {
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .into()
    }

    #[gtk::test]
    fn table_anchor_copies_source_and_reveals_exact_find_match() {
        let source = gtk::TextBuffer::new(None);
        let original = "π\n\n| Signal | Value |\n| --- | --- |\n| α | needle |\n\nEnd\n";
        source.set_text(original);
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&source));
        let projected = Projection::new(
            &view,
            &source,
            gio::File::for_path("/tmp/supermd-live-table-test.md"),
            note::Format::Markdown { utf8_bom: false },
        );
        projected.toggle(true, 18.0);
        let (range, table) = smd_document::live_elements(original).pop().unwrap();
        let LiveElement::Table(rows) = &table else {
            panic!("expected a table")
        };
        projected.applying.set(true);
        projected.project_table(
            &view,
            &range,
            &table,
            crate::table::Model::from_blocks(rows),
        );
        projected.applying.set(false);
        let buffer = view.buffer();
        assert!(buffer.iter_at_offset(range.start).child_anchor().is_some());
        let copied: String = original
            .chars()
            .skip(range.start as usize)
            .take(range.len())
            .collect();
        assert_eq!(
            projected.text_at(range.start, range.start + 1).unwrap(),
            copied
        );

        let start = original[..original.find("needle").unwrap()].chars().count() as i32;
        let hit = projected.reveal_find(start..start + 6);
        assert_eq!(
            buffer.text(
                &buffer.iter_at_offset(hit.start),
                &buffer.iter_at_offset(hit.end),
                true
            ),
            "needle"
        );
        assert_eq!(text(&source), original);
        projected.clear_find();
        assert!(projected.find_range().is_none());
    }

    /// Live → Source → an edit → Live: the kept Live text is stale and
    /// dropped. Dropping it once deleted the note (it ran with Live already
    /// active, so the emptied copy was mirrored into the source).
    #[gtk::test]
    fn returning_to_live_after_a_source_edit_keeps_the_note() {
        let source = gtk::TextBuffer::new(None);
        let original = "# Title\n\nπ $x^2$ and **bold**\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n";
        source.set_text(original);
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&source));
        let projected = Projection::new(
            &view,
            &source,
            gio::File::for_path("/tmp/supermd-live-return-test.md"),
            note::Format::Markdown { utf8_bom: false },
        );
        projected.toggle(true, 18.0);
        // As if the parse had landed, so leaving keeps the Live text.
        projected.parsed_version.set(Some(projected.source_version.get()));
        projected.toggle(false, 18.0);
        assert!(projected.kept.get().is_some());
        source.insert(&mut source.end_iter(), "xyz");
        projected.toggle(true, 18.0);
        let edited = format!("{original}xyz");
        assert_eq!(text(&source), edited);
        assert_eq!(text(&view.buffer()), edited);
        projected.toggle(false, 18.0);
        assert_eq!(text(&source), edited);
    }

    #[gtk::test]
    fn native_undo_tracks_unicode_edits_and_formula_selection() {
        let source = gtk::TextBuffer::new(None);
        let original = "π $x^2$ and $y$\n";
        source.set_text(original);
        source.set_enable_undo(true);
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&source));
        let projected = Projection::new(
            &view,
            &source,
            gio::File::for_path("/tmp/supermd-live-test.md"),
            note::Format::Markdown { utf8_bom: false },
        );
        projected.toggle(true, 18.0);

        let bytes = glib::Bytes::from_static(&[0, 0, 0, 255]);
        let glyph = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        let visual = Visual {
            glyph: FormulaTexture::new(glyph.upcast(), 1.0),
            rise: 0,
            media: None,
            seen: Cell::new(0),
        };
        projected.applying.set(true);
        for (range, element) in smd_document::live_elements(original) {
            projected.project(&range, &element, &visual);
        }
        projected.applying.set(false);
        let buffer = view.buffer();
        assert_eq!(projected.text_at(2, 3).unwrap(), "$x^2$");
        assert_eq!(
            projected.text_at(2, buffer.char_count()).unwrap(),
            "$x^2$ and $y$\n"
        );
        assert_eq!(text(&source), original);

        buffer.begin_user_action();
        buffer.insert(&mut buffer.iter_at_offset(2), "λ");
        buffer.insert(&mut buffer.iter_at_offset(4), "🧪");
        buffer.end_user_action();
        assert_eq!(text(&source), "π λ$x^2$🧪 and $y$\n");
        assert_eq!(projected.text_at(3, 4).unwrap(), "$x^2$");

        buffer.begin_user_action();
        buffer.delete(&mut buffer.iter_at_offset(3), &mut buffer.iter_at_offset(4));
        buffer.end_user_action();
        assert_eq!(text(&source), "π λ🧪 and $y$\n");
        projected.history(false);
        assert_eq!(text(&source), "π λ$x^2$🧪 and $y$\n");
        projected.history(false);
        assert_eq!(text(&source), original);
        projected.history(true);
        assert_eq!(text(&source), "π λ$x^2$🧪 and $y$\n");
        assert_eq!(projected.to_view(-5), 0);
        assert_eq!(projected.to_view(999_999), buffer.char_count());
        assert_eq!(projected.to_source(-5), 0);
        assert_eq!(projected.to_source(999_999), source.char_count());
        projected.toggle(false, 18.0);
        assert_eq!(view.buffer(), source);
    }

    /// Undo and redo in Live change only what they touch: other blocks
    /// stay drawn, with no rebuild of the whole note (a flash of raw text).
    #[gtk::test]
    fn undo_keeps_untouched_blocks_drawn() {
        let source = gtk::TextBuffer::new(None);
        let original = "$a$ one\n\n$b$ two\n";
        source.set_text(original);
        source.set_enable_undo(true);
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&source));
        let projected = Projection::new(
            &view,
            &source,
            gio::File::for_path("/tmp/supermd-live-test.md"),
            note::Format::Markdown { utf8_bom: false },
        );
        projected.toggle(true, 18.0);
        let bytes = glib::Bytes::from_static(&[0, 0, 0, 255]);
        let glyph = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        let visual = Visual {
            glyph: FormulaTexture::new(glyph.upcast(), 1.0),
            rise: 0,
            media: None,
            seen: Cell::new(0),
        };
        let project_all = || {
            projected.applying.set(true);
            for (range, element) in smd_document::live_elements(&text(&source)) {
                // As a refresh does: only blocks not drawn yet.
                let placed = projected.placements.borrow().iter().any(|entry| projected.source_bounds(entry) == range);
                if !placed {
                    projected.project(&range, &element, &visual);
                }
            }
            projected.applying.set(false);
        };
        project_all();
        let buffer = view.buffer();
        // `slice` keeps a drawn block's U+FFFC.
        let shown = |buffer: &gtk::TextBuffer| {
            let (start, end) = buffer.bounds();
            buffer.slice(&start, &end, true).to_string()
        };
        let drawn = || shown(&buffer).matches('\u{FFFC}').count();
        assert_eq!(shown(&buffer), "\u{FFFC} one\n\n\u{FFFC} two\n");

        // Typed in Live after "one", then undone and redone.
        buffer.begin_user_action();
        buffer.insert(&mut buffer.iter_at_offset(5), " more");
        buffer.end_user_action();
        assert_eq!(text(&source), "$a$ one more\n\n$b$ two\n");
        projected.history(false);
        assert_eq!(text(&source), original);
        assert!(!projected.rebuild.get(), "an undo rebuilds nothing");
        assert_eq!(shown(&buffer), "\u{FFFC} one\n\n\u{FFFC} two\n");
        assert_eq!(projected.placements.borrow().len(), 2);
        projected.history(true);
        assert_eq!(shown(&buffer), "\u{FFFC} one more\n\n\u{FFFC} two\n");
        assert_eq!(drawn(), 2);

        // Deleting a drawn formula, then undoing: it comes back as its
        // source (to be drawn again); the other formula never left.
        buffer.begin_user_action();
        buffer.delete(&mut buffer.iter_at_offset(0), &mut buffer.iter_at_offset(1));
        buffer.end_user_action();
        assert_eq!(text(&source), " one more\n\n$b$ two\n");
        projected.history(false);
        assert_eq!(text(&source), "$a$ one more\n\n$b$ two\n");
        assert!(!projected.rebuild.get());
        assert_eq!(shown(&buffer), "$a$ one more\n\n\u{FFFC} two\n");
        assert_eq!(projected.text_at(14, 15).unwrap(), "$b$");

        // A change made to the note elsewhere (an edit inside a drawn
        // formula) shows that formula's source and keeps the other.
        project_all();
        assert_eq!(drawn(), 2);
        source.insert(&mut source.iter_at_offset(16), "+1");
        assert_eq!(text(&source), "$a$ one more\n\n$b+1$ two\n");
        assert_eq!(shown(&buffer), "\u{FFFC} one more\n\n$b+1$ two\n");
        assert!(!projected.rebuild.get());
        projected.toggle(false, 18.0);
    }
}

enum LiveRender {
    Raster(gtk::gdk::Texture),
    Vector(resvg::usvg::Tree, (f64, f64)),
}

/// Drop every line layout GTK keeps for `view`. A buffer swap leaves some
/// behind (lines GTK measured but never laid out), and once the old text
/// is freed a later lookup reads freed lines: a crash. A change of default
/// style is the one public way to empty that cache.
fn flush_displays(view: &gtk::TextView) {
    let pixels = view.pixels_above_lines();
    view.set_pixels_above_lines(pixels + 1);
    view.set_pixels_above_lines(pixels);
}

/// The `<img width height>` of each raw-HTML picture among `elements`.
fn html_picture_sizes(
    text: &str,
    elements: &[(std::ops::Range<i32>, LiveElement)],
) -> HashMap<LiveElement, crate::graphics::PictureSize> {
    let mut sizes = HashMap::new();
    if !text.contains("<img") && !text.contains("<IMG") {
        return sizes;
    }
    let chars: Vec<usize> = text.char_indices().map(|(at, _)| at).chain([text.len()]).collect();
    for (range, element) in elements {
        if !matches!(element, LiveElement::Image { .. }) {
            continue;
        }
        let (Some(&start), Some(&end)) = (chars.get(range.start as usize), chars.get(range.end as usize)) else { continue };
        let Some(tag) = smd_document::html::HtmlTag::parse(&text[start..end]) else { continue };
        let size = (tag.pixels("width"), tag.pixels("height"));
        if size != (None, None) {
            sizes.insert(element.clone(), size);
        }
    }
    sizes
}
