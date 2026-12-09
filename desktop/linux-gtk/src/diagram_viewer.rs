use gtk::prelude::*;
use crate::i18n::tr;
use gtk::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Canvas {
        pub image: RefCell<Option<gdk::Paintable>>,
        pub aspect: Cell<f32>,
        pub zoom: Cell<f64>,
        pub pan: Cell<(f32, f32)>,
        pub rendering_width: Cell<f32>,
        pub refresh_detail: Cell<bool>,
        /// The picture's own size in pixels, for 1:1 and the zoom readout.
        pub natural: Cell<Option<(f32, f32)>>,
        /// An animated GIF draws its own frames; no sharper re-render.
        pub animated: Cell<bool>,
        /// Vectors fill the window; bitmaps fit without enlarging past
        /// their own pixels (a small GIF stays crisp).
        pub vector: Cell<bool>,
        /// The zoom readout.
        pub label: RefCell<Option<glib::WeakRef<gtk::Label>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "SuperMdDiagramCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {}

    impl WidgetImpl for Canvas {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(image) = self.image.borrow().as_ref().cloned() else {
                return;
            };
            let widget = self.obj();
            let width = widget.width() as f32;
            let height = widget.height() as f32;
            let (w, h) = widget.image_size();
            let (x, y) = self.pan.get();
            snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, width, height));
            snapshot.translate(&graphene::Point::new(
                (width - w) / 2.0 + x,
                (height - h) / 2.0 + y,
            ));
            image.snapshot(snapshot, f64::from(w), f64::from(h));
            snapshot.pop();
        }
    }
}

