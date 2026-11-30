//! GTK edits a view buffer containing text and paintables. Its edit signals
//! apply the corresponding operations to the Markdown buffer's native history.
use crate::{formula_texture::FormulaTexture, live::LiveEditor};
use gtk::{gdk, gio, glib, prelude::*};
use smd_document::MathSnippet;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::Duration,
};

const BUDGET: u32 = 8 * 1024 * 1024;
const MAX_BATCH: usize = 24;
type Formulas = Vec<(Range<i32>, MathSnippet)>;

#[derive(Clone)]
struct Visual {
    glyph: FormulaTexture,
    rise: i32,
}

struct Placement {
    view: gtk::TextMark,
    start: gtk::TextMark,
    end: gtk::TextMark,
    formula: MathSnippet,
}

pub(super) struct Projection {
    view: glib::WeakRef<gtk::TextView>,
    source: gtk::TextBuffer,
    buffer: gtk::TextBuffer,
    styling: Rc<LiveEditor>,
    placements: RefCell<Vec<Placement>>,
    cached: RefCell<HashMap<MathSnippet, Option<Visual>>>,
    rise_tags: RefCell<HashMap<i32, gtk::TextTag>>,
    display: gtk::TextTag,
    formulas: RefCell<Formulas>,
    active: Cell<bool>,
    applying: Cell<bool>,
    mirroring: Cell<bool>,
    rebuild: Cell<bool>,
    scanning: Cell<bool>,
    source_version: Cell<u64>,
    parsed_version: Cell<Option<u64>>,
    pending: RefCell<Option<glib::SourceId>>,
    worker: RefCell<Option<gio::Subprocess>>,
    size: Cell<f64>,
}

