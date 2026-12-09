use crate::{
    assets::{Image, Look},
    engine_path,
    formula_texture::FormulaTexture,
    note,
};
use gtk::prelude::*;
use crate::i18n::tr;
use gtk::{gdk, gio, glib, pango};
use resvg::{tiny_skia, usvg};
use smd_document::{FormulaImage, MathSnippet};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub enum Graphic {
    Formula(MathSnippet, String),
    Svg(String),
    Mermaid(String),
    /// An `smd-chart`, `smd-tree` or `smd-diagram` block: (language, source).
    Visual(String, String),
    /// Target, alt text, and an `<img width height>` size in CSS pixels.
    Picture(String, String, Option<PictureSize>),
    Table(crate::table::Model),
}

pub type PictureSize = (Option<u32>, Option<u32>);

/// The viewer and search title of a chart or tree.
fn visual_title(kind: &str) -> &'static str {
    if kind == "smd-chart" {
        tr("Chart")
    } else {
        tr("Diagram")
    }
}

pub struct GraphicRange {
    pub start: i32,
    pub end: i32,
    pub content: Graphic,
}

struct PendingGraphic {
    start: gtk::TextMark,
    end: gtk::TextMark,
    content: Graphic,
}

const PICTURE_BUDGET: u32 = 112 * 1024 * 1024;
/// One picture's bitmap never exceeds this, whatever the zoom.
const PICTURE_BYTES: u32 = 28 * 1024 * 1024;
const MAX_PICTURE_WIDTH: i32 = 1700;
const MAX_PICTURE_HEIGHT: f64 = 950.0;

struct Picture {
    source: Image,
    /// The note's own link (`![…](target)`), for Replace and Remove.
    target: Option<String>,
    look: Look,
    title: String,
    position: gtk::TextMark,
    visual: FormulaTexture,
    aspect: f64,
    /// Widest logical width: portrait SVGs stop at their own width, as the
    /// Qt reader's `--svg-width` cap; landscape ones fill the column.
    cap: f64,
}

enum PictureTarget {
    Fresh(gtk::TextMark, gtk::TextMark, Option<String>, Option<PictureSize>),
    Restore(FormulaTexture),
}

enum Rendered {
    /// The bitmap, and whether it is all the pixels its file has.
    Raster(gdk::Texture, bool),
    Vector(usvg::Tree),
}

pub struct GraphicsPreview {
    view: glib::WeakRef<gtk::TextView>,
    buffer: gtk::TextBuffer,
    pending: RefCell<Vec<PendingGraphic>>,
    engine: Option<PathBuf>,
    process: RefCell<Option<crate::formula_job::Job>>,
    /// Formula jobs failed in a row, and when to ask the engine again.
    failures: Cell<u32>,
    retry_at: Cell<Option<Instant>>,
    loading_pictures: Cell<bool>,
    file: gio::File,
    format: note::Format,
    diagrams: RefCell<HashMap<gdk::Paintable, Picture>>,
    picture_bytes: Cell<u32>,
    baseline_tags: RefCell<HashMap<i32, gtk::TextTag>>,
    scheduled: Cell<bool>,
    remaining_bytes: Cell<u32>,
    font_scale: f64,
    shown: Cell<bool>,
    /// Render everything, on screen or not (a step card's next and previous
    /// steps, so moving to them never waits).
    whole: Cell<bool>,
    /// Tallest a picture may be drawn (step cards keep pictures shorter).
    max_height: Cell<f64>,
    /// Diagrams may grow this much past their own size (the presenter).
    picture_scale: Cell<f64>,
    /// Formulas typeset for this page (in its ink), handed to the next
    /// render of the same page so an edit in Split never flashes TeX.
    typeset: RefCell<HashMap<MathSnippet, (crate::formula_texture::FormulaTexture, i32)>>,
    ink: gdk::RGBA,
}