const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 16.0;
/// Room left around a fitted picture, px.
const FIT_MARGIN: i32 = 16;
/// The controls fade this long after the pointer stops.
const CONTROLS_IDLE: std::time::Duration = std::time::Duration::from_millis(1500);

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Canvas {
    fn new(image: gdk::Paintable) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let canvas: Self = glib::Object::new();
        let size = (
            image.intrinsic_width().max(1),
            image.intrinsic_height().max(1),
        );
        canvas.imp().aspect.set(size.0 as f32 / size.1 as f32);
        canvas.imp().zoom.set(1.0);
        canvas.imp().image.replace(Some(image));
        canvas.set_hexpand(true);
        canvas.set_vexpand(true);
        canvas.set_overflow(gtk::Overflow::Hidden);
        canvas.update_property(&[gtk::accessible::Property::Label(tr("Diagram preview"))]);
        canvas
    }

    /// The picture's drawn size: fitted edge to edge (a small margin
    /// kept), times the zoom.
    fn image_size(&self) -> (f32, f32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let (width, height) = self.fitted_size();
        let zoom = self.imp().zoom.get() as f32;
        (width * zoom, height * zoom)
    }

    fn fitted_size(&self) -> (f32, f32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let width = (self.width() - 2 * FIT_MARGIN).max(1) as f32;
        let height = (self.height() - 2 * FIT_MARGIN).max(1) as f32;
        let aspect = self.imp().aspect.get();
        let mut height = height.min(width / aspect);
        if let Some((_, natural)) = self.imp().natural.get().filter(|_| !self.imp().vector.get()) {
            height = height.min(natural / self.scale_factor().max(1) as f32).max(1.0);
        }
        (height * aspect, height)
    }

    /// The zoom at which one picture pixel is one screen pixel.
    fn actual_size_zoom(&self) -> Option<f64> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let (natural, _) = self.imp().natural.get()?;
        let (fitted, _) = self.fitted_size();
        let device = natural / self.scale_factor().max(1) as f32;
        (fitted > 1.0).then(|| f64::from(device / fitted).clamp(MIN_ZOOM, MAX_ZOOM))
    }

    /// Show `zoom` as a percentage of the picture's own size (of the
    /// fitted size while that is unknown).
    fn set_zoom_label(&self, zoom: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let percent = match (self.imp().natural.get(), self.fitted_size()) {
            (Some((natural, _)), (fitted, _)) if natural > 0.0 && self.width() > 0 => {
                zoom * f64::from(fitted) * f64::from(self.scale_factor().max(1)) / f64::from(natural) * 100.0
            }
            _ => zoom * 100.0,
        };
        if let Some(label) = self.imp().label.borrow().as_ref().and_then(glib::WeakRef::upgrade) {
            label.set_text(&format!("{percent:.0}%"));
        }
    }

    fn notify_zoom_label(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.set_zoom_label(self.imp().zoom.get());
    }

    fn pan_by(&self, dx: f32, dy: f32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let (x, y) = self.imp().pan.get();
        self.imp().pan.set((x + dx, y + dy));
        self.queue_draw();
    }

    fn zoom_at(&self, value: f64, focal: (f32, f32)) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let value = value.clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = (value / self.imp().zoom.replace(value)) as f32;
        let (x, y) = self.imp().pan.get();
        let dx = focal.0 - self.width() as f32 / 2.0;
        let dy = focal.1 - self.height() as f32 / 2.0;
        self.imp()
            .pan
            .set((dx - (dx - x) * ratio, dy - (dy - y) * ratio));
        self.queue_draw();
    }

    fn fit_animation(&self, value: f64, pan: (f32, f32), progress: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().zoom.set(value.clamp(MIN_ZOOM, MAX_ZOOM));
        let left = (1.0 - progress) as f32;
        self.imp().pan.set((pan.0 * left, pan.1 * left));
        self.queue_draw();
    }

    fn prepare_zoom_texture(&self, source: &crate::assets::Image, look: crate::assets::Look) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.imp().animated.get() {
            return;
        }
        let (width, height) = self.image_size();
        let pixel_ratio = self.scale_factor() as f32;
        // Render at the on-screen size, bounded to a 48 MB bitmap.
        let (width, height) = (width * pixel_ratio, height * pixel_ratio);
        let bound = (12_000_000.0 / (width * height).max(1.0)).sqrt().min(1.0);
        let (width, height) = (width * bound, height * bound);
        if self.imp().image.borrow().as_ref().is_some_and(|image| {
            width <= image.intrinsic_width() as f32 * 1.05
                && height <= image.intrinsic_height() as f32 * 1.05
        }) {
            return;
        }
        if self.imp().rendering_width.get() > 0.0 {
            if self.imp().rendering_width.get() < width {
                self.imp().refresh_detail.set(true);
            }
            return;
        }
        self.imp().rendering_width.set(width);
        let source = source.clone();
        let latest_source = source.clone();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let rendered = gtk::gio::spawn_blocking(move || {
                source.themed(f64::from(width), f64::from(height), 48 * 1024 * 1024, look)
            })
            .await;
            if let Some(canvas) = weak.upgrade() {
                if canvas.imp().rendering_width.get() == width {
                    canvas.imp().rendering_width.set(0.0);
                }
                if let Ok(Some(image)) = rendered {
                    let mut current = canvas.imp().image.borrow_mut();
                    if current
                        .as_ref()
                        .is_some_and(|old| image.width() > old.intrinsic_width())
                    {
                        *current = Some(image.upcast());
                        canvas.queue_draw();
                    }
                }
                if canvas.imp().refresh_detail.replace(false) {
                    canvas.prepare_zoom_texture(&latest_source, look);
                }
            }
        });
    }
}

/// An immersive viewer for a note's picture or diagram (or a picture file
/// opened on its own): the canvas runs edge to edge, with the title and
/// close button in a slim bar along the top and the zoom controls at the bottom on
/// live frosted glass. The controls fade (and the pointer hides) after a
/// moment without movement and return with any motion or key, as in the
/// Android viewer.
///
/// Wheel, pinch and Ctrl+scroll zoom at the pointer; dragging and
/// two-finger scrolling pan. Double-click zooms in at the pointer, or back
/// to fit. Keys: Esc closes, + and − zoom, 0 fits, 1 shows actual size,
/// A diagram recoloured onto the reading page's paper (Read's own SVG
/// theming): the viewer shows it on that same paper.
fn sits_on_page(source: &crate::assets::Image, look: crate::assets::Look) -> bool {
    use crate::assets::MediaMode;
    source.is_vector() && matches!(look.mode, MediaMode::Auto | MediaMode::Monochrome)
}