impl Projection {
    pub(super) fn new(view: &gtk::TextView, source: &gtk::TextBuffer) -> Rc<Self> {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_enable_undo(false);
        let styling = LiveEditor::attach(buffer.clone());
        let display = gtk::TextTag::builder()
            .justification(gtk::Justification::Center)
            .build();
        buffer.tag_table().add(&display);
        let projection = Rc::new(Self {
            view: view.downgrade(),
            source: source.clone(),
            buffer,
            styling,
            placements: RefCell::new(Vec::new()),
            cached: RefCell::new(HashMap::new()),
            rise_tags: RefCell::new(HashMap::new()),
            display,
            formulas: RefCell::new(Vec::new()),
            active: Cell::new(false),
            applying: Cell::new(false),
            mirroring: Cell::new(false),
            rebuild: Cell::new(false),
            scanning: Cell::new(false),
            source_version: Cell::new(0),
            parsed_version: Cell::new(None),
            pending: RefCell::new(None),
            worker: RefCell::new(None),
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
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.source.connect_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor
                    .source_version
                    .set(editor.source_version.get().wrapping_add(1));
                if editor.active.get() {
                    if !editor.mirroring.get() {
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

    pub(super) fn toggle(self: &Rc<Self>, active: bool, size: f64) {
        if self.active.get() == active {
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if active {
            self.active.set(true);
            self.size.set(size);
            self.reset_buffer(&view);
            view.set_buffer(Some(&self.buffer));
            self.styling.set_mode(true, true);
            self.schedule();
        } else {
            self.sync_selection();
            self.active.set(false);
            self.styling.set_mode(false, false);
            if let Some(timer) = self.pending.take() {
                timer.remove();
            }
            view.set_buffer(Some(&self.source));
            self.clear();
        }
    }

    pub(super) fn appearance(self: &Rc<Self>, size: f64) {
        self.size.set(size);
        if self.active.get() {
            self.cached.borrow_mut().clear();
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
        }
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
        let mut shift = 0;
        for entry in self.placements.borrow().iter() {
            let start = self.source.iter_at_mark(&entry.start).offset();
            if source <= start {
                break;
            }
            let position = self.buffer.iter_at_mark(&entry.view).offset();
            let end = self.source.iter_at_mark(&entry.end).offset();
            if source < end {
                return position;
            }
            shift = end - position - 1;
        }
        source - shift
    }

    fn to_source(&self, position: i32) -> i32 {
        let mut shift = 0;
        for entry in self.placements.borrow().iter() {
            let start = self.buffer.iter_at_mark(&entry.view).offset();
            if position <= start {
                break;
            }
            shift = self.source.iter_at_mark(&entry.end).offset() - start - 1;
        }
        position + shift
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

    fn clear(&self) {
        self.delete_all_placements();
        self.buffer.set_text("");
        self.cached.borrow_mut().clear();
        self.formulas.borrow_mut().clear();
        self.parsed_version.set(None);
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
        let Some(view) = self
            .view
            .upgrade()
            .filter(|view| view.is_mapped() && self.active.get())
        else {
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
        let formulas = self.formulas.borrow();
        let first = formulas.partition_point(|(range, _)| range.start < *nearby.start());
        let desired: HashMap<_, _> = formulas[first..]
            .iter()
            .take_while(|(range, _)| nearby.contains(&range.start))
            .filter(|(range, _)| !intersects_active(range))
            .map(|(range, formula)| (range.start, (range, formula)))
            .collect();

        self.applying.set(true);
        let mut changed = false;
        let installed = self.placements.take();
        let mut live = Vec::with_capacity(installed.len());
        let mut occupied = HashSet::new();
        for entry in installed {
            let bounds = self.source.iter_at_mark(&entry.start).offset()
                ..self.source.iter_at_mark(&entry.end).offset();
            if desired
                .get(&bounds.start)
                .is_some_and(|(range, formula)| **range == bounds && **formula == entry.formula)
            {
                occupied.insert(bounds.start);
                live.push(entry);
            } else {
                self.unproject(entry, bounds);
                changed = true;
            }
        }
        self.placements.replace(live);
        let mut requested = Vec::new();
        let mut known = HashSet::new();
        let mut order: Vec<_> = desired.into_values().collect();
        order.sort_unstable_by_key(|(range, _)| range.start);
        let nearby_keys: HashSet<_> = order.iter().map(|(_, formula)| *formula).collect();
        self.cached
            .borrow_mut()
            .retain(|key, _| nearby_keys.contains(key));
        for (range, formula) in order {
            if occupied.contains(&range.start) {
                continue;
            }
            match self.cached.borrow().get(formula) {
                Some(Some(visual)) => {
                    self.project(range, formula, visual);
                    changed = true;
                }
                Some(None) => {}
                None if requested.len() < MAX_BATCH && known.insert(formula.clone()) => {
                    requested.push(formula.clone())
                }
                None => {}
            }
        }
        drop(formulas);
        if changed {
            self.restore_selection();
        }
        self.applying.set(false);
        if changed {
            view.downcast_ref::<crate::decorations::ReaderView>()
                .unwrap()
                .keep_jump_visible();
        }
        self.request(requested);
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
            let formulas = gio::spawn_blocking(move || smd_document::live_formulas(&text)).await;
            if let Some(editor) = weak.upgrade() {
                editor.scanning.set(false);
                if editor.active.get() && editor.source_version.get() == version {
                    editor.formulas.replace(formulas.unwrap_or_default());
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
        let weak = Rc::downgrade(self);
        let keys = batch.clone();
        let process = crate::formula_job::start(&engine, &batch, move |result| {
            let Some(editor) = weak.upgrade() else { return };
            editor.worker.take();
            let Some(view) = editor.view.upgrade().filter(|_| editor.active.get()) else {
                return;
            };
            let mut cached = editor.cached.borrow_mut();
            let used: u32 = cached
                .values()
                .filter_map(Option::as_ref)
                .filter_map(|item| item.glyph.bitmap())
                .map(|texture| texture.width() as u32 * texture.height() as u32 * 4)
                .sum();
            let mut budget = BUDGET.saturating_sub(used);
            let images = result.unwrap_or_default();
            let mut paintables = crate::graphics::formula_paintables(
                &images,
                &view.color(),
                editor.size.get() / crate::fonts::DEFAULT_SIZE,
                f64::from(view.scale_factor().clamp(2, 4)),
                &mut budget,
            )
            .into_iter();
            for key in keys {
                let value = paintables
                    .next()
                    .flatten()
                    .map(|(glyph, rise)| Visual { glyph, rise });
                cached.insert(key, value);
            }
            drop(cached);
            editor.schedule();
        });
        self.worker.replace(process);
    }

    fn project(&self, source: &Range<i32>, formula: &MathSnippet, visual: &Visual) {
        let position = self.to_view(source.start);
        let mut start = self.buffer.iter_at_offset(position);
        let mut end = self.buffer.iter_at_offset(self.to_view(source.end));
        self.buffer.delete(&mut start, &mut end);
        self.buffer.insert_paintable(&mut start, &visual.glyph);
        let left = self.buffer.iter_at_offset(position);
        if formula.display {
            self.buffer.apply_tag(&self.display, &left, &start);
        } else {
            let mut tags = self.rise_tags.borrow_mut();
            let tag = tags.entry(visual.rise).or_insert_with(|| {
                let tag = gtk::TextTag::builder().rise(visual.rise).build();
                self.buffer.tag_table().add(&tag);
                tag
            });
            self.buffer.apply_tag(tag, &left, &start);
        }
        let entry = Placement {
            view: self.buffer.create_mark(None, &left, false),
            start: self
                .source
                .create_mark(None, &self.source.iter_at_offset(source.start), false),
            end: self
                .source
                .create_mark(None, &self.source.iter_at_offset(source.end), true),
            formula: formula.clone(),
        };
        let mut installed = self.placements.borrow_mut();
        let index = installed
            .partition_point(|item| self.buffer.iter_at_mark(&item.view).offset() < position);
        installed.insert(index, entry);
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
            worker.force_exit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(buffer: &gtk::TextBuffer) -> String {
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .into()
    }

    #[test]
    fn native_undo_tracks_unicode_edits_and_formula_selection() {
        gtk::init().unwrap();
        let source = gtk::TextBuffer::new(None);
        let original = "π $x^2$ and $y$\n";
        source.set_text(original);
        source.set_enable_undo(true);
        let view = crate::decorations::ReaderView::new();
        view.set_buffer(Some(&source));
        let projected = Projection::new(&view, &source);
        projected.toggle(true, 18.0);

        let bytes = glib::Bytes::from_static(&[0, 0, 0, 255]);
        let glyph = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        let visual = Visual {
            glyph: FormulaTexture::new(glyph.upcast(), 1.0),
            rise: 0,
        };
        projected.applying.set(true);
        for (range, formula) in smd_document::live_formulas(original) {
            projected.project(&range, &formula, &visual);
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
        projected.toggle(false, 18.0);
        assert_eq!(view.buffer(), source);
    }
}