impl GraphicsPreview {
    pub fn new(
        view: &gtk::TextView,
        buffer: &gtk::TextBuffer,
        graphics: Vec<GraphicRange>,
        file: gio::File,
        format: note::Format,
        font_size: f64,
    ) -> Option<Rc<Self>> {
        if graphics.is_empty() {
            return None;
        }
        let engine = engine_path();
        let pending = graphics
            .into_iter()
            .filter(|item| engine.is_some() || !matches!(item.content, Graphic::Formula(..)))
            .map(|item| PendingGraphic {
                start: buffer.create_mark(None, &buffer.iter_at_offset(item.start), false),
                end: buffer.create_mark(None, &buffer.iter_at_offset(item.end), true),
                content: item.content,
            })
            .collect::<Vec<_>>();
        if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
            for item in &pending {
                let (source, title, raw) = match &item.content {
                    Graphic::Svg(svg) => (Some(Image::Svg(svg.clone().into())), tr("SVG diagram"), String::new()),
                    Graphic::Mermaid(text) => (None, tr("Mermaid diagram"), text.clone()),
                    Graphic::Visual(kind, text) => (
                        smd_document::render_visual_block(kind, text).ok().map(|svg| Image::Svg(svg.into())),
                        visual_title(kind),
                        String::new(),
                    ),
                    Graphic::Picture(target, alt, _) => (
                        Image::resolve_titled(&file, &format, target, alt),
                        if alt.is_empty() { tr("Image") } else { alt.as_str() },
                        String::new(),
                    ),
                    Graphic::Formula(..) | Graphic::Table(_) => continue,
                };
                reader.register_pending_picture(&item.start, title, source, raw);
            }
        }
        let preview = Rc::new(Self {
            view: view.downgrade(),
            buffer: buffer.clone(),
            pending: RefCell::new(pending),
            engine,
            process: RefCell::new(None),
            failures: Cell::new(0),
            retry_at: Cell::new(None),
            loading_pictures: Cell::new(false),
            file,
            format,
            diagrams: RefCell::new(HashMap::new()),
            picture_bytes: Cell::new(PICTURE_BUDGET),
            baseline_tags: RefCell::new(HashMap::new()),
            scheduled: Cell::new(false),
            remaining_bytes: Cell::new(20 * 1024 * 1024),
            font_scale: font_size / crate::fonts::DEFAULT_SIZE,
            shown: Cell::new(true),
            whole: Cell::new(false),
            max_height: Cell::new(MAX_PICTURE_HEIGHT),
            picture_scale: Cell::new(1.0),
            typeset: RefCell::new(HashMap::new()),
            ink: view.color(),
        });
        let weak = Rc::downgrade(&preview);
        crate::formula_texture::on_density_change(move || {
            let Some(preview) = weak.upgrade() else {
                return false;
            };
            preview.schedule();
            true
        });
        Some(preview)
    }

    /// Hold the first screen back (briefly) until its formulas arrive, for
    /// a page being revealed; a re-render under the reader's eyes (Split
    /// while typing) keeps showing as it fills in.
    /// Draw pictures no taller than `height` logical pixels.
    pub(super) fn set_max_picture_height(&self, height: f64) {
        self.max_height.set(height.clamp(120.0, MAX_PICTURE_HEIGHT));
    }

    /// Let diagrams grow `scale` times past their own size.
    pub(super) fn set_picture_scale(&self, scale: f64) {
        self.picture_scale.set(scale.clamp(1.0, 4.0));
    }

    /// Take over `previous`'s typeset formulas (a re-render of the same
    /// page at the same size and ink) and place them now: only formulas
    /// that changed wait for the engine.
    pub fn carry_formulas(&self, previous: &GraphicsPreview) {
        if (previous.font_scale - self.font_scale).abs() > 1e-6 || previous.ink != self.ink {
            return;
        }
        let typeset = previous.typeset.take();
        if typeset.is_empty() {
            return;
        }
        let Some(view) = self.view.upgrade() else { return };
        let base = view.color();
        let pending = self.pending.take();
        let mut remaining = Vec::with_capacity(pending.len());
        for item in pending {
            let found = match &item.content {
                Graphic::Formula(formula, original) => typeset.get(formula).map(|entry| (formula.display, original, entry, formula.tex.clone())),
                _ => None,
            };
            let Some((display, original, (texture, rise), tex)) = found else {
                remaining.push(item);
                continue;
            };
            let ink = crate::formula_texture::ink_at(&self.buffer.iter_at_mark(&item.start), base);
            let tinted = (!display).then(|| texture.tinted(&ink, &base)).flatten();
            if let Some(position) = self.insert(&item.start, &item.end, tinted.as_ref().unwrap_or(texture), display, *rise, true, display.then(|| (tex, base, self.font_scale))) {
                if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
                    reader.retain_formula_source(position, original.clone());
                }
            }
            self.buffer.delete_mark(&item.start);
            self.buffer.delete_mark(&item.end);
        }
        self.pending.replace(remaining);
        self.typeset.replace(typeset);
    }

    /// Formulas or pictures are being made right now (the text's height
    /// is about to change). Work waiting off screen does not count.
    pub(super) fn busy(&self) -> bool {
        self.process.borrow().is_some() || self.loading_pictures.get() || self.scheduled.get()
    }

    pub fn reveal_with_formulas(&self) {
        self.shown.set(false);
    }

    fn stale(picture: &Picture) -> bool {
        // Vectors redraw sharp at any density and are never stale. Without
        // the brackets a vector's unset density counted as low, so every
        // drawn diagram asked for a reload and held the two picture slots
        // that the next placeholder was waiting for.
        !picture.visual.is_vector()
            && (picture.visual.bitmap().is_none()
                || picture.visual.density() + 0.05
                    < crate::formula_texture::device_density().min(picture_density_cap()))
    }

    pub fn schedule(self: &Rc<Self>) {
        if self.process.borrow().is_some()
            || self.loading_pictures.get()
            || (self.pending.borrow().is_empty()
                && !self
                    .diagrams
                    .borrow()
                    .values()
                    .any(Self::stale))
            || self.scheduled.replace(true)
        {
            return;
        }
        let delay = self
            .retry_at
            .get()
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or_default()
            .max(Duration::from_millis(32));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(delay, move || {
            if let Some(preview) = weak.upgrade() {
                preview.scheduled.set(false);
                preview.render_visible();
            }
        });
    }

    /// Typeset and load everything, whether or not it is on screen.
    pub fn preload(self: &Rc<Self>) {
        self.whole.set(true);
        // An unseen view needs no wait for its first screen.
        self.shown.set(true);
        self.schedule();
    }

    fn render_visible(self: &Rc<Self>) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let whole = self.whole.get();
        if !whole && !view.is_mapped() {
            return;
        }
        let viewport = view.visible_rect();
        if !whole && viewport.height() == 0 {
            return;
        }
        let (first, mut last) = if whole {
            (self.buffer.start_iter(), self.buffer.end_iter())
        } else {
            let (first, _) = view.line_at_y(viewport.y().saturating_sub(viewport.height() / 2).max(0));
            let (last, _) = view.line_at_y(viewport.y() + viewport.height().saturating_mul(2));
            (first, last)
        };
        // Immediately after a tab maps GTK can report the buffer end before
        // laying out the actual viewport. Bound ahead-of-view decoding.
        let line_limit = first.line() + (viewport.height() / 7).clamp(80, 260);
        if !whole && last.line() > line_limit {
            if let Some(iter) = self.buffer.iter_at_line(line_limit) {
                last = iter;
            }
        }
        let first_offset = first.offset();
        let last_offset = last.offset();
        let reload = self.refill_pictures(first_offset, last_offset);
        let mut batch = Vec::new();
        let mut indices = HashMap::new();
        let mut placements = Vec::new();
        let mut diagrams = Vec::new();
        let mut tables = Vec::new();
        let pending = self.pending.take();
        let mut remaining = Vec::with_capacity(pending.len());
        for item in pending {
            let position = self.buffer.iter_at_mark(&item.start).offset();
            if position < first_offset || position > last_offset {
                remaining.push(item);
                continue;
            }
            if matches!(item.content, Graphic::Table(_)) {
                if tables.len() < 2 {
                    tables.push(item);
                } else {
                    remaining.push(item);
                }
                continue;
            }
            let Graphic::Formula(formula, original) = &item.content else {
                if diagrams.len() + reload.len() < 2 && self.picture_bytes.get() >= 256 * 1024 {
                    diagrams.push(item);
                } else {
                    remaining.push(item);
                }
                continue;
            };
            if placements.len() >= 80 {
                remaining.push(item);
                continue;
            }
            let index = if let Some(index) = indices.get(formula) {
                *index
            } else {
                // After failures, smaller batches isolate a formula that
                // crashes the engine.
                if batch.len() >= (24 >> self.failures.get().min(4)).max(1) {
                    remaining.push(item);
                    continue;
                }
                let index = batch.len();
                indices.insert(formula.clone(), index);
                batch.push(formula.clone());
                index
            };
            placements.push((
                item.start,
                item.end,
                index,
                formula.display,
                original.clone(),
            ));
        }
        self.pending.replace(remaining);
        let mounted_tables = !tables.is_empty();
        if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
            for item in tables {
                if let Graphic::Table(model) = item.content {
                    let mut from = self.buffer.iter_at_mark(&item.start);
                    let mut to = self.buffer.iter_at_mark(&item.end);
                    let tags = from.tags();
                    self.buffer.delete(&mut from, &mut to);
                    let anchor = self.buffer.create_child_anchor(&mut from);
                    let placed = self.buffer.iter_at_offset(from.offset() - 1);
                    for tag in tags {
                        self.buffer.apply_tag(&tag, &placed, &from);
                    }
                    reader.add_table(&anchor, model, self.font_scale * crate::fonts::DEFAULT_SIZE);
                    self.buffer.delete_mark(&item.start);
                    self.buffer.delete_mark(&item.end);
                }
            }
            if mounted_tables {
                reader.keep_jump_visible();
            }
        }
        let trace = std::env::var_os("SUPERMD_TRACE_GRAPHICS").is_some();
        if trace {
            eprintln!(
                "Graphics viewport {}–{}, offsets {}–{}: {} math, {} pictures",
                viewport.y(),
                viewport.y() + viewport.height(),
                first_offset,
                last_offset,
                batch.len(),
                diagrams.len()
            );
        }
        if !diagrams.is_empty() || !reload.is_empty() {
            self.load_pictures(diagrams, reload, &view, trace);
        }
        let Some(engine) = self.engine.as_ref().filter(|_| !batch.is_empty()) else {
            if mounted_tables {
                self.schedule();
            }
            return;
        };
        if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
            // A kept reading position holds until these formulas land.
            reader.extend_jump(Duration::from_millis(1500));
        }
        // The first screen waits (briefly) for its formulas rather than
        // flashing their TeX source.
        if !self.shown.replace(true) {
            view.set_opacity(0.0);
            let weak = view.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(400), move || {
                if let Some(view) = weak.upgrade() {
                    view.set_opacity(1.0);
                }
            });
        }
        let weak = Rc::downgrade(self);
        let snippets = batch.clone();
        let process = crate::formula_job::start(engine, &batch, &view, move |result| {
            let Some(preview) = weak.upgrade() else {
                return;
            };
            preview.process.take();
            if let Some(view) = preview.view.upgrade() {
                view.set_opacity(1.0);
            }
            if let Some(images) = result {
                if trace {
                    eprintln!("Received {} native formula images", images.len());
                }
                preview.failures.set(0);
                preview.retry_at.set(None);
                preview.paint(images, &placements, &snippets);
                for (start, end, _, _, _) in placements {
                    preview.buffer.delete_mark(&start);
                    preview.buffer.delete_mark(&end);
                }
            } else {
                preview.retry(placements, &snippets, trace);
            }
            preview.schedule();
        });
        self.process.replace(Some(process));
    }

    /// A failed job (engine busy, killed or crashed) is never final: its
    /// formulas stay pending and are asked for again, in smaller batches,
    /// while the page is shown. A lone formula that keeps failing is left as
    /// source, as the engine rejects it.
    fn retry(
        &self,
        placements: Vec<(gtk::TextMark, gtk::TextMark, usize, bool, String)>,
        snippets: &[MathSnippet],
        trace: bool,
    ) {
        let failures = self.failures.get() + 1;
        let give_up = snippets.len() == 1 && failures > 6;
        if trace {
            eprintln!("Native formula batch failed ({failures} in a row){}", if give_up { ", left as source" } else { "" });
        }
        self.failures.set(if give_up { 0 } else { failures });
        self.retry_at
            .set((!give_up).then(|| Instant::now() + crate::formula_job::backoff(failures)));
        let mut pending = self.pending.borrow_mut();
        for (start, end, index, _, original) in placements {
            match snippets.get(index).filter(|_| !give_up) {
                Some(formula) => pending.push(PendingGraphic {
                    start,
                    end,
                    content: Graphic::Formula(formula.clone(), original),
                }),
                None => {
                    self.buffer.delete_mark(&start);
                    self.buffer.delete_mark(&end);
                }
            }
        }
    }

    fn refill_pictures(&self, from: i32, to: i32) -> Vec<(Image, Look, FormulaTexture)> {
        let diagrams = self.diagrams.borrow();
        let is_near = |picture: &Picture| {
            let pos = self.buffer.iter_at_mark(&picture.position).offset();
            (from..=to).contains(&pos)
        };
        // Release GPU-backed textures that are far from the reader. Their
        // existing text anchors retain the layout and are reloaded on return.
        if self.picture_bytes.get() < PICTURE_BUDGET / 2 {
            for picture in diagrams.values().filter(|picture| !is_near(picture)) {
                self.picture_bytes
                    .set(self.picture_bytes.get() + picture.visual.discard_bitmap());
            }
        }
        if self.picture_bytes.get() < 256 * 1024 {
            return Vec::new();
        }
        diagrams
            .values()
            .filter(|picture| is_near(picture) && Self::stale(picture))
            .take(2)
            .map(|picture| (picture.source.clone(), picture.look, picture.visual.clone()))
            .collect()
    }

    pub(super) fn resize_pictures(&self, width: i32) {
        let width = width.clamp(100, MAX_PICTURE_WIDTH);
        for picture in self.diagrams.borrow().values() {
            let width = f64::from(width).min(picture.cap);
            let height = (width / picture.aspect)
                .min(self.max_height.get())
                .round()
                .max(1.0);
            picture
                .visual
                .resize_picture((height * picture.aspect).round() as i32, height as i32);
        }
    }

    fn load_pictures(
        self: &Rc<Self>,
        items: Vec<PendingGraphic>,
        reload: Vec<(Image, Look, FormulaTexture)>,
        view: &gtk::TextView,
        trace: bool,
    ) {
        let width = view
            .downcast_ref::<crate::decorations::ReaderView>()
            .map(|reader| reader.column_width())
            .filter(|width| *width > 0)
            .unwrap_or_else(|| view.width() - view.left_margin() - view.right_margin());
        let queued = Instant::now();
        let mut placements = Vec::with_capacity(items.len() + reload.len());
        let mut pictures = Vec::with_capacity(placements.capacity());
        let density = crate::formula_texture::device_density().min(picture_density_cap());
        for (source, look, visual) in reload {
            let resolution = (
                f64::from(visual.intrinsic_width()) * density,
                f64::from(visual.intrinsic_height()) * density,
            );
            placements.push(PictureTarget::Restore(visual));
            pictures.push((Some((source, look)), String::new(), resolution));
        }
        for PendingGraphic {
            start,
            end,
            content,
        } in items
        {
            let (link, size) = match &content {
                Graphic::Picture(target, _, size) => (Some(target.clone()), *size),
                _ => (None, None),
            };
            let themed = matches!(content, Graphic::Mermaid(_) | Graphic::Visual(..));
            let (source, title) = match content {
                Graphic::Visual(kind, text) => (
                    smd_document::render_visual_block_with(&kind, &text, &crate::appearance::Skin::visual_palette())
                        .ok()
                        .map(|svg| Image::Svg(svg.into())),
                    String::from(visual_title(&kind)),
                ),
                Graphic::Svg(svg) => (Some(Image::Svg(svg.into())), String::from(tr("SVG diagram"))),
                Graphic::Mermaid(text) => (
                    smd_document::mermaid::render_with(&text, &crate::appearance::Skin::media_look(true).mermaid().1)
                        .map(|svg| Image::Svg(svg.into())),
                    String::from(tr("Mermaid diagram")),
                ),
                Graphic::Picture(target, alt, _) => (
                    Image::resolve_titled(&self.file, &self.format, &target, &alt),
                    if alt.is_empty() {
                        String::from(tr("Image"))
                    } else {
                        alt
                    },
                ),
                Graphic::Formula(..) | Graphic::Table(_) => unreachable!(),
            };
            placements.push(PictureTarget::Fresh(start, end, link, size));
            let source = source.map(|image| {
                let look = crate::appearance::Skin::media_look(image.is_vector());
                (image, if themed { look.mermaid().0 } else { look })
            });
            pictures.push((
                source,
                title,
                (
                    f64::from(width.clamp(100, MAX_PICTURE_WIDTH)) * density,
                    self.max_height.get() * density,
                ),
            ));
        }
        self.loading_pictures.set(true);
        let mut budget = self.picture_bytes.get();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let output = gio::spawn_blocking(move || {
                pictures
                    .into_iter()
                    .map(|(source, title, (width, height))| {
                        let (source, look) = source?;
                        let start = Instant::now();
                        // SVG diagrams stay vectors (GSK paths), sharp at any
                        // zoom; photos and pixel-processed looks use bitmaps.
                        if let Some(tree) = source.vector_tree(look) {
                            return Some((Rendered::Vector(tree), (source, look), title, start.elapsed()));
                        }
                        let texture = source.themed(width, height, budget.min(PICTURE_BYTES), look)?;
                        budget = budget.saturating_sub(texture_bytes(&texture));
                        // Smaller than asked: the file has no more pixels
                        // (or the budget ran out); asking again is futile.
                        let full = f64::from(texture.width()) + 1.0 < width && f64::from(texture.height()) + 1.0 < height;
                        Some((Rendered::Raster(texture, full), (source, look), title, start.elapsed()))
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            let Some(preview) = weak.upgrade() else {
                return;
            };
            preview.loading_pictures.set(false);
            if let Ok(output) = output {
                let mut progress = false;
                let mut processed_fresh = false;
                for (target, picture) in placements.into_iter().zip(output) {
                    let texture_bytes = picture.as_ref().map_or(0, |result| match &result.0 {
                        Rendered::Raster(texture, _) => texture_bytes(texture),
                        Rendered::Vector(_) => 0,
                    });
                    if let Some(bytes) = preview.picture_bytes.get().checked_sub(texture_bytes) {
                        preview.picture_bytes.set(bytes);
                        progress |= texture_bytes > 0;
                    }
                    match target {
                        PictureTarget::Fresh(start, end, link, size) => {
                            processed_fresh = true;
                            if let Some((rendered, (source, look), title, elapsed)) = picture {
                                let mut cap = if matches!(source, Image::YouTube { .. }) { 560.0 } else { f64::INFINITY };
                                let visual = match rendered {
                                    Rendered::Raster(texture, full) => {
                                        let picture = FormulaTexture::picture(texture);
                                        if full {
                                            picture.mark_full();
                                        }
                                        if source.is_gif() {
                                            picture.animate(source.clone());
                                        }
                                        if preview.picture_scale.get() > 1.0 {
                                            // The presenter fills its region, but a
                                            // bitmap grows at most 2x (no mush).
                                            cap = cap.min(f64::from(picture.intrinsic_width()) * 2.0);
                                        }
                                        picture
                                    }
                                    Rendered::Vector(tree) => {
                                        let size = tree.size();
                                        // Never blow a small diagram up past
                                        // its text scale: labels would dwarf
                                        // the note's own text (as the web
                                        // edition, which never upscales).
                                        cap = (f64::from(size.width()) * 1.25 * preview.font_scale).max(100.0);
                                        if size.width() < size.height() {
                                            cap = cap.min(f64::from(size.width()).max(100.0));
                                        }
                                        cap *= preview.picture_scale.get();
                                        FormulaTexture::vector(crate::formula_texture::VectorTexture::new(
                                            std::rc::Rc::new(tree),
                                            f64::from(size.width()),
                                            f64::from(size.height()),
                                        ))
                                    }
                                };
                                let aspect = f64::from(visual.intrinsic_width())
                                    / f64::from(visual.intrinsic_height().max(1));
                                // `<img width height>`: that size (CSS pixels at
                                // the reading size), never wider than the column.
                                let sized = size.and_then(|size| html_width(size, aspect));
                                if let Some(wanted) = sized {
                                    cap = (wanted * preview.font_scale).max(8.0);
                                }
                                // A small sized picture (a logo, a badge) is drawn
                                // as it is, without the photo frame.
                                visual.set_framed(sized.is_none() || cap >= 200.0);
                                // Lay the picture out at its logical size; the
                                // bitmap carries the extra zoom density.
                                let logical_width = f64::from(width.clamp(100, MAX_PICTURE_WIDTH)).min(cap);
                                let height = (logical_width / aspect).min(preview.max_height.get()).round().max(1.0);
                                visual.resize_picture(((height * aspect).round() as i32).max(1), height as i32);
                                if let Some(at) = preview.insert(&start, &end, &visual, true, 0, false, None) {
                                    if trace {
                                        eprintln!(
                                            "Painted picture {}x{} in {:.2} ms (queued {:.2} ms)",
                                            visual.intrinsic_width(),
                                            visual.intrinsic_height(),
                                            elapsed.as_secs_f64() * 1000.0,
                                            queued.elapsed().as_secs_f64() * 1000.0
                                        );
                                    }
                                    let position = preview.buffer.create_mark(None, &at, false);
                                    let aspect = f64::from(visual.intrinsic_width())
                                        / f64::from(visual.intrinsic_height());
                                    if let Some(reader) = preview
                                        .view
                                        .upgrade()
                                        .and_downcast::<crate::decorations::ReaderView>()
                                    {
                                        reader.attach_picture(&start, &position, &visual);
                                    }
                                    preview.diagrams.borrow_mut().insert(
                                        visual.clone().upcast(),
                                        Picture {
                                            source,
                                            target: link,
                                            look,
                                            title,
                                            position,
                                            visual,
                                            aspect,
                                            cap,
                                        },
                                    );
                                }
                            }
                            preview.buffer.delete_mark(&start);
                            preview.buffer.delete_mark(&end);
                        }
                        PictureTarget::Restore(visual) => {
                            if let Some((Rendered::Raster(texture, full), _, _, _)) = picture {
                                if trace {
                                    eprintln!("Restored an offscreen picture");
                                }
                                if let Some(old) = visual.bitmap() {
                                    preview.picture_bytes.set(preview.picture_bytes.get() + crate::graphics::texture_bytes(&old));
                                }
                                visual.set_bitmap(texture);
                                if full {
                                    visual.mark_full();
                                }
                            }
                        }
                    }
                }
                if progress {
                    if let Some(reader) = preview
                        .view
                        .upgrade()
                        .and_downcast::<crate::decorations::ReaderView>()
                    {
                        reader.keep_jump_visible();
                    }
                }
                // Fresh malformed artwork is removed from the queue. Failed
                // reloads wait for another viewport change instead of spinning.
                if progress || processed_fresh {
                    preview.schedule();
                }
            }
        });
    }

    fn paint(
        &self,
        images: Vec<Option<FormulaImage>>,
        placements: &[(gtk::TextMark, gtk::TextMark, usize, bool, String)],
        snippets: &[MathSnippet],
    ) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let mut budget = self.remaining_bytes.get();
        let textures = formula_paintables(
            &images,
            &view.color(),
            self.font_scale,
            f64::from(view.scale_factor().clamp(2, 4)),
            &mut budget,
            true,
        );
        self.remaining_bytes.set(budget);
        {
            let mut typeset = self.typeset.borrow_mut();
            for (index, entry) in textures.iter().enumerate() {
                if let (Some(entry), Some(snippet)) = (entry, snippets.get(index)) {
                    if typeset.len() < TYPESET_KEPT {
                        typeset.insert(snippet.clone(), entry.clone());
                    }
                }
            }
        }
        let base = view.color();
        for (start, end, index, display, original) in placements {
            let Some(Some((texture, rise))) = textures.get(*index) else {
                continue;
            };
            // Inline maths takes the colour of the text around it.
            let ink = crate::formula_texture::ink_at(&self.buffer.iter_at_mark(start), base);
            let tinted = (!*display).then(|| texture.tinted(&ink, &base)).flatten();
            let texture = tinted.as_ref().unwrap_or(texture);
            let wrap = display.then(|| snippets.get(*index).map(|snippet| (snippet.tex.clone(), base, self.font_scale))).flatten();
            if let Some(position) = self.insert(start, end, texture, *display, *rise, true, wrap) {
                if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
                    reader.retain_formula_source(position, original.clone());
                }
            }
        }
        if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
            reader.keep_jump_visible();
        }
    }

    fn insert(
        &self,
        start: &gtk::TextMark,
        end: &gtk::TextMark,
        texture: &impl IsA<gdk::Paintable>,
        centered: bool,
        rise: i32,
        scroll: bool,
        wrap: Option<(String, gdk::RGBA, f64)>,
    ) -> Option<gtk::TextIter> {
        let mut start = self.buffer.iter_at_mark(start);
        let mut end = self.buffer.iter_at_mark(end);
        if start.offset() < end.offset() {
            // Line spacing, line height and links live in tags; the new
            // character would otherwise start its line without them.
            let tags = start.tags();
            self.buffer.delete(&mut start, &mut end);
            let reader = self
                .view
                .upgrade()
                .and_then(|view| view.downcast::<crate::decorations::ReaderView>().ok());
            match reader.filter(|_| centered && scroll) {
                Some(reader) => {
                    reader.mount_display_formula(&mut start, texture.upcast_ref(), wrap);
                }
                None => self.buffer.insert_paintable(&mut start, texture),
            }
            let first = self.buffer.iter_at_offset(start.offset() - 1);
            for tag in tags {
                self.buffer.apply_tag(&tag, &first, &start);
            }
            // A linked picture (a YouTube card, a badge) keeps its link but
            // not the link's underline under it.
            if crate::links::tags(&first).next().is_some() {
                let table = self.buffer.tag_table();
                let plain = table.lookup("picture-no-underline").unwrap_or_else(|| {
                    let tag = gtk::TextTag::builder()
                        .name("picture-no-underline")
                        .underline(gtk::pango::Underline::None)
                        .build();
                    table.add(&tag);
                    tag
                });
                plain.set_priority(table.size() - 1);
                self.buffer.apply_tag(&plain, &first, &start);
            }
            if centered {
                self.buffer
                    .apply_tag_by_name("display-graphic", &first, &start);
            } else if rise != 0 {
                let mut tags = self.baseline_tags.borrow_mut();
                let tag = tags.entry(rise).or_insert_with(|| {
                    let tag = gtk::TextTag::builder().rise(rise).build();
                    self.buffer.tag_table().add(&tag);
                    tag
                });
                self.buffer.apply_tag(tag, &first, &start);
            }
            return Some(first);
        }
        None
    }

    /// `edit(target, occurrence, action)` replaces or removes the note's
    /// own image link; `occurrence` counts earlier pictures of that target.
    /// The picture drawn by `paintable`: its source and look, for copying.
    pub(super) fn picture_media(&self, paintable: &gdk::Paintable) -> Option<(Image, Look)> {
        self.diagrams.borrow().get(paintable).map(|picture| (picture.source.clone(), picture.look))
    }

    pub fn open_diagram(
        &self,
        root: &gtk::Overlay,
        x: f64,
        y: f64,
        edit: impl Fn(&str, usize, &'static str) + 'static,
    ) -> bool {
        let Some(view) = self.view.upgrade() else {
            return false;
        };
        let Some(iter) = crate::links::iter_at(&view, x, y) else {
            return false;
        };
        let Some(paintable) = iter.paintable() else {
            return false;
        };
        // A picture inside a link (a YouTube card) follows the link.
        if crate::links::href_at(&iter).is_some() {
            return false;
        }
        let current = self.diagrams.borrow();
        let Some(picture) = current.get(&paintable) else {
            return false;
        };
        // Vector diagrams keep no bitmap; the viewer draws the same
        // paintable until its own sharper zoom texture is ready.
        let image: gdk::Paintable = match picture.visual.bitmap() {
            Some(bitmap) => bitmap.upcast(),
            None => picture.visual.clone().upcast(),
        };
        let edit = picture.target.clone().map(|target| {
            let at = self.buffer.iter_at_mark(&picture.position).offset();
            let occurrence = current
                .values()
                .filter(|other| {
                    other.target.as_deref() == Some(target.as_str())
                        && self.buffer.iter_at_mark(&other.position).offset() < at
                })
                .count();
            Rc::new(move |action: &'static str| edit(&target, occurrence, action)) as Rc<dyn Fn(&'static str)>
        });
        crate::diagram_viewer::present(
            root,
            image,
            picture.source.clone(),
            picture.look,
            &picture.title,
            edit,
        );
        true
    }
}

