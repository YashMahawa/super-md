//! The custom theme colour picker (Settings → Appearance), as Android's
//! `SeedColorPicker`: a live light and dark preview, hue, chroma and tone
//! sliders over their own gradients with springy thumbs, suggested swatches,
//! a hex field and Reset. The maths is `seed.rs`.

use crate::i18n::tr;
use crate::seed::{self, Hct, Rgb};
use gtk::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn rgba(rgb: Rgb) -> gdk::RGBA {
    gdk::RGBA::new(
        ((rgb >> 16) & 255) as f32 / 255.0,
        ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0,
        1.0,
    )
}

fn rounded(snapshot: &gtk::Snapshot, rect: graphene::Rect, radius: f32, color: &gdk::RGBA) {
    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, radius));
    snapshot.append_color(color, &rect);
    snapshot.pop();
}

// ── Gradient slider ────────────────────────────────────────────────────────

const TRACK: f32 = 14.0;
const THUMB: f32 = 28.0;
const GROWN: f64 = 1.35;

mod slider_imp {
    use super::*;

    #[derive(Default)]
    pub struct GradientSlider {
        pub(super) value: Cell<f64>,
        pub(super) range: Cell<(f64, f64, f64)>,
        pub(super) stops: RefCell<Vec<gdk::RGBA>>,
        pub(super) thumb: Cell<Option<gdk::RGBA>>,
        pub(super) text: RefCell<String>,
        /// Thumb scale and its velocity, sprung towards 1 or `GROWN`.
        pub(super) scale: Cell<(f64, f64)>,
        pub(super) pressed: Cell<bool>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) changed: RefCell<Vec<Rc<dyn Fn(f64)>>>,
        pub(super) committed: RefCell<Vec<Rc<dyn Fn()>>>,
        pub(super) settle: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GradientSlider {
        const NAME: &'static str = "SuperMdGradientSlider";
        type Type = super::GradientSlider;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("gradient-slider");
            class.set_accessible_role(gtk::AccessibleRole::Slider);
        }
    }

    impl ObjectImpl for GradientSlider {
        fn constructed(&self) {
            self.parent_constructed();
            let widget = self.obj();
            widget.set_focusable(true);
            widget.set_focus_on_click(true);
            widget.set_cursor_from_name(Some("pointer"));
            self.scale.set((1.0, 0.0));
            let drag = gtk::GestureDrag::new();
            drag.set_button(gdk::BUTTON_PRIMARY);
            let weak = widget.downgrade();
            let origin = Rc::new(Cell::new(0.0));
            let start = origin.clone();
            drag.connect_drag_begin(move |_, x, _| {
                if let Some(slider) = weak.upgrade() {
                    slider.grab_focus();
                    start.set(x);
                    slider.press(true);
                    slider.set_from_x(x);
                }
            });
            let weak = widget.downgrade();
            drag.connect_drag_update(move |_, dx, _| {
                if let Some(slider) = weak.upgrade() {
                    slider.set_from_x(origin.get() + dx);
                }
            });
            let weak = widget.downgrade();
            drag.connect_drag_end(move |_, _, _| {
                if let Some(slider) = weak.upgrade() {
                    slider.press(false);
                    slider.commit();
                }
            });
            widget.add_controller(drag);
            let keys = gtk::EventControllerKey::new();
            let weak = widget.downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(slider) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let (min, max, step) = slider.imp().range.get();
                let rtl = slider.direction() == gtk::TextDirection::Rtl;
                let value = slider.value();
                let target = match key {
                    gdk::Key::Right | gdk::Key::KP_Right => value + if rtl { -step } else { step },
                    gdk::Key::Left | gdk::Key::KP_Left => value - if rtl { -step } else { step },
                    gdk::Key::Up | gdk::Key::KP_Up => value + step,
                    gdk::Key::Down | gdk::Key::KP_Down => value - step,
                    gdk::Key::Page_Up => value + step * 10.0,
                    gdk::Key::Page_Down => value - step * 10.0,
                    gdk::Key::Home => min,
                    gdk::Key::End => max,
                    _ => return glib::Propagation::Proceed,
                };
                slider.set_by_user(target.clamp(min, max));
                // Keys commit once they pause, not on every step.
                if let Some(source) = slider.imp().settle.take() {
                    source.remove();
                }
                let weak = slider.downgrade();
                let source = glib::timeout_add_local_once(std::time::Duration::from_millis(450), move || {
                    if let Some(slider) = weak.upgrade() {
                        slider.imp().settle.take();
                        slider.commit();
                    }
                });
                slider.imp().settle.replace(Some(source));
                glib::Propagation::Stop
            });
            widget.add_controller(keys);
        }

        fn dispose(&self) {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            if let Some(source) = self.settle.take() {
                source.remove();
            }
        }
    }

    impl WidgetImpl for GradientSlider {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (120, 320, -1, -1),
                _ => (44, 44, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }

        fn state_flags_changed(&self, previous: &gtk::StateFlags) {
            self.parent_state_flags_changed(previous);
            self.obj().queue_draw();
        }
    }
}