/// arrows pan (Shift for larger steps).
pub(super) fn present(
    root: &gtk::Overlay,
    image: gdk::Paintable,
    source: crate::assets::Image,
    look: crate::assets::Look,
    title: &str,
    // The note's own image: Replace and Remove, as in the Qt viewer.
    edit: Option<Rc<dyn Fn(&'static str)>>,
) {
    use gtk::subclass::prelude::ObjectSubclassIsExt;
    // A GIF animates here too, with the notes' visibility-based pausing and
    // frame limit; its first frame shows until the frames are decoded.
    let animated = source.is_gif() && image.downcast_ref::<gdk::Texture>().is_some();
    let image = match image.downcast::<gdk::Texture>() {
        Ok(texture) if animated => {
            let picture = crate::formula_texture::FormulaTexture::picture(texture);
            picture.animate(source.clone());
            picture.upcast()
        }
        Ok(texture) => texture.upcast(),
        Err(paintable) => paintable,
    };
    let canvas = Canvas::new(image.clone());
    canvas.imp().animated.set(animated);
    canvas.imp().vector.set(source.is_vector());
    if animated {
        let weak = canvas.downgrade();
        image.connect_invalidate_contents(move |_| {
            if let Some(canvas) = weak.upgrade() {
                canvas.queue_draw();
            }
        });
    }
    canvas.add_css_class("diagram-canvas");
    if sits_on_page(&source, look) {
        // Recoloured for the page, as in Read: its panels take the page's
        // paper, so they vanish into it here too instead of showing as
        // boxes on the viewer's lighter backdrop.
        canvas.add_css_class("on-page");
    }
    canvas.set_cursor_from_name(Some("grab"));
    let initial = source.clone();
    canvas.add_tick_callback(move |canvas, _| {
        if canvas.width() < 40 || canvas.height() < 40 {
            return glib::ControlFlow::Continue;
        }
        canvas.prepare_zoom_texture(&initial, look);
        glib::ControlFlow::Break
    });
    {
        // The picture's own pixel size, for 1:1, read off the main thread.
        let probe = source.clone();
        let weak = canvas.downgrade();
        glib::spawn_future_local(async move {
            let size = gtk::gio::spawn_blocking(move || natural_size(&probe)).await.ok().flatten();
            if let (Some(canvas), Some(size)) = (weak.upgrade(), size) {
                canvas.imp().natural.set(Some(size));
                canvas.notify_zoom_label();
                canvas.queue_draw();
            }
        });
    }
    // The zoom level; shown as a percentage of the picture's own size.
    let zoom = gtk::Adjustment::new(1.0, MIN_ZOOM, MAX_ZOOM, 0.01, 0.1, 0.0);
    let amount = gtk::Label::new(Some("100%"));
    amount.add_css_class("viewer-zoom");
    amount.update_property(&[gtk::accessible::Property::Label(tr("Diagram zoom"))]);
    canvas.imp().label.replace(Some(amount.downgrade()));
    let zoom_out = crate::chrome::action_button("smd-minimize-symbolic", tr("Zoom out (−)"));
    let zoom_in = crate::chrome::action_button("smd-add-symbolic", tr("Zoom in (+)"));
    let fit = gtk::Button::with_label(tr("Fit"));
    crate::glass::tip(&fit, tr("Fit to window (0 or double-click)"));
    let actual = gtk::Button::with_label("1:1");
    crate::glass::tip(&actual, tr("Actual size (1)"));
    actual.update_property(&[gtk::accessible::Property::Label(tr("Actual size"))]);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    controls.add_css_class("viewer-controls");
    for button in [&zoom_out, &zoom_in, &fit, &actual] {
        button.add_css_class("viewer-button");
    }
    controls.append(&zoom_out);
    controls.append(&amount);
    controls.append(&zoom_in);
    let divider = gtk::Separator::new(gtk::Orientation::Vertical);
    divider.add_css_class("viewer-divider");
    controls.append(&divider);
    controls.append(&fit);
    controls.append(&actual);
    // Copy and save the picture (Android's Copy and Share).
    {
        let (width, height) = (image.intrinsic_width(), image.intrinsic_height());
        let area = if width > 0 && height > 0 { gdk::Rectangle::new(0, 0, width, height) } else { gdk::Rectangle::new(0, 0, 800, 600) };
        let media = crate::media_copy::Media { source: source.clone(), look, area };
        let divider = gtk::Separator::new(gtk::Orientation::Vertical);
        divider.add_css_class("viewer-divider");
        controls.append(&divider);
        let copy = crate::chrome::action_button("smd-copy-symbolic", tr("Copy picture"));
        let save = crate::chrome::action_button("smd-download-symbolic", tr("Save a copy…"));
        for button in [&copy, &save] {
            button.add_css_class("viewer-button");
            controls.append(button);
        }
        let copied = media.clone();
        copy.connect_clicked(move |button| crate::media_copy::copy_now(button.upcast_ref(), &copied));
        let name = title.to_owned();
        save.connect_clicked(move |button| crate::media_copy::save_copy(button.upcast_ref(), &media, &name));
    }
    let mut edits = Vec::new();
    if edit.is_some() {
        let divider = gtk::Separator::new(gtk::Orientation::Vertical);
        divider.add_css_class("viewer-divider");
        controls.append(&divider);
        for (label, action) in [(tr("Replace"), "replace"), (tr("Remove"), "remove")] {
            let button = gtk::Button::with_label(label);
            button.add_css_class("viewer-button");
            controls.append(&button);
            edits.push((button, action));
        }
    }
    let caption = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .max_width_chars(60)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .css_classes(["viewer-title"])
        .build();
    let close = crate::chrome::action_button("smd-close-symbolic", tr("Close (Esc)"));
    close.add_css_class("viewer-button");
    close.add_css_class("viewer-close");
    close.update_property(&[gtk::accessible::Property::Label(tr("Close diagram viewer"))]);
    let focal = Rc::new(Cell::new(None));
    let pinching = Rc::new(Cell::new(false));
    let smooth_scrolling = Rc::new(Cell::new(false));
    let fitting = Rc::new(Cell::new(false));
    let request_fit = {
        let scale = zoom.clone();
        let fitting = fitting.clone();
        let surface = canvas.downgrade();
        Rc::new(move || {
            if scale.value() == 1.0 {
                if let Some(canvas) = surface.upgrade() {
                    let weak = canvas.downgrade();
                    let from = canvas.imp().pan.get();
                    crate::motion::spring(&canvas, 0.0, 1.0, move |progress| {
                        if let Some(canvas) = weak.upgrade() {
                            canvas.fit_animation(1.0, from, progress);
                        }
                    }, || {});
                }
            } else {
                fitting.set(true);
                scale.set_value(1.0);
            }
        })
    };
    let reset = request_fit.clone();
    fit.connect_clicked(move |_| reset());
    let pointer = Rc::new(Cell::new(None));
    let show_actual = {
        let (scale, surface, focus) = (zoom.clone(), canvas.downgrade(), focal.clone());
        Rc::new(move |at: Option<(f32, f32)>| {
            if let Some(canvas) = surface.upgrade() {
                let target = canvas.actual_size_zoom().unwrap_or(2.0);
                focus.set(at);
                scale.set_value(target);
            }
        })
    };
    let one = show_actual.clone();
    actual.connect_clicked(move |_| one(None));
    let scale = zoom.clone();
    zoom_in.connect_clicked(move |_| scale.set_value(scale.value() * 1.25));
    let scale = zoom.clone();
    zoom_out.connect_clicked(move |_| scale.set_value(scale.value() / 1.25));
    let click = gtk::GestureClick::new();
    {
        // Double-click zooms in where clicked (to actual size when that is
        // larger than fitting, else 2.5×), or back to fit.
        let (scale, focus, surface, fit_back) = (zoom.clone(), focal.clone(), canvas.downgrade(), request_fit.clone());
        click.connect_pressed(move |_, count, x, y| {
            if count != 2 {
                return;
            }
            let Some(canvas) = surface.upgrade() else { return };
            if (scale.value() - 1.0).abs() > 0.02 {
                fit_back();
            } else {
                let target = canvas.actual_size_zoom().filter(|zoom| *zoom > 1.4).unwrap_or(2.5);
                focus.set(Some((x as f32, y as f32)));
                scale.set_value(target);
            }
        });
    }
    canvas.add_controller(click);
    // Right-click copies the picture (SVG or PNG, the image, the GIF).
    let menu_click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    {
        let (width, height) = (image.intrinsic_width(), image.intrinsic_height());
        let area = if width > 0 && height > 0 { gdk::Rectangle::new(0, 0, width, height) } else { gdk::Rectangle::new(0, 0, 800, 600) };
        let media = crate::media_copy::Media { source: source.clone(), look, area };
        menu_click.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(canvas) = gesture.widget() {
                crate::media_copy::popup_choices(&canvas, &media, Some((x, y)));
            }
        });
    }
    canvas.add_controller(menu_click);
    let motion = gtk::EventControllerMotion::new();
    let position = pointer.clone();
    motion.connect_motion(move |_, x, y| position.set(Some((x as f32, y as f32))));
    let position = pointer.clone();
    motion.connect_enter(move |_, x, y| position.set(Some((x as f32, y as f32))));
    canvas.add_controller(motion);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let scale = zoom.clone();
    let focus = focal.clone();
    let continuous = smooth_scrolling.clone();
    let details = RefCell::new(None::<glib::SourceId>);
    let detail_source = source.clone();
    let surface = canvas.downgrade();
    let panned = canvas.downgrade();
    let wheel_pointer = pointer.clone();
    scroll.connect_scroll(move |controller, dx, dy| {
        let smooth = controller.unit() == gdk::ScrollUnit::Surface;
        let zooming = controller
            .current_event_state()
            .contains(gdk::ModifierType::CONTROL_MASK);
        if smooth && !zooming {
            // Two-finger touchpad movement pans, as in the Qt viewer; pinch
            // or Ctrl+scroll zooms.
            if let Some(canvas) = panned.upgrade() {
                canvas.pan_by(-dx as f32, -dy as f32);
            }
            return glib::Propagation::Stop;
        }
        let multiplier = if smooth { 0.006 } else { 0.15 };
        let value = (scale.value() * (-dy * multiplier).exp()).clamp(MIN_ZOOM, MAX_ZOOM);
        if value != scale.value() {
            focus.set(wheel_pointer.get());
            continuous.set(smooth);
            scale.set_value(value);
            continuous.set(false);
            if smooth {
                if let Some(timer) = details.take() {
                    if let Some(active) = glib::MainContext::default().find_source_by_id(&timer) {
                        active.destroy();
                    }
                }
                let target = surface.clone();
                let source = detail_source.clone();
                details.replace(Some(glib::timeout_add_local_once(
                    std::time::Duration::from_millis(140),
                    move || {
                        if let Some(canvas) = target.upgrade() {
                            canvas.prepare_zoom_texture(&source, look);
                        }
                    },
                )));
            }
        }
        glib::Propagation::Stop
    });
    canvas.add_controller(scroll);

    let drag = gtk::GestureDrag::new();
    let anchor = Rc::new(Cell::new((0.0, 0.0)));
    let start = anchor.clone();
    let surface = canvas.downgrade();
    drag.connect_drag_begin(move |_, _, _| {
        if let Some(canvas) = surface.upgrade() {
            start.set(canvas.imp().pan.get());
            canvas.set_cursor_from_name(Some("grabbing"));
        }
    });
    let surface = canvas.downgrade();
    let touch = pinching.clone();
    drag.connect_drag_update(move |_, dx, dy| {
        if let Some(canvas) = surface.upgrade().filter(|_| !touch.get()) {
            let (x, y) = anchor.get();
            canvas.imp().pan.set((x + dx as f32, y + dy as f32));
            canvas.queue_draw();
        }
    });
    let surface = canvas.downgrade();
    drag.connect_drag_end(move |_, _, _| {
        if let Some(canvas) = surface.upgrade() {
            canvas.set_cursor_from_name(Some("grab"));
        }
    });
    canvas.add_controller(drag);

    let pinch = gtk::GestureZoom::new();
    pinch.set_propagation_phase(gtk::PropagationPhase::Capture);
    let initial_zoom = Rc::new(Cell::new(1.0));
    let baseline = initial_zoom.clone();
    let scale = zoom.clone();
    let surface = canvas.downgrade();
    let touch = pinching.clone();
    pinch.connect_begin(move |gesture, _| {
        if let Some(canvas) = surface.upgrade() {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            touch.set(true);
            let current = canvas.imp().zoom.get();
            baseline.set(current);
            scale.set_value(current);
        }
    });
    let scale = zoom.clone();
    let focus = focal.clone();
    let touch = pinching.clone();
    pinch.connect_scale_changed(move |gesture, gesture_scale| {
        if !gesture_scale.is_finite() || gesture_scale <= 0.0 {
            return;
        }
        let value = (initial_zoom.get() * gesture_scale).clamp(MIN_ZOOM, MAX_ZOOM);
        if touch.get() && value != scale.value() {
            focus.set(
                gesture
                    .bounding_box_center()
                    .map(|(x, y)| (x as f32, y as f32)),
            );
            scale.set_value(value);
        }
    });
    let finish_pinch = {
        let touch = pinching.clone();
        let surface = canvas.downgrade();
        let source = source.clone();
        move || {
            if touch.replace(false) {
                if let Some(canvas) = surface.upgrade() {
                    canvas.prepare_zoom_texture(&source, look);
                }
            }
        }
    };
    let touch_end = finish_pinch.clone();
    pinch.connect_end(move |_, _| touch_end());
    pinch.connect_cancel(move |_, _| finish_pinch());
    canvas.add_controller(pinch);

    let running = RefCell::new(None::<gtk::TickCallbackId>);
    let surface = canvas.downgrade();
    zoom.connect_value_changed(move |scale| {
        let value = scale.value();
        let Some(canvas) = surface.upgrade() else {
            return;
        };
        canvas.set_zoom_label(value);
        if let Some(animation) = running.take() {
            animation.remove();
        }
        let point = focal
            .take()
            .unwrap_or((canvas.width() as f32 * 0.5, canvas.height() as f32 * 0.5));
        if pinching.get() || smooth_scrolling.get() {
            canvas.zoom_at(value, point);
            return;
        }
        let from = canvas.imp().zoom.get();
        let from_pan = canvas.imp().pan.get();
        let reset = fitting.replace(false);
        let weak = canvas.downgrade();
        let rendered = canvas.downgrade();
        let source = source.clone();
        let animation = crate::motion::spring(
            &canvas,
            0.0,
            1.0,
            move |progress| {
                if let Some(canvas) = weak.upgrade() {
                    let current = from + (value - from) * progress;
                    if reset {
                        canvas.fit_animation(current, from_pan, progress);
                    } else {
                        canvas.zoom_at(current, point);
                    }
                }
            },
            move || {
                if let Some(canvas) = rendered.upgrade() {
                    canvas.prepare_zoom_texture(&source, look);
                }
            },
        );
        running.replace(animation);
    });

    // One slim bar along the top, title left and close right, over a soft
    // scrim of the viewer's own background: part of the viewer, not
    // floating bubbles. It fades with the zoom controls when idle.
    let top = gtk::CenterBox::new();
    top.add_css_class("viewer-topbar");
    top.set_valign(gtk::Align::Start);
    top.set_start_widget(Some(&caption));
    top.set_end_widget(Some(&close));
    let bottom = crate::glass::LiveGlass::new(&controls, &canvas, 26.0, "surface-high");
    bottom.add_css_class("viewer-float");
    bottom.add_css_class("viewer-controls-pill");
    bottom.set_halign(gtk::Align::Center);
    bottom.set_valign(gtk::Align::End);
    let layout = gtk::Overlay::new();
    layout.add_css_class("diagram-viewer");
    layout.set_child(Some(&canvas));
    layout.add_overlay(&top);
    layout.add_overlay(&bottom);
    auto_hide(&layout, &canvas, &[top.upcast_ref(), bottom.upcast_ref()]);

    let keys = gtk::EventControllerKey::new();
    let scale = zoom.clone();
    let fit_key = request_fit.clone();
    let one = show_actual.clone();
    let surface = canvas.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(canvas) = surface.upgrade() else { return glib::Propagation::Proceed };
        let step = if state.contains(gdk::ModifierType::SHIFT_MASK) { 240.0 } else { 60.0 };
        match key {
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => scale.set_value(scale.value() * 1.25),
            gdk::Key::minus | gdk::Key::underscore | gdk::Key::KP_Subtract => scale.set_value(scale.value() / 1.25),
            gdk::Key::_0 | gdk::Key::KP_0 => fit_key(),
            gdk::Key::_1 | gdk::Key::KP_1 => one(None),
            gdk::Key::Left | gdk::Key::KP_Left => canvas.pan_by(step, 0.0),
            gdk::Key::Right | gdk::Key::KP_Right => canvas.pan_by(-step, 0.0),
            gdk::Key::Up | gdk::Key::KP_Up => canvas.pan_by(0.0, step),
            gdk::Key::Down | gdk::Key::KP_Down => canvas.pan_by(0.0, -step),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    layout.add_controller(keys);
    let dismiss = crate::chrome::dialog(root, title, &layout, crate::chrome::DialogSize::Bare, || {});
    if let Some(edit) = edit {
        for (button, action) in edits {
            let dismiss = dismiss.clone();
            let edit = edit.clone();
            button.connect_clicked(move |_| {
                dismiss();
                edit(action);
            });
        }
    }
    close.connect_clicked(move |_| dismiss());
    // Keys go to the viewer; the arrows pan rather than walk the buttons.
    canvas.set_focusable(true);
    canvas.grab_focus();
}