/// The width an `<img width height>` asks for, given the picture's aspect.
fn html_width(size: PictureSize, aspect: f64) -> Option<f64> {
    match size {
        (Some(width), _) => Some(f64::from(width)),
        (None, Some(height)) if aspect.is_finite() && aspect > 0.0 => Some(f64::from(height) * aspect),
        _ => None,
    }
}

pub(super) const MATH_SCALE: f64 = 1.19;

/// Typeset formulas a page keeps for its next render.
const TYPESET_KEPT: usize = 600;

pub(super) fn formula_paintables(
    images: &[Option<FormulaImage>],
    color: &gdk::RGBA,
    scale: f64,
    density: f64,
    budget: &mut u32,
    bleed: bool,
) -> Vec<Option<(crate::formula_texture::FormulaTexture, i32)>> {
    let ink = format!(
        "#{:02x}{:02x}{:02x}",
        (color.red() * 255.0) as u8,
        (color.green() * 255.0) as u8,
        (color.blue() * 255.0) as u8
    );
    images
        .iter()
        .map(|image| {
            let image = image.as_ref()?;
            let svg = image.svg.replace("#000000", &ink);
            // KaTeX in the Qt reader sets math at 1.21em; the engine's output
            // measures about 1.19x smaller at the same reading size.
            let scale = scale * MATH_SCALE;
            // Display maths scrolls sideways, so only absurd widths are capped.
            let width = (image.width * scale).min(8000.0);
            let height = (image.height * scale).min(520.0);
            // Keep formulas as vectors: rasterised on draw at the current
            // zoom, so they never run out of a bitmap budget or blur.
            let _ = (density, &budget);
            let tree = usvg::Tree::from_str(&svg, &local_svg_options()).ok()?;
            let fit = (width / f64::from(tree.size().width())).min(height / f64::from(tree.size().height()));
            let (width, height) = (f64::from(tree.size().width()) * fit, f64::from(tree.size().height()) * fit);
            let vector = crate::formula_texture::VectorTexture::new(std::rc::Rc::new(tree), width, height);
            vector.keep_source(svg.into());
            let paintable = crate::formula_texture::FormulaTexture::vector(vector);
            // Only black ink: a formula with `\color` keeps its own colours.
            static HEX: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"#[0-9a-fA-F]{6}\b").unwrap());
            paintable.set_monochrome(HEX.find_iter(&image.svg).all(|found| found.as_str() == "#000000"));
            let rise = image.baseline.map_or(0, |baseline| {
                let full = f64::from(paintable.intrinsic_height());
                let descent = (1.0 - baseline / image.height).clamp(0.0, 1.0);
                let pixels = descent * full;
                // Compensate for the optical difference between the body and math fonts.
                let lift = 0.75 * scale - pixels;
                // Subscripts, hats and parentheses that reach a little past
                // the text's line box sit in the leading, as KaTeX's do in the
                // Qt reader, instead of making that one line taller.
                let em = scale / MATH_SCALE * crate::fonts::DEFAULT_SIZE;
                let below = -lift;
                let above = full - below;
                // A table cell clips at its own edges, so there the row grows.
                // KaTeX's line box holds the whole formula, so tall ones (fractions,
                // integrals) grow their line; only a hair may reach into the
                // leading. A larger allowance let neighbouring fractions overlap.
                let limit = if bleed { 0.05 * em } else { 0.0 };
                let mut top = (above - 1.0 * em).clamp(0.0, limit);
                let mut bottom = (below - 0.38 * em).clamp(0.0, limit);
                // A formula taller than the text (a fraction, an integral)
                // keeps a little air on the side it grows: two such lines in
                // a row would otherwise touch (about 2 px each side at 100%,
                // so 4 px between them). Ordinary lines are left alone.
                let air = 0.13 * em;
                if above - 1.0 * em > limit + 0.5 {
                    top = -air;
                }
                if below - 0.38 * em > limit + 0.5 {
                    bottom = -air;
                }
                paintable.set_bleed(top, bottom);
                ((lift + bottom) * 2.0).round() as i32 * (pango::SCALE / 2)
            });
            Some((paintable, rise))
        })
        .collect()
}

