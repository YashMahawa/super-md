use crate::{assets::Image, engine_path, note};
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use resvg::{tiny_skia, usvg};
use smd_document::{FormulaImage, MathSnippet};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub enum Graphic {
    Formula(MathSnippet),
    Svg(String),
    Mermaid(String),
    Picture(String, String),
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

pub struct GraphicsPreview {
    view: glib::WeakRef<gtk::TextView>,
    buffer: gtk::TextBuffer,
    pending: RefCell<Vec<PendingGraphic>>,
    engine: Option<PathBuf>,
    process: RefCell<Option<gio::Subprocess>>,
    loading_pictures: Cell<bool>,
    file: gio::File,
    format: note::Format,
    diagrams: RefCell<HashMap<gdk::Paintable, (Image, String)>>,
    baseline_tags: RefCell<HashMap<i32, gtk::TextTag>>,
    scheduled: Cell<bool>,
    remaining_bytes: Cell<u32>,
    font_scale: f64,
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
            .filter(|item| engine.is_some() || !matches!(item.content, Graphic::Formula(_)))
            .map(|item| PendingGraphic {
                start: buffer.create_mark(None, &buffer.iter_at_offset(item.start), false),
                end: buffer.create_mark(None, &buffer.iter_at_offset(item.end), true),
                content: item.content,
            })
            .collect();
        Some(Rc::new(Self {
            view: view.downgrade(),
            buffer: buffer.clone(),
            pending: RefCell::new(pending),
            engine,
            process: RefCell::new(None),
            loading_pictures: Cell::new(false),
            file,
            format,
            diagrams: RefCell::new(HashMap::new()),
            baseline_tags: RefCell::new(HashMap::new()),
            scheduled: Cell::new(false),
            remaining_bytes: Cell::new(28 * 1024 * 1024),
            font_scale: font_size / crate::fonts::DEFAULT_SIZE,
        }))
    }

    pub fn schedule(self: &Rc<Self>) {
        if self.process.borrow().is_some()
            || self.loading_pictures.get()
            || self.pending.borrow().is_empty()
            || self.remaining_bytes.get() == 0
            || self.scheduled.replace(true)
        {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(32), move || {
            if let Some(preview) = weak.upgrade() {
                preview.scheduled.set(false);
                preview.render_visible();
            }
        });
    }

    fn render_visible(self: &Rc<Self>) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if !view.is_mapped() {
            return;
        }
        let viewport = view.visible_rect();
        if viewport.height() == 0 {
            return;
        }
        let (first, _) = view.line_at_y(viewport.y().saturating_sub(viewport.height() / 2).max(0));
        let (mut last, _) = view.line_at_y(viewport.y() + viewport.height().saturating_mul(2));
        // Immediately after a tab maps GTK can report the buffer end before
        // laying out the actual viewport. Bound ahead-of-view decoding.
        let line_limit = first.line() + (viewport.height() / 7).clamp(80, 260);
        if last.line() > line_limit {
            if let Some(iter) = self.buffer.iter_at_line(line_limit) {
                last = iter;
            }
        }
        let mut batch = Vec::new();
        let mut indices = HashMap::new();
        let mut placements = Vec::new();
        let mut diagrams = Vec::new();
        let pending = self.pending.take();
        let mut remaining = Vec::with_capacity(pending.len());
        for item in pending {
            let position = self.buffer.iter_at_mark(&item.start).offset();
            if position < first.offset() || position > last.offset() {
                remaining.push(item);
                continue;
            }
            let Graphic::Formula(formula) = &item.content else {
                if diagrams.len() < 2 {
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
                if batch.len() >= 24 {
                    remaining.push(item);
                    continue;
                }
                let index = batch.len();
                indices.insert(formula.clone(), index);
                batch.push(formula.clone());
                index
            };
            placements.push((item.start, item.end, index, formula.display));
        }
        self.pending.replace(remaining);
        let trace = std::env::var_os("SUPERMD_TRACE_GRAPHICS").is_some();
        if trace {
            eprintln!(
                "Graphics viewport {}–{}, offsets {}–{}: {} math, {} pictures",
                viewport.y(),
                viewport.y() + viewport.height(),
                first.offset(),
                last.offset(),
                batch.len(),
                diagrams.len()
            );
        }
        if !diagrams.is_empty() {
            self.load_pictures(diagrams, &view, trace);
        }
        let Some(engine) = self.engine.as_ref().filter(|_| !batch.is_empty()) else {
            return;
        };
        let Some(input) = serde_json::to_string(&batch).ok() else {
            return;
        };
        let Ok(process) = gio::Subprocess::newv(
            &[engine.as_os_str(), OsStr::new("formula-images-json")],
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_PIPE
                | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            self.pending.borrow_mut().clear();
            return;
        };
        self.process.replace(Some(process.clone()));
        let watchdog = process.clone();
        let timeout =
            glib::timeout_add_local_once(Duration::from_secs(10), move || watchdog.force_exit());
        let weak = Rc::downgrade(self);
        let completed = process.clone();
        process.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |result| {
            if let Some(source) = glib::MainContext::default().find_source_by_id(&timeout) {
                source.destroy();
            }
            let Some(preview) = weak.upgrade() else {
                return;
            };
            preview.process.take();
            if completed.is_successful() {
                if let Ok((Some(output), _)) = result {
                    if let Ok(images) = serde_json::from_str::<Vec<FormulaImage>>(&output) {
                        if trace {
                            eprintln!("Received {} native formula images", images.len());
                        }
                        preview.paint(images, &placements);
                    }
                }
            } else if trace {
                eprintln!("Native formula batch failed");
            }
            for (start, end, _, _) in placements {
                preview.buffer.delete_mark(&start);
                preview.buffer.delete_mark(&end);
            }
            preview.schedule();
        });
    }

    fn load_pictures(
        self: &Rc<Self>,
        items: Vec<PendingGraphic>,
        view: &gtk::TextView,
        trace: bool,
    ) {
        let ink = view.color();
        let light_text = 0.2126 * ink.red() + 0.7152 * ink.green() + 0.0722 * ink.blue() >= 0.5;
        let width = view.width() - view.left_margin() - view.right_margin();
        let queued = Instant::now();
        let mut placements = Vec::with_capacity(items.len());
        let mut pictures = Vec::with_capacity(items.len());
        for PendingGraphic {
            start,
            end,
            content,
        } in items
        {
            let (source, title, max_width) = match content {
                Graphic::Svg(svg) => (
                    Some(Image::Svg(svg.into())),
                    String::from("SVG diagram"),
                    980,
                ),
                Graphic::Mermaid(text) => {
                    let source = smd_document::mermaid::render(&text, light_text)
                        .map(|svg| Image::Svg(svg.into()));
                    (source, String::from("Mermaid diagram"), 720)
                }
                Graphic::Picture(target, alt) => (
                    Image::resolve(&self.file, &self.format, &target),
                    if alt.is_empty() {
                        String::from("Image")
                    } else {
                        alt
                    },
                    980,
                ),
                Graphic::Formula(_) => unreachable!(),
            };
            placements.push((start, end));
            pictures.push((source, title, f64::from(width.clamp(100, max_width))));
        }
        self.loading_pictures.set(true);
        let mut budget = self.remaining_bytes.get();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let output = gio::spawn_blocking(move || {
                pictures
                    .into_iter()
                    .map(|(source, title, width)| {
                        let source = source?;
                        let start = Instant::now();
                        let texture = source.texture(width, 700.0, budget)?;
                        budget = budget.saturating_sub(texture_bytes(&texture));
                        Some((texture, source, title, start.elapsed()))
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            let Some(preview) = weak.upgrade() else {
                return;
            };
            preview.loading_pictures.set(false);
            if let Ok(output) = output {
                for ((start, end), picture) in placements.iter().zip(output) {
                    if let Some((texture, source, title, elapsed)) = picture {
                        if preview.reserve_texture(&texture) {
                            preview.insert(start, end, &texture, true, 0);
                            if trace {
                                eprintln!(
                                    "Painted picture {}x{} in {:.2} ms (queued {:.2} ms)",
                                    texture.width(),
                                    texture.height(),
                                    elapsed.as_secs_f64() * 1000.0,
                                    queued.elapsed().as_secs_f64() * 1000.0
                                );
                            }
                            preview
                                .diagrams
                                .borrow_mut()
                                .insert(texture.upcast(), (source, title));
                        }
                    }
                }
            }
            for (start, end) in placements {
                preview.buffer.delete_mark(&start);
                preview.buffer.delete_mark(&end);
            }
            preview.schedule();
        });
    }

    fn paint(
        &self,
        images: Vec<FormulaImage>,
        placements: &[(gtk::TextMark, gtk::TextMark, usize, bool)],
    ) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let color = view.color();
        let ink = format!(
            "#{:02x}{:02x}{:02x}",
            (color.red() * 255.0) as u8,
            (color.green() * 255.0) as u8,
            (color.blue() * 255.0) as u8
        );
        let textures: Vec<_> = images
            .iter()
            .map(|image| {
                let svg = image.svg.replace("#000000", &ink);
                let width = (image.width * self.font_scale).min(1200.0);
                let height = (image.height * self.font_scale).min(520.0);
                let density = f64::from(view.scale_factor().clamp(2, 4));
                let (texture, density) = self
                    .texture(&svg, width * density, height * density, false)
                    .map(|texture| (texture, density))
                    .or_else(|| {
                        self.texture(&svg, width, height, false)
                            .map(|texture| (texture, 1.0))
                    })?;
                let paintable = crate::formula_texture::FormulaTexture::new(texture, density);
                let rise = image.baseline.map_or(0, |baseline| {
                    let descent = (1.0 - baseline / image.height).clamp(0.0, 1.0);
                    let pixels = descent * f64::from(paintable.intrinsic_height());
                    // The reader font and the typesetter use different glyph outlines.
                    // Lift the formula slightly while retaining its measured descent.
                    ((0.75 * self.font_scale - pixels) * 2.0).round() as i32 * (pango::SCALE / 2)
                });
                Some((paintable, rise))
            })
            .collect();
        for (start, end, index, display) in placements {
            let Some(Some((texture, rise))) = textures.get(*index) else {
                continue;
            };
            self.insert(start, end, texture, *display, *rise);
        }
    }

    fn insert(
        &self,
        start: &gtk::TextMark,
        end: &gtk::TextMark,
        texture: &impl IsA<gdk::Paintable>,
        centered: bool,
        rise: i32,
    ) {
        let mut start = self.buffer.iter_at_mark(start);
        let mut end = self.buffer.iter_at_mark(end);
        if start.offset() < end.offset() {
            self.buffer.delete(&mut start, &mut end);
            self.buffer.insert_paintable(&mut start, texture);
            let first = self.buffer.iter_at_offset(start.offset() - 1);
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
        }
    }

    fn texture(
        &self,
        svg: &str,
        max_width: f64,
        max_height: f64,
        diagram: bool,
    ) -> Option<gdk::Texture> {
        let texture = raster_texture(
            svg,
            max_width,
            max_height,
            diagram,
            self.remaining_bytes.get(),
        )?;
        self.reserve_texture(&texture).then_some(texture)
    }

    fn reserve_texture(&self, texture: &gdk::Texture) -> bool {
        let Some(remaining) = self
            .remaining_bytes
            .get()
            .checked_sub(texture_bytes(texture))
        else {
            return false;
        };
        self.remaining_bytes.set(remaining);
        true
    }

    pub fn open_diagram(&self, root: &gtk::Overlay, x: f64, y: f64) -> bool {
        let Some(view) = self.view.upgrade() else {
            return false;
        };
        let (x, y) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let Some((iter, _)) = view.iter_at_position(x, y) else {
            return false;
        };
        let Some(paintable) = iter.paintable() else {
            return false;
        };
        let Some((source, title)) = self.diagrams.borrow().get(&paintable).cloned() else {
            return false;
        };
        crate::diagram_viewer::present(root, paintable, source, &title);
        true
    }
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
        .min(if diagram { 4.0 } else { 8.0 }) as f32;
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

fn local_svg_options() -> usvg::Options<'static> {
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options
}

thread_local! {
    static SVG_OPTIONS: usvg::Options<'static> = {
        let mut options = local_svg_options();
        options.fontdb_mut().load_system_fonts();
        options
    };
}

impl Drop for GraphicsPreview {
    fn drop(&mut self) {
        if let Some(process) = self.process.take() {
            process.force_exit();
        }
    }
}
