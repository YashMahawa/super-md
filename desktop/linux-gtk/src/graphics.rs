use crate::engine_path;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use resvg::{tiny_skia, usvg};
use smd_document::{FormulaImage, MathSnippet};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub enum Graphic {
    Formula(MathSnippet),
    Svg(String),
    Mermaid(String),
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
    diagrams: RefCell<HashMap<gdk::Paintable, Rc<str>>>,
    scheduled: Cell<bool>,
    remaining_bytes: Cell<u32>,
}

impl GraphicsPreview {
    pub fn new(
        view: &gtk::TextView,
        buffer: &gtk::TextBuffer,
        graphics: Vec<GraphicRange>,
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
            diagrams: RefCell::new(HashMap::new()),
            scheduled: Cell::new(false),
            remaining_bytes: Cell::new(28 * 1024 * 1024),
        }))
    }

    pub fn schedule(self: &Rc<Self>) {
        if self.process.borrow().is_some()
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
        let (last, _) = view.line_at_y(viewport.y() + viewport.height().saturating_mul(2));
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
                "Graphics viewport {}–{}, offsets {}–{}: {} math, {} SVG",
                viewport.y(),
                viewport.y() + viewport.height(),
                first.offset(),
                last.offset(),
                batch.len(),
                diagrams.len()
            );
        }
        let rendered_diagrams = !diagrams.is_empty();
        for item in diagrams {
            let (svg, max_width) = match item.content {
                Graphic::Svg(svg) => (Some(svg), 980),
                Graphic::Mermaid(source) => {
                    let ink = view.style_context().color();
                    let light_text =
                        0.2126 * ink.red() + 0.7152 * ink.green() + 0.0722 * ink.blue() >= 0.5;
                    (smd_document::mermaid::render(&source, light_text), 720)
                }
                Graphic::Formula(_) => unreachable!(),
            };
            if let Some(svg) = svg {
                let width = f64::from((view.width() - 88).clamp(100, max_width));
                if let Some(texture) = self.texture(&svg, width, 700.0, true) {
                    self.insert(&item.start, &item.end, &texture, true);
                    self.diagrams
                        .borrow_mut()
                        .insert(texture.clone().upcast(), Rc::from(svg));
                    if trace {
                        eprintln!("Painted SVG {}×{}", texture.width(), texture.height());
                    }
                }
            }
            self.buffer.delete_mark(&item.start);
            self.buffer.delete_mark(&item.end);
        }
        let Some(engine) = self.engine.as_ref().filter(|_| !batch.is_empty()) else {
            if rendered_diagrams {
                self.schedule();
            }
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

    fn paint(
        &self,
        images: Vec<FormulaImage>,
        placements: &[(gtk::TextMark, gtk::TextMark, usize, bool)],
    ) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let color = view.style_context().color();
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
                self.texture(&svg, image.width.min(760.0), image.height.min(320.0), false)
            })
            .collect();
        for (start, end, index, display) in placements {
            let Some(Some(texture)) = textures.get(*index) else {
                continue;
            };
            self.insert(start, end, texture, *display);
        }
    }

    fn insert(
        &self,
        start: &gtk::TextMark,
        end: &gtk::TextMark,
        texture: &gdk::Texture,
        centered: bool,
    ) {
        let mut start = self.buffer.iter_at_mark(start);
        let mut end = self.buffer.iter_at_mark(end);
        if start.offset() < end.offset() {
            self.buffer.delete(&mut start, &mut end);
            self.buffer.insert_paintable(&mut start, texture);
            if centered {
                let first = self.buffer.iter_at_offset(start.offset() - 1);
                self.buffer
                    .apply_tag_by_name("display-graphic", &first, &start);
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
        let bytes = (texture.width() * texture.height() * 4) as u32;
        self.remaining_bytes.set(self.remaining_bytes.get() - bytes);
        Some(texture)
    }

    pub fn open_diagram(&self, parent: &impl IsA<gtk::Window>, x: f64, y: f64) -> bool {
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
        let Some(svg) = self.diagrams.borrow().get(&paintable).cloned() else {
            return false;
        };
        let base_width = f64::from(paintable.intrinsic_width());
        let base_height = f64::from(paintable.intrinsic_height());
        let picture = gtk::Picture::for_paintable(&paintable);
        picture.set_can_shrink(false);
        picture.set_halign(gtk::Align::Center);
        picture.set_valign(gtk::Align::Center);
        picture.set_margin_top(24);
        picture.set_margin_bottom(24);
        picture.set_margin_start(24);
        picture.set_margin_end(24);
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&picture)
            .vexpand(true)
            .hexpand(true)
            .build();
        let value = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.5, 2.0, 0.05);
        value.set_value(1.0);
        value.set_draw_value(true);
        value.set_format_value_func(|_, zoom| format!("{:.0}%", zoom * 100.0));
        value.set_hexpand(true);
        let label = gtk::Label::new(Some("Zoom"));
        label.set_mnemonic_widget(Some(&value));
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        controls.add_css_class("diagram-zoom");
        controls.append(&label);
        controls.append(&value);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layout.append(&scrolled);
        layout.append(&controls);
        let chrome = adw::ToolbarView::new();
        let bar = adw::HeaderBar::new();
        bar.set_title_widget(Some(&adw::WindowTitle::new("Diagram", "")));
        chrome.add_top_bar(&bar);
        chrome.set_content(Some(&layout));
        let frame = adw::Window::builder()
            .title("Diagram")
            .modal(true)
            .transient_for(parent)
            .default_width(1000)
            .default_height(780)
            .content(&chrome)
            .build();
        let keys = gtk::EventControllerKey::new();
        let dialog = frame.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.close();
                }
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        frame.add_controller(keys);
        let pending = Rc::new(RefCell::new(None::<glib::SourceId>));
        let target = picture.downgrade();
        value.connect_value_changed(move |scale| {
            if let Some(timer) = pending.take() {
                timer.remove();
            }
            let zoom = scale.value();
            let target = target.clone();
            let svg = svg.clone();
            let current = pending.clone();
            pending.replace(Some(glib::timeout_add_local_once(
                Duration::from_millis(45),
                move || {
                    current.take();
                    if let Some(picture) = target.upgrade() {
                        if let Some(image) = raster_texture(
                            &svg,
                            base_width * zoom,
                            base_height * zoom,
                            true,
                            16 * 1024 * 1024,
                        ) {
                            picture.set_paintable(Some(&image));
                        }
                    }
                },
            )));
        });
        frame.present();
        true
    }
}

fn raster_texture(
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
        .min(if diagram { 4.0 } else { 1.0 }) as f32;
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