/// Pictures follow the zoom up to 8x device pixels (300% on a 2x screen,
/// say); a bitmap still never exceeds its file's pixels or PICTURE_BYTES.
fn picture_density_cap() -> f64 {
    8.0
}

fn texture_bytes(texture: &gdk::Texture) -> u32 {
    texture.width() as u32 * texture.height() as u32 * 4
}

pub(crate) fn raster_texture(
    svg: &str,
    max_width: f64,
    max_height: f64,
    diagram: bool,
    budget: u32,
) -> Option<gdk::Texture> {
    if svg.len() > 1_000_000 || max_width <= 0.0 || max_height <= 0.0 {
        return None;
    }
    let tree = if diagram {
        SVG_OPTIONS.with(|options| usvg::Tree::from_str(svg, options))
    } else {
        usvg::Tree::from_str(svg, &local_svg_options())
    }
    .ok()?;
    let size = tree.size();
    let scale = (max_width / f64::from(size.width()))
        .min(max_height / f64::from(size.height()))
        .min(if diagram {
            (f64::from(budget) / (4.0 * f64::from(size.width()) * f64::from(size.height()))).sqrt()
                * 0.98
        } else {
            f64::INFINITY
        })
        .min(if diagram { 12.0 } else { 8.0 }) as f32;
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let bytes = width * height * 4;
    if bytes > budget {
        return None;
    }
    let mut pixels = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let buffer = glib::Bytes::from_owned(pixels.take());
    Some(
        gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &buffer,
            width as usize * 4,
        )
        .upcast(),
    )
}