/// Show a picture file on its own (opened directly or from a link), in
/// its original colours; a GIF animates.
pub(super) fn open_picture(root: &gtk::Overlay, path: std::path::PathBuf) {
    use crate::assets::{Image, MediaMode};
    let source = Image::Local(path.clone());
    let mut look = crate::appearance::Skin::media_look(source.is_vector());
    look.mode = MediaMode::Original;
    let title = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let weak = root.downgrade();
    glib::spawn_future_local(async move {
        let decode = source.clone();
        let texture = gtk::gio::spawn_blocking(move || {
            // Decoded at its own size, at most 4096 px on the long edge;
            // zooming past that renders sharper detail (SVG) on demand.
            let (width, height) = natural_size(&decode).unwrap_or((1600.0, 1200.0));
            let bound = (4096.0 / width.max(height)).min(1.0);
            decode.themed(f64::from(width * bound), f64::from(height * bound), 64 << 20, look)
        })
        .await
        .ok()
        .flatten();
        let Some(root) = weak.upgrade() else { return };
        match texture {
            Some(texture) => present(&root, texture.upcast(), source, look, &title, None),
            None => {
                crate::chrome::toast(
                    &root,
                    &trf!("Could not open {title}. {error}", title = title, error = tr("The picture could not be read.")),
                    None::<(&str, fn())>,
                );
            }
        }
    });
}