glib::wrapper! {
    pub struct GradientSlider(ObjectSubclass<slider_imp::GradientSlider>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl GradientSlider {
    fn new(label: &str, min: f64, max: f64, step: f64) -> Self {
        let slider: Self = glib::Object::new();
        slider.imp().range.set((min, max, step));
        slider.set_hexpand(true);
        slider.update_property(&[
            gtk::accessible::Property::Label(label),
            gtk::accessible::Property::ValueMin(min),
            gtk::accessible::Property::ValueMax(max),
        ]);
        slider
    }

    fn value(&self) -> f64 {
        self.imp().value.get()
    }

    /// Show `value` (from the model; no signal).
    fn set_value(&self, value: f64, text: &str) {
        let (min, max, _) = self.imp().range.get();
        self.imp().value.set(value.clamp(min, max));
        self.imp().text.replace(text.to_owned());
        self.update_property(&[
            gtk::accessible::Property::ValueNow(self.value()),
            gtk::accessible::Property::ValueText(text),
        ]);
        self.queue_draw();
    }

    fn set_look(&self, stops: Vec<gdk::RGBA>, thumb: gdk::RGBA) {
        self.imp().stops.replace(stops);
        self.imp().thumb.set(Some(thumb));
        self.queue_draw();
    }

    fn set_by_user(&self, value: f64) {
        if (value - self.value()).abs() < 1e-9 {
            return;
        }
        self.imp().value.set(value);
        let handlers = self.imp().changed.borrow().clone();
        for handler in handlers {
            handler(value);
        }
        self.queue_draw();
    }

    fn commit(&self) {
        let handlers = self.imp().committed.borrow().clone();
        for handler in handlers {
            handler();
        }
    }

    fn connect_changed(&self, handler: impl Fn(f64) + 'static) {
        self.imp().changed.borrow_mut().push(Rc::new(handler));
    }

    fn connect_committed(&self, handler: impl Fn() + 'static) {
        self.imp().committed.borrow_mut().push(Rc::new(handler));
    }

    fn inset(&self) -> f32 {
        THUMB / 2.0 + 2.0
    }

    fn set_from_x(&self, x: f64) {
        let inset = f64::from(self.inset());
        let usable = (f64::from(self.width()) - inset * 2.0).max(1.0);
        let mut fraction = ((x - inset) / usable).clamp(0.0, 1.0);
        if self.direction() == gtk::TextDirection::Rtl {
            fraction = 1.0 - fraction;
        }
        let (min, max, step) = self.imp().range.get();
        let value = (min + fraction * (max - min)) / step;
        self.set_by_user((value.round() * step).clamp(min, max));
    }

    /// Grow the thumb while held, on a bouncy spring (Compose's
    /// MediumBouncy: damping 0.5, stiffness 1500).
    fn press(&self, pressed: bool) {
        self.imp().pressed.set(pressed);
        let target = if pressed { GROWN } else { 1.0 };
        if !crate::motion::enabled(self.upcast_ref()) {
            self.imp().scale.set((target, 0.0));
            self.queue_draw();
            return;
        }
        if self.imp().tick.borrow().is_some() {
            return;
        }
        let last = Cell::new(None::<i64>);
        let tick = self.add_tick_callback(move |widget, clock| {
            let slider = widget.downcast_ref::<GradientSlider>().expect("slider");
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(1.0 / 60.0, |then| ((now - then) as f64 / 1e6).clamp(0.0, 0.05));
            let target = if slider.imp().pressed.get() { GROWN } else { 1.0 };
            let (mut x, mut v) = slider.imp().scale.get();
            let (stiffness, damping) = (1500.0_f64, 0.5);
            let c = 2.0 * damping * stiffness.sqrt();
            let steps = (dt / 0.001).ceil().max(1.0) as usize;
            let h = dt / steps as f64;
            for _ in 0..steps {
                let a = -stiffness * (x - target) - c * v;
                v += a * h;
                x += v * h;
            }
            slider.imp().scale.set((x, v));
            slider.queue_draw();
            if (x - target).abs() < 0.002 && v.abs() < 0.02 {
                slider.imp().scale.set((target, 0.0));
                slider.imp().tick.take();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        self.imp().tick.replace(Some(tick));
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let (width, height) = (self.width() as f32, self.height() as f32);
        if width <= 0.0 {
            return;
        }
        let (min, max, _) = self.imp().range.get();
        let mut fraction = ((self.value() - min) / (max - min).max(1e-9)).clamp(0.0, 1.0) as f32;
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        if rtl {
            fraction = 1.0 - fraction;
        }
        let inset = self.inset();
        let top = ((height - TRACK) / 2.0).round();
        let track = graphene::Rect::new(inset - TRACK / 2.0, top, width - 2.0 * inset + TRACK, TRACK);
        let stops = self.imp().stops.borrow();
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(track, TRACK / 2.0));
        if stops.len() >= 2 {
            let mut list: Vec<gsk::ColorStop> = stops
                .iter()
                .enumerate()
                .map(|(i, color)| gsk::ColorStop::new(i as f32 / (stops.len() - 1) as f32, *color))
                .collect();
            if rtl {
                list = list.into_iter().rev().map(|stop| gsk::ColorStop::new(1.0 - stop.offset(), *stop.color())).collect();
            }
            snapshot.append_linear_gradient(
                &track,
                &graphene::Point::new(inset, 0.0),
                &graphene::Point::new(width - inset, 0.0),
                &list,
            );
        }
        snapshot.pop();
        let mut outline = crate::appearance::Skin::role("outline");
        outline.set_alpha(0.7);
        snapshot.append_border(&gsk::RoundedRect::from_rect(track, TRACK / 2.0), &[1.0; 4], &[outline; 4]);
        let center = graphene::Point::new(inset + fraction * (width - 2.0 * inset), height / 2.0);
        let size = THUMB * self.imp().scale.get().0 as f32;
        let ring = crate::appearance::Skin::role("surface-high");
        let disc = |diameter: f32, color: &gdk::RGBA| {
            let rect = graphene::Rect::new(center.x() - diameter / 2.0, center.y() - diameter / 2.0, diameter, diameter);
            rounded(snapshot, rect, diameter / 2.0, color);
        };
        // A soft shadow, then the surface ring, then the colour.
        let shadow = gsk::RoundedRect::from_rect(
            graphene::Rect::new(center.x() - size / 2.0, center.y() - size / 2.0, size, size),
            size / 2.0,
        );
        snapshot.append_outset_shadow(&shadow, &gdk::RGBA::new(0.0, 0.0, 0.0, 0.28), 0.0, 1.5, 0.0, 4.0);
        disc(size, &gdk::RGBA::new(ring.red(), ring.green(), ring.blue(), 1.0));
        disc(size - 6.0, &self.imp().thumb.get().unwrap_or(outline));
        let mut edge = crate::appearance::Skin::role("outline");
        edge.set_alpha(0.9);
        snapshot.append_border(&shadow, &[1.0; 4], &[edge; 4]);
        if self.state_flags().contains(gtk::StateFlags::FOCUS_VISIBLE) {
            let focus = size + 8.0;
            let rect = graphene::Rect::new(center.x() - focus / 2.0, center.y() - focus / 2.0, focus, focus);
            let mut color = crate::appearance::Skin::role("primary");
            color.set_alpha(0.9);
            snapshot.append_border(&gsk::RoundedRect::from_rect(rect, focus / 2.0), &[2.0; 4], &[color; 4]);
        }
    }
}

// ── Preview ────────────────────────────────────────────────────────────────

mod preview_imp {
    use super::*;

    #[derive(Default)]
    pub struct Preview {
        pub(super) seed: Cell<Rgb>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Preview {
        const NAME: &'static str = "SuperMdSeedPreview";
        type Type = super::Preview;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("seed-preview");
            class.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for Preview {}

    impl WidgetImpl for Preview {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (240, 480, -1, -1),
                _ => (112, 112, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Preview(ObjectSubclass<preview_imp::Preview>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Preview {
    fn show(&self, seed: Rgb) {
        if self.imp().seed.replace(seed) != seed {
            self.queue_draw();
        }
        self.update_property(&[gtk::accessible::Property::Description(&seed::hex(seed))]);
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let (width, height) = (self.width() as f32, self.height() as f32);
        let gap = 8.0;
        let card = (width - gap) / 2.0;
        let seed = self.imp().seed.get();
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        for (index, (dark, name)) in [(false, tr("Light")), (true, tr("Dark"))].into_iter().enumerate() {
            let s = seed::colors(seed, dark);
            let slot = if rtl { 1 - index } else { index };
            let x = slot as f32 * (card + gap);
            let rect = graphene::Rect::new(x, 0.0, card, height);
            let shape = gsk::RoundedRect::from_rect(rect, 20.0);
            rounded(snapshot, rect, 20.0, &rgba(s.surface));
            snapshot.append_border(&shape, &[1.0; 4], &[rgba(s.outline_variant); 4]);
            let text = |snapshot: &gtk::Snapshot, label: &str, px: f32, weight: i32, at: (f32, f32), color: Rgb| -> (f32, f32) {
                let layout = self.create_pango_layout(Some(label));
                let mut font = pango::FontDescription::new();
                font.set_absolute_size(f64::from(px) * f64::from(pango::SCALE));
                font.set_weight(if weight >= 600 { pango::Weight::Semibold } else { pango::Weight::Normal });
                layout.set_font_description(Some(&font));
                let (w, h) = layout.pixel_size();
                snapshot.save();
                snapshot.translate(&graphene::Point::new(at.0, at.1));
                snapshot.append_layout(&layout, &rgba(color));
                snapshot.restore();
                (w as f32, h as f32)
            };
            text(snapshot, name, 15.0, 600, (x + 14.0, 12.0), s.on_surface);
            // A filled pill, a tonal pill and a tertiary dot, as Android.
            let mut left = x + 14.0;
            let row = 42.0;
            let pill = |snapshot: &gtk::Snapshot, left: f32, fill: Rgb, ink: Rgb| -> f32 {
                let w = 52.0;
                rounded(snapshot, graphene::Rect::new(left, row, w, 30.0), 15.0, &rgba(fill));
                let layout = self.create_pango_layout(Some("Aa"));
                let mut font = pango::FontDescription::new();
                font.set_absolute_size(14.0 * f64::from(pango::SCALE));
                font.set_weight(pango::Weight::Semibold);
                layout.set_font_description(Some(&font));
                let (tw, th) = layout.pixel_size();
                snapshot.save();
                snapshot.translate(&graphene::Point::new(left + (w - tw as f32) / 2.0, row + (30.0 - th as f32) / 2.0));
                snapshot.append_layout(&layout, &rgba(ink));
                snapshot.restore();
                w
            };
            left += pill(snapshot, left, s.primary, s.on_primary) + 6.0;
            left += pill(snapshot, left, s.secondary_container, s.on_secondary_container) + 8.0;
            rounded(snapshot, graphene::Rect::new(left, row + 7.0, 16.0, 16.0), 8.0, &rgba(s.tertiary));
            text(snapshot, "Aa", 17.0, 600, (x + 14.0, 78.0), s.primary);
        }
    }
}

// ── The picker ─────────────────────────────────────────────────────────────

struct State {
    /// The requested values: chroma beyond sRGB stays where it was put.
    hct: Cell<Hct>,
    seed: Cell<Rgb>,
    preview: Preview,
    hue: GradientSlider,
    chroma: GradientSlider,
    tone: GradientSlider,
    values: [gtk::Label; 3],
    adjusted: gtk::Label,
    swatches: Vec<(Rgb, gtk::Button)>,
    hex: gtk::Entry,
    hex_note: gtk::Label,
    syncing: Cell<bool>,
    apply: Rc<dyn Fn(Rgb)>,
    /// A slider moved since the last frame: redraw once, on the next frame.
    frame_pending: Cell<bool>,
    /// A typed hex colour is applied once typing pauses.
    hex_settle: RefCell<Option<glib::SourceId>>,
}

impl State {
    fn shown(&self) -> Rgb {
        self.hct.get().rgb()
    }

    /// Redraw everything from `hct`; `entry` also rewrites the hex field.
    fn refresh(&self, entry: bool) {
        let hct = self.hct.get();
        let shown = self.shown();
        self.preview.show(shown);
        let thumb = rgba(shown);
        let stop_tone = hct.tone.clamp(35.0, 75.0);
        let stop_chroma = hct.chroma.max(30.0);
        self.hue.set_look((0..13).map(|i| rgba(seed::solve(f64::from(i) * 30.0, stop_chroma, stop_tone))).collect(), thumb);
        self.chroma.set_look((0..9).map(|i| rgba(seed::solve(hct.hue, f64::from(i) * 15.0, stop_tone))).collect(), thumb);
        self.tone.set_look((0..11).map(|i| rgba(seed::solve(hct.hue, hct.chroma, f64::from(i) * 10.0))).collect(), thumb);
        self.hue.set_value(hct.hue, &format!("{}°", hct.hue.round()));
        let real = Hct::of(shown);
        self.chroma.set_value(hct.chroma, &format!("{}", real.chroma.round()));
        self.tone.set_value(hct.tone, &format!("{}", hct.tone.round()));
        for (slider, value) in [&self.hue, &self.chroma, &self.tone].into_iter().zip(&self.values) {
            value.set_text(&slider.imp().text.borrow());
        }
        let adjusted = seed::primary_tone(hct.tone, false);
        let moved = (adjusted - hct.tone).abs() >= 1.0;
        self.adjusted.set_visible(moved);
        if moved {
            self.adjusted.set_text(&crate::i18n::format(
                tr("Primary uses tone {tone} so text stays readable."),
                &[("tone", &adjusted.round())],
            ));
        }
        let current = self.seed.get();
        for (color, button) in &self.swatches {
            let on = *color == current;
            if on {
                button.add_css_class("chosen");
            } else {
                button.remove_css_class("chosen");
            }
            button.update_state(&[gtk::accessible::State::Checked(if on {
                gtk::AccessibleTristate::True
            } else {
                gtk::AccessibleTristate::False
            })]);
        }
        if entry {
            self.syncing.set(true);
            self.hex.set_text(&seed::hex(current));
            self.syncing.set(false);
            self.hex.remove_css_class("error");
            self.hex_note.set_visible(false);
        }
    }

    /// A slider moved: redraw on the next frame, however many pointer
    /// events arrive before it. Only the preview, sliders and hex field
    /// follow the drag; the app's colours change once it is let go.
    fn follow(self: &Rc<Self>) {
        if self.frame_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.preview.add_tick_callback(move |_, _| {
            if let Some(state) = weak.upgrade() {
                state.frame_pending.set(false);
                state.refresh(false);
                state.show_hex(state.shown());
            }
            glib::ControlFlow::Break
        });
    }

    fn show_hex(&self, rgb: Rgb) {
        self.syncing.set(true);
        self.hex.set_text(&seed::hex(rgb));
        self.syncing.set(false);
    }

    fn commit(&self) {
        let shown = self.shown();
        if shown != self.seed.get() {
            self.seed.set(shown);
            (self.apply)(shown);
        }
        self.refresh(true);
    }

    /// A seed from outside the sliders (swatch, hex field, Settings).
    fn adopt(&self, rgb: Rgb, entry: bool) {
        self.hct.set(Hct::of(rgb));
        let changed = self.seed.replace(rgb) != rgb;
        if changed {
            (self.apply)(rgb);
        }
        self.refresh(entry);
    }
}

thread_local! {
    static SWATCH_CSS: Cell<bool> = const { Cell::new(false) };
}

fn parse(text: &str) -> Option<Rgb> {
    let text = text.trim().to_ascii_lowercase();
    let hex = if text.starts_with('#') { text } else { format!("#{text}") };
    seed::seed_of(&hex)
}

/// The picker for `seed`; `apply` saves a new seed, `reset` returns to the
/// System accent.
pub(super) fn picker(seed_value: Rgb, apply: Rc<dyn Fn(Rgb)>, reset: Rc<dyn Fn()>) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.add_css_class("seed-picker");
    let preview: Preview = glib::Object::new();
    column.append(&preview);
    let slider_row = |title: &str, slider: &GradientSlider| {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).css_classes(["seed-label"]).build());
        let value = gtk::Label::builder().xalign(1.0).css_classes(["seed-value", "numeric"]).build();
        line.append(&value);
        row.append(&line);
        row.append(slider);
        column.append(&row);
        value
    };
    let hue = GradientSlider::new(tr("Hue"), 0.0, 359.0, 1.0);
    let chroma = GradientSlider::new(tr("Chroma"), 0.0, 120.0, 1.0);
    let tone = GradientSlider::new(tr("Tone"), 0.0, 100.0, 1.0);
    let values = [slider_row(tr("Hue"), &hue), slider_row(tr("Chroma"), &chroma), slider_row(tr("Tone"), &tone)];
    let adjusted = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["settings-note"]).build();
    column.append(&adjusted);
    column.append(&gtk::Label::builder().label(tr("Suggested colors")).xalign(0.0).css_classes(["seed-label"]).build());
    let swatch_row = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(4)
        .row_spacing(4)
        .min_children_per_line(5)
        .max_children_per_line(9)
        .homogeneous(true)
        .build();
    swatch_row.update_property(&[gtk::accessible::Property::Label(tr("Suggested colors"))]);
    let mut rules = String::new();
    let mut swatches = Vec::new();
    for (index, hex) in seed::SUGGESTED.iter().enumerate() {
        let color = seed::seed_of(hex).expect("suggested seed");
        let check = gtk::Image::from_icon_name("smd-check-symbolic");
        let button = gtk::Button::builder()
            .child(&check)
            .accessible_role(gtk::AccessibleRole::Radio)
            .css_classes(["seed-swatch", &format!("seed-swatch-{index}")])
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        crate::glass::tip(&button, &crate::i18n::format(tr("Use {color}"), &[("color", hex)]));
        let ink = if seed::contrast(0xffffff, color) >= 4.5 { "#ffffff" } else { "#000000" };
        rules.push_str(&format!(".seed-swatch-{index} {{ background-color: {hex}; color: {ink}; }}\n"));
        swatch_row.insert(&button, -1);
        swatches.push((color, button));
    }
    // The swatch fills are fixed: one provider, however often Settings opens.
    SWATCH_CSS.with(|done| {
        if !done.replace(true) {
            if let Some(display) = gdk::Display::default() {
                let css = gtk::CssProvider::new();
                css.load_from_string(&rules);
                gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
            }
        }
    });
    column.append(&swatch_row);
    let hex_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let hex_entry = gtk::Entry::builder()
        .max_length(7)
        .width_chars(9)
        .hexpand(true)
        .placeholder_text("#386aaf")
        .input_purpose(gtk::InputPurpose::FreeForm)
        .css_classes(["seed-hex"])
        .build();
    hex_entry.update_property(&[gtk::accessible::Property::Label(tr("Hex color"))]);
    let hex_label = gtk::Label::builder().label(tr("Hex color")).css_classes(["seed-label"]).build();
    hex_label.set_mnemonic_widget(Some(&hex_entry));
    hex_line.append(&hex_label);
    hex_line.append(&hex_entry);
    let reset_button = gtk::Button::with_label(tr("Reset"));
    reset_button.add_css_class("pill");
    reset_button.add_css_class("seed-reset");
    hex_line.append(&reset_button);
    column.append(&hex_line);
    let hex_note = gtk::Label::builder()
        .label(tr("Use six hex digits, like #386aaf"))
        .xalign(0.0)
        .visible(false)
        .css_classes(["settings-note", "seed-error"])
        .build();
    column.append(&hex_note);
    hex_entry.update_relation(&[gtk::accessible::Relation::DescribedBy(&[hex_note.upcast_ref()])]);

    let state = Rc::new(State {
        hct: Cell::new(Hct::of(seed_value)),
        seed: Cell::new(seed_value),
        preview,
        hue: hue.clone(),
        chroma: chroma.clone(),
        tone: tone.clone(),
        values,
        adjusted,
        swatches,
        hex: hex_entry.clone(),
        hex_note,
        syncing: Cell::new(false),
        apply,
        frame_pending: Cell::new(false),
        hex_settle: RefCell::new(None),
    });
    for (slider, part) in [(&hue, 0), (&chroma, 1), (&tone, 2)] {
        let weak = Rc::downgrade(&state);
        slider.connect_changed(move |value| {
            let Some(state) = weak.upgrade() else { return };
            let mut hct = state.hct.get();
            match part {
                0 => hct.hue = value,
                1 => hct.chroma = value,
                _ => hct.tone = value,
            }
            state.hct.set(hct);
            state.follow();
        });
        let weak = Rc::downgrade(&state);
        slider.connect_committed(move || {
            if let Some(state) = weak.upgrade() {
                state.commit();
            }
        });
    }
    for (color, button) in &state.swatches {
        let weak = Rc::downgrade(&state);
        let color = *color;
        button.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.adopt(color, true);
            }
        });
    }
    let weak = Rc::downgrade(&state);
    hex_entry.connect_changed(move |entry| {
        let Some(state) = weak.upgrade() else { return };
        if state.syncing.get() {
            return;
        }
        let text = entry.text();
        match parse(&text) {
            Some(rgb) => {
                entry.remove_css_class("error");
                state.hex_note.set_visible(false);
                entry.update_state(&[gtk::accessible::State::Invalid(gtk::AccessibleInvalidState::False)]);
                if let Some(source) = state.hex_settle.take() {
                    source.remove();
                }
                if rgb != state.seed.get() {
                    // Preview at once; recolour the app when typing pauses
                    // (or on Enter), not on every keystroke.
                    state.hct.set(Hct::of(rgb));
                    state.refresh(false);
                    let weak = Rc::downgrade(&state);
                    let source = glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
                        if let Some(state) = weak.upgrade() {
                            state.hex_settle.take();
                            state.adopt(rgb, false);
                        }
                    });
                    state.hex_settle.replace(Some(source));
                }
            }
            None => {
                // Only complain once the field could be complete.
                let complete = text.trim().trim_start_matches('#').len() >= 6;
                entry.set_css_classes(if complete { &["seed-hex", "error"] } else { &["seed-hex"] });
                state.hex_note.set_visible(complete);
                entry.update_state(&[gtk::accessible::State::Invalid(if complete {
                    gtk::AccessibleInvalidState::True
                } else {
                    gtk::AccessibleInvalidState::False
                })]);
            }
        }
    });
    let weak = Rc::downgrade(&state);
    hex_entry.connect_activate(move |entry| {
        if let Some(state) = weak.upgrade() {
            if let Some(source) = state.hex_settle.take() {
                source.remove();
            }
            match parse(&entry.text()) {
                Some(rgb) => state.adopt(rgb, true),
                None => state.refresh(true),
            }
        }
    });
    reset_button.connect_clicked(move |_| reset());
    state.refresh(true);
    // The state lives as long as the picker.
    let keep = RefCell::new(Some(state));
    column.connect_destroy(move |_| {
        if let Some(state) = keep.take() {
            // A colour still being typed is kept, as if Enter was pressed.
            if let Some(source) = state.hex_settle.take() {
                source.remove();
                if let Some(rgb) = parse(&state.hex.text()) {
                    state.adopt(rgb, false);
                }
            }
        }
    });
    column
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_field_accepts_six_digits_with_or_without_hash() {
        let blue = parse("#386aaf").expect("hex");
        assert_eq!(parse("386AAF"), Some(blue));
        assert_eq!(parse("  #386aaf  "), Some(blue));
        assert_eq!(seed::hex(blue), "#386aaf");
        for bad in ["", "#", "#38", "#386aa", "#386aafx", "zzzzzz", "#38 6aaf"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn suggested_swatches_are_distinct_and_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for hex in seed::SUGGESTED {
            let rgb = parse(hex).expect("suggested");
            assert_eq!(seed::hex(rgb), hex.to_ascii_lowercase());
            assert!(seen.insert(rgb), "duplicate swatch {hex}");
        }
        assert!(seen.len() >= 5);
    }

    #[test]
    fn sliders_round_trip_through_hct() {
        for hex in seed::SUGGESTED {
            let rgb = parse(hex).unwrap();
            let back = Hct::of(rgb).rgb();
            let diff = |shift: u32| ((rgb >> shift) & 0xff).abs_diff((back >> shift) & 0xff);
            assert!(diff(16) <= 1 && diff(8) <= 1 && diff(0) <= 1, "{hex} -> {}", seed::hex(back));
        }
    }
}