/// Parse a diagram SVG with the system font fallbacks used for rendering.
pub(crate) fn diagram_tree(svg: &str) -> Option<usvg::Tree> {
    if svg.len() > 1_000_000 {
        return None;
    }
    SVG_OPTIONS.with(|options| usvg::Tree::from_str(svg, options)).ok()
}

/// A display formula's SVG drawn at the reading `scale`, as
/// `formula_paintables` does but without its height cap: a formula broken
/// onto several lines is as tall as it needs to be, never shrunk.
pub(super) fn display_paintable(svg: &str, width: f64, height: f64, color: &gdk::RGBA, scale: f64) -> Option<crate::formula_texture::FormulaTexture> {
    let ink = format!("#{:02x}{:02x}{:02x}", (color.red() * 255.0) as u8, (color.green() * 255.0) as u8, (color.blue() * 255.0) as u8);
    let svg = svg.replace("#000000", &ink);
    let tree = usvg::Tree::from_str(&svg, &local_svg_options()).ok()?;
    let scale = scale * MATH_SCALE;
    // `width`/`height` in points, as `formula_paintables` measures them.
    let (width, height) = (width * scale, height * scale);
    let vector = crate::formula_texture::VectorTexture::new(std::rc::Rc::new(tree), width, height);
    let monochrome = svg.matches('#').count() == svg.matches(ink.as_str()).count();
    vector.keep_source(svg.into());
    let paintable = crate::formula_texture::FormulaTexture::vector(vector);
    paintable.set_monochrome(monochrome);
    Some(paintable)
}