/// Fade `floating` (and hide the pointer) after `CONTROLS_IDLE` without
/// pointer movement or keys; any movement brings them back. They stay
/// while the pointer rests on one of them.
fn auto_hide(layout: &gtk::Overlay, canvas: &Canvas, floating: &[&gtk::Widget]) {
    struct State {
        timer: RefCell<Option<glib::SourceId>>,
        over_controls: Cell<bool>,
        floating: Vec<glib::WeakRef<gtk::Widget>>,
        canvas: glib::WeakRef<Canvas>,
    }
    let state = Rc::new(State {
        timer: RefCell::new(None),
        over_controls: Cell::new(false),
        floating: floating.iter().map(|widget| widget.downgrade()).collect(),
        canvas: canvas.downgrade(),
    });
    fn show(state: &Rc<State>) {
        for widget in state.floating.iter().filter_map(glib::WeakRef::upgrade) {
            widget.remove_css_class("idle");
        }
        if let Some(canvas) = state.canvas.upgrade() {
            if canvas.cursor().is_some_and(|cursor| cursor.name().as_deref() == Some("none")) {
                canvas.set_cursor_from_name(Some("grab"));
            }
        }
        if let Some(old) = state.timer.take() {
            old.remove();
        }
        let weak = Rc::downgrade(state);
        let id = glib::timeout_add_local_once(CONTROLS_IDLE, move || {
            let Some(state) = weak.upgrade() else { return };
            state.timer.take();
            if state.over_controls.get() {
                return;
            }
            for widget in state.floating.iter().filter_map(glib::WeakRef::upgrade) {
                widget.add_css_class("idle");
            }
            if let Some(canvas) = state.canvas.upgrade() {
                canvas.set_cursor_from_name(Some("none"));
            }
        });
        state.timer.replace(Some(id));
    }
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let last = Rc::new(Cell::new((f64::NAN, f64::NAN)));
    let watch = state.clone();
    motion.connect_motion(move |_, x, y| {
        // Wayland repeats motion at rest; only real movement counts.
        if last.replace((x, y)) != (x, y) {
            show(&watch);
        }
    });
    layout.add_controller(motion);
    let touch = gtk::GestureClick::new();
    touch.set_propagation_phase(gtk::PropagationPhase::Capture);
    touch.set_touch_only(true);
    let watch = state.clone();
    touch.connect_pressed(move |_, _, _, _| show(&watch));
    layout.add_controller(touch);
    for widget in floating {
        // Keyboard focus inside keeps them, as hovering does.
        let focus = gtk::EventControllerFocus::new();
        let held = state.clone();
        focus.connect_enter(move |_| {
            held.over_controls.set(true);
            show(&held);
        });
        let out = state.clone();
        focus.connect_leave(move |_| {
            out.over_controls.set(false);
            show(&out);
        });
        widget.add_controller(focus);
        let hover = gtk::EventControllerMotion::new();
        let over = state.clone();
        hover.connect_enter(move |_, _, _| over.over_controls.set(true));
        let out = state.clone();
        hover.connect_leave(move |_| {
            out.over_controls.set(false);
            show(&out);
        });
        widget.add_controller(hover);
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let watch = state.clone();
    keys.connect_key_pressed(move |_, _, _, _| {
        show(&watch);
        glib::Propagation::Proceed
    });
    layout.add_controller(keys);
    let start = state.clone();
    layout.connect_map(move |_| show(&start));
    let stop = state;
    layout.connect_unmap(move |_| {
        if let Some(timer) = stop.timer.take() {
            timer.remove();
        }
    });
}

/// The picture's own size in pixels (SVG: its declared size).
fn natural_size(source: &crate::assets::Image) -> Option<(f32, f32)> {
    use crate::assets::Image;
    if source.is_vector() {
        let tree = source.vector_tree(crate::appearance::Skin::media_look(true))?;
        let size = tree.size();
        return Some((size.width(), size.height()));
    }
    match source {
        Image::Local(path) => {
            let (_, width, height) = gtk::gdk_pixbuf::Pixbuf::file_info(path)?;
            Some((width as f32, height as f32))
        }
        Image::Embedded(data) => {
            let (_, bytes) = smd_portable::image_bytes(data).ok()?;
            let loader = gtk::gdk_pixbuf::PixbufLoader::new();
            loader.write(&bytes).ok()?;
            loader.close().ok()?;
            let pixbuf = loader.pixbuf()?;
            Some((pixbuf.width() as f32, pixbuf.height() as f32))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::subclass::prelude::ObjectSubclassIsExt;

    fn canvas_in(widget: &gtk::Widget) -> Option<Canvas> {
        if let Some(canvas) = widget.downcast_ref::<Canvas>() {
            return Some(canvas.clone());
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(canvas) = canvas_in(&widget) {
                return Some(canvas);
            }
            child = widget.next_sibling();
        }
        None
    }

    #[gtk::test]
    fn a_themed_diagram_sits_on_the_reading_paper_like_read() {
        let source = crate::assets::Image::Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ffffff"/></svg>"##.into(),
        );
        let bytes = glib::Bytes::from_static(&[255, 255, 255, 255]);
        let image = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        for (mode, on_page) in [
            (crate::assets::MediaMode::Auto, true),
            (crate::assets::MediaMode::Monochrome, true),
            (crate::assets::MediaMode::Original, false),
        ] {
            let mut look = crate::appearance::Skin::media_look(true);
            look.mode = mode;
            let root = gtk::Overlay::new();
            present(&root, image.clone().upcast(), source.clone(), look, "Test", None);
            let canvas = canvas_in(root.upcast_ref()).unwrap();
            assert_eq!(canvas.has_css_class("on-page"), on_page);
        }
    }

    #[gtk::test]
    fn rapid_pinch_updates_move_the_canvas_before_the_gesture_ends() {
        let root = gtk::Overlay::new();
        let bytes = glib::Bytes::from_static(&[255, 255, 255, 255]);
        let image = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        let source = crate::assets::Image::Svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#.into(),
        );
        let look = crate::appearance::Skin::media_look(true);
        present(&root, image.upcast(), source, look, "Test zoom", None);
        let canvas = canvas_in(root.upcast_ref()).unwrap();
        let controllers = canvas.observe_controllers();
        let gesture = (0..controllers.n_items())
            .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureZoom>())
            .unwrap();
        gesture.emit_by_name::<()>("begin", &[&None::<gdk::EventSequence>]);
        for amount in [1.12, 1.44, 2.15, 1.38, 3.25] {
            gesture.emit_by_name::<()>("scale-changed", &[&amount]);
            assert!((canvas.imp().zoom.get() - amount).abs() < 0.0001);
        }
        gesture.emit_by_name::<()>("end", &[&None::<gdk::EventSequence>]);
        assert!((canvas.imp().zoom.get() - 3.25).abs() < 0.0001);
    }
}