fn local_svg_options() -> usvg::Options<'static> {
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options
}

thread_local! {
    static SVG_OPTIONS: usvg::Options<'static> = {
        let mut options = local_svg_options();
        let database = options.fontdb_mut();
        database.load_system_fonts();
        // The reader's own faces, as in the Qt reader: diagrams written for
        // Manrope (and labels with arrows the system sans lacks) keep their
        // look instead of falling back glyph-by-glyph to a monospace font.
        let _ = database.load_font_file(crate::fonts::bundled_manrope());
        for path in crate::fonts::library_paths() {
            let _ = database.load_font_file(path);
        }
        // Generic families as fontconfig resolves them, so unstyled SVG text
        // matches a browser instead of landing on a symbol font.
        let pick = |database: &resvg::usvg::fontdb::Database, generic: &str, fallbacks: &[&str]| {
            let configured = std::process::Command::new("fc-match")
                .args(["-f", "%{family[0]}", generic])
                .output()
                .ok()
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .filter(|family| !family.trim().is_empty());
            configured
                .into_iter()
                .chain(fallbacks.iter().map(|family| (*family).to_owned()))
                .find(|family| {
                    database.faces().any(|face| face.families.iter().any(|(name, _)| name == family))
                })
        };
        let serif = pick(database, "serif", &["Noto Serif", "DejaVu Serif", "Liberation Serif"]);
        let sans = pick(database, "sans-serif", &["Noto Sans", "DejaVu Sans", "Liberation Sans"]);
        let mono = pick(database, "monospace", &["Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"]);
        if let Some(family) = &serif {
            database.set_serif_family(family.clone());
        }
        if let Some(family) = &sans {
            database.set_sans_serif_family(family.clone());
        }
        if let Some(family) = mono {
            database.set_monospace_family(family);
        }
        // Missing glyphs (≈, ⇔, →) come from a matching proportional sans
        // or a math/symbol face, never from a coding font (resvg's default
        // takes the first face that has the glyph, often a Nerd monospace).
        options.font_resolver.select_fallback = Box::new(|c, used, database| {
            const PREFERRED: [&str; 11] = [
                "Manrope", "Noto Sans", "Open Sans", "Roboto", "Adwaita Sans", "Source Sans 3",
                "Liberation Sans", "DejaVu Sans", "Noto Sans Math", "Noto Sans Symbols", "Noto Sans Symbols 2",
            ];
            let base = used.first().and_then(|id| database.face(*id)).map(|face| (face.style, face.weight));
            let covers = |database: &resvg::usvg::fontdb::Database, id, c: char| {
                database
                    .with_face_data(id, |data, index| {
                        ttf_parser::Face::parse(data, index).ok().and_then(|face| face.glyph_index(c)).is_some()
                    })
                    .unwrap_or(false)
            };
            let coding = |face: &resvg::usvg::fontdb::FaceInfo| {
                face.monospaced
                    || face.families.iter().any(|(name, _)| {
                        let name = name.to_ascii_lowercase();
                        name.contains("mono") || name.contains("nerd") || name.contains("code") || name.ends_with(" nf")
                    })
            };
            // Rank faces without touching their files, then read glyph
            // tables in rank order until one has the character.
            let (style, weight) = base.unwrap_or((resvg::usvg::fontdb::Style::Normal, resvg::usvg::fontdb::Weight::NORMAL));
            let mut ranked: Vec<_> = database
                .faces()
                .filter(|face| !used.contains(&face.id) && !coding(face))
                .map(|face| {
                    let rank = face
                        .families
                        .iter()
                        .filter_map(|(name, _)| PREFERRED.iter().position(|preferred| preferred == name))
                        .min()
                        .unwrap_or(PREFERRED.len());
                    ((rank, u16::from(face.style != style), face.weight.0.abs_diff(weight.0)), face.id)
                })
                .collect();
            ranked.sort_by_key(|(key, _)| *key);
            let database: &resvg::usvg::fontdb::Database = database;
            ranked.into_iter().map(|(_, id)| id).find(|&id| covers(database, id, c))
        });
        // An SVG drawn as an image defaults to the browser's serif face.
        options.font_family = serif.or(sans).unwrap_or_else(|| "serif".to_owned());
        options
    };
}

impl Drop for GraphicsPreview {
    fn drop(&mut self) {
        if let Some(process) = self.process.take() {
            process.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine that fails its first `failures` jobs (as one killed by the
    /// watchdog on a busy machine), then draws a square per formula.
    fn flaky_engine(failures: u32) -> PathBuf {
        // A folder of its own per call: no other run shares its count.
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("supermd-flaky-engine-{}-{call}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("count"));
        let engine = dir.join("smd-engine");
        std::fs::write(
            &engine,
            format!(
                r##"#!/bin/sh
dir=$(dirname "$0"); n=$(cat "$dir/count" 2>/dev/null || echo 0); echo $((n+1)) > "$dir/count"
input=$(cat)
[ "$n" -lt {failures} ] && exit 1
count=$(printf '%s' "$input" | grep -o '"tex"' | wc -l)
printf '['; i=0
while [ $i -lt $count ]; do
  [ $i -gt 0 ] && printf ','
  printf '{{"width":10,"height":10,"baseline":8,"svg":"<svg xmlns=\\"http://www.w3.org/2000/svg\\" width=\\"10\\" height=\\"10\\"><rect width=\\"10\\" height=\\"10\\" fill=\\"#000000\\"/></svg>"}}'
  i=$((i+1))
done
printf ']'
"##
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        engine
    }

    fn typeset(buffer: &gtk::TextBuffer) -> usize {
        let mut iter = buffer.start_iter();
        let mut count = 0;
        loop {
            count += usize::from(iter.paintable().is_some());
            if !iter.forward_char() {
                return count;
            }
        }
    }

    fn wait_until(condition: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
        condition()
    }

    #[gtk::test]
    fn a_restored_session_of_six_tabs_never_keeps_raw_latex() {
        // Earlier tests on this thread may have left typesetting behind.
        assert!(wait_until(|| crate::formula_job::load() == (0, 0)), "typesetting still busy: {:?}", crate::formula_job::load());
        let engine = flaky_engine(3);
        let runs = engine.with_file_name("count");
        std::env::set_var("SUPERMD_ENGINE_PATH", &engine);
        const FORMULAS: usize = 30;
        let stack = gtk::Stack::new();
        let window = gtk::Window::builder().default_width(700).default_height(500).child(&stack).build();
        let tabs: Vec<_> = (0..6)
            .map(|tab| {
                let view = crate::decorations::ReaderView::new();
                let buffer = view.buffer();
                let mut text = String::new();
                let mut graphics = Vec::new();
                for index in 0..FORMULAS {
                    text.push_str("Prose before ");
                    let tex = format!("x_{{{tab}}}^{{{index}}}");
                    let start = text.chars().count() as i32;
                    text.push_str(&tex);
                    graphics.push(GraphicRange {
                        start,
                        end: text.chars().count() as i32,
                        content: Graphic::Formula(MathSnippet { tex: tex.clone(), display: false }, format!("${tex}$")),
                    });
                    text.push_str(" and after.\n");
                }
                buffer.set_text(&text);
                let pane = gtk::ScrolledWindow::builder().child(&view).build();
                stack.add_named(&pane, Some(&tab.to_string()));
                let preview = GraphicsPreview::new(
                    view.upcast_ref(),
                    &buffer,
                    graphics,
                    gio::File::for_path("/nonexistent/note.md"),
                    note::Format::Markdown { utf8_bom: false },
                    crate::fonts::DEFAULT_SIZE,
                )
                .unwrap();
                (pane, buffer, preview)
            })
            .collect();
        // Every preview found the stub engine (none dropped its formulas).
        assert!(tabs.iter().all(|(_, _, preview)| preview.engine.as_deref() == Some(engine.as_path())), "engine not found at {engine:?}");
        // The session's active tab is shown; the others are restored behind it.
        stack.set_visible_child(&tabs[4].0);
        window.present();
        // Typesetting starts from what is on screen: wait until the page is.
        let shown = |pane: &gtk::ScrolledWindow| {
            pane.child().is_some_and(|view| view.is_mapped() && view.height() > 0)
        };
        assert!(wait_until(|| shown(&tabs[4].0)), "the window never showed its page");
        for (_, _, preview) in &tabs {
            preview.schedule();
        }
        let state = |preview: &Rc<GraphicsPreview>| {
            format!(
                "pending {}, failures {}, running {}, retry in {:?}",
                preview.pending.borrow().len(),
                preview.failures.get(),
                preview.process.borrow().is_some(),
                preview.retry_at.get().map(|at| at.saturating_duration_since(Instant::now())),
            )
        };
        // The visible tab typesets first, through the failed jobs.
        assert!(
            wait_until(|| typeset(&tabs[4].1) == FORMULAS),
            "visible tab kept raw LaTeX: {} of {FORMULAS} typeset (jobs waiting, running: {:?}; engine runs: {:?}; {})",
            typeset(&tabs[4].1),
            crate::formula_job::load(),
            std::fs::read_to_string(&runs).ok(),
            state(&tabs[4].2),
        );
        assert!(tabs.iter().enumerate().filter(|(index, _)| *index != 4).all(|(_, tab)| typeset(&tab.1) == 0));
        // Background tabs typeset when they are shown.
        for (index, (pane, buffer, preview)) in tabs.iter().enumerate() {
            stack.set_visible_child(pane);
            assert!(wait_until(|| shown(pane)), "tab {index} never showed");
            preview.schedule();
            assert!(
                wait_until(|| typeset(buffer) == FORMULAS),
                "tab {index} kept raw LaTeX: {} of {FORMULAS} typeset ({})",
                typeset(buffer),
                state(preview),
            );
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            assert!(!text.contains("x_{"), "tab {index} shows TeX source");
        }
        window.destroy();
    }
}
