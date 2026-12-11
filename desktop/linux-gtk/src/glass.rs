//! Frosted overlays. GTK CSS has no `backdrop-filter`, and a popover or a
//! tooltip is its own surface, so what lies behind is drawn in-app instead:
//! once per opening the window (or, for dialogs, the page under the scrim)
//! is captured, blurred into a texture and tinted with a tone that stands
//! off what is behind it. When there is nothing to capture the tint is
//! nearly opaque, so text behind never shows through sharply.
//!
//! - [`frost`] wraps a popover's contents (menus, dropdowns, prompts).
//! - [`tip`] gives a widget a frosted one-line tooltip under it.
//! - [`Backdrop`] is a dialog's scrim: the blurred page, darkened, with the
//!   panel's own frosted surface under the panel.

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const BLUR: f32 = 28.0;

/// The tint for a frosted surface of palette `role`, so it stands off what
/// is behind it in either theme: menus are a brighter paper in light themes
/// and one step lighter than the page in dark ones; tooltips (`tip`) are a
/// deeper tone of the page in light themes and a lighter one in dark, so a
/// tooltip over a menu or the page never shares its tone.
fn tint(role: &str, frosted: bool) -> gdk::RGBA {
    let surface = crate::appearance::Skin::role("surface");
    let text = crate::appearance::Skin::role("text");
    let light = luminance(&surface) > 0.5;
    let (base, toward, amount) = match (role, light) {
        ("tip", true) => (crate::appearance::Skin::role("surface-high"), text, 0.07),
        ("tip", false) => (crate::appearance::Skin::role("surface-high"), text, 0.13),
        (_, true) => (crate::appearance::Skin::role(role), gdk::RGBA::WHITE, 0.55),
        ("surface-high", false) => (crate::appearance::Skin::role("surface-high"), text, 0.05),
        (_, false) => (crate::appearance::Skin::role("surface-high"), text, 0.0),
    };
    let mix = |c: f32, to: f32| c + (to - c) * amount;
    gdk::RGBA::new(
        mix(base.red(), toward.red()),
        mix(base.green(), toward.green()),
        mix(base.blue(), toward.blue()),
        match (frosted, light) {
            (false, _) => 0.97,
            // Frosted, but the page's text must not read through a menu.
            (true, true) => 0.92,
            (true, false) => 0.93,
        },
    )
}

fn luminance(color: &gdk::RGBA) -> f32 {
    0.2126 * color.red() + 0.7152 * color.green() + 0.0722 * color.blue()
}

/// Frames a frosted surface tries to capture what is behind it: a window
/// that still needs a layout paints nothing, so the next frame tries again.
const TRIES: u8 = 8;

fn retry_if_missing(widget: &gtk::Widget, again: bool) {
    if again {
        let weak = widget.downgrade();
        widget.add_tick_callback(move |_, _| {
            if let Some(widget) = weak.upgrade() {
                widget.queue_draw();
            }
            glib::ControlFlow::Break
        });
    }
}

/// Render `node` (in the coordinates of `area`) to a texture of its size.
fn render(widget: &gtk::Widget, node: gsk::RenderNode, area: &graphene::Rect) -> Option<gdk::Texture> {
    let renderer = widget.native()?.renderer()?;
    Some(renderer.render_texture(node, Some(area)))
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Glass {
        pub(super) backdrop: RefCell<Option<gdk::Texture>>,
        /// Captures tried since the overlay opened.
        pub(super) tried: Cell<u8>,
        pub(super) radius: Cell<f32>,
        pub(super) role: Cell<&'static str>,
        pub(super) size: Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Glass {
        const NAME: &'static str = "SuperMdGlass";
        type Type = super::Glass;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
            class.set_css_name("glass");
        }
    }

    impl ObjectImpl for Glass {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Glass {
        fn map(&self) {
            self.parent_map();
            self.backdrop.take();
            self.tried.set(0);
            // A tooltip's own node keeps only its shadow and border.
            if let Some(native) = self.obj().native() {
                if native.css_name() == "tooltip" {
                    native.add_css_class("glass");
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            // A menu that grows or shrinks as it filters needs what is
            // behind its new size.
            if self.size.replace((width, height)) != (width, height) {
                self.obj().invalidate();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let glass = self.obj();
            if self.backdrop.borrow().is_none() && self.tried.get() < TRIES {
                self.tried.set(self.tried.get() + 1);
                self.backdrop.replace(glass.capture());
                retry_if_missing(glass.upcast_ref(), self.backdrop.borrow().is_none() && self.tried.get() < TRIES);
            }
            let bounds = glass.border_box();
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, self.radius.get()));
            let backdrop = self.backdrop.borrow();
            if let Some(texture) = backdrop.as_ref() {
                snapshot.append_texture(texture, &bounds);
            }
            snapshot.append_color(&tint(self.role.get(), backdrop.is_some()), &bounds);
            snapshot.pop();
            self.parent_snapshot(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Glass(ObjectSubclass<imp::Glass>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Glass {
    fn new(child: &impl IsA<gtk::Widget>, radius: f32, role: &'static str) -> Self {
        let glass: Glass = glib::Object::new();
        glass.imp().radius.set(radius);
        glass.imp().role.set(role);
        child.set_parent(&glass);
        glass
    }

    /// Capture what is behind again on the next frame.
    fn invalidate(&self) {
        self.imp().backdrop.take();
        self.imp().tried.set(0);
        self.queue_draw();
    }

    /// The window under this widget, blurred, as a texture of its size;
    /// `None` when its surface's place in the window is unknown.
    fn capture(&self) -> Option<gdk::Texture> {
        let native = self.native()?;
        let surface_widget = native.upcast_ref::<gtk::Widget>();
        let window = surface_widget.root()?.downcast::<gtk::Window>().ok()?;
        if window.upcast_ref::<gtk::Widget>() == surface_widget {
            return None;
        }
        let popup = native.surface()?.downcast::<gdk::Popup>().ok()?;
        let area = self.border_box();
        let inside = self.compute_point(surface_widget, &graphene::Point::new(area.x(), area.y()))?;
        let (native_x, native_y) = native.surface_transform();
        let (window_x, window_y) = window.surface_transform();
        let x = popup.position_x() as f64 + native_x - window_x + f64::from(inside.x());
        let y = popup.position_y() as f64 + native_y - window_y + f64::from(inside.y());
        let (width, height) = (area.width(), area.height());
        if width < 1.0 || height < 1.0 {
            return None;
        }
        let content = gtk::WidgetPaintable::new(Some(&window)).current_image();
        let snapshot = gtk::Snapshot::new();
        snapshot.push_blur(f64::from(BLUR));
        // Only the area the blur reaches, not the whole window, is drawn.
        let reach = graphene::Rect::new(-BLUR * 2.0, -BLUR * 2.0, width + BLUR * 4.0, height + BLUR * 4.0);
        snapshot.push_clip(&reach);
        snapshot.translate(&graphene::Point::new(-x as f32, -y as f32));
        content.snapshot(&snapshot, f64::from(window.width()), f64::from(window.height()));
        snapshot.pop();
        snapshot.pop();
        render(self.upcast_ref(), snapshot.to_node()?, &graphene::Rect::new(0.0, 0.0, width, height))
    }

    /// The widget's own box, padding included, in its coordinates (GTK
    /// draws from the content box).
    fn border_box(&self) -> graphene::Rect {
        self.compute_bounds(self)
            .unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32))
    }
}

/// Frost `popover`: its contents sit on the blurred window, tinted from the
/// palette `role` (`surface-low`, `surface-high`) and clipped to `radius`
/// (the contents' corner radius inside their border). Call after setting
/// the popover's child; CSS gives the popover class `glass` its padding.
pub(super) fn frost(popover: &impl IsA<gtk::Popover>, radius: f32, role: &'static str) {
    let popover = popover.as_ref();
    let Some(child) = popover.child() else { return };
    popover.set_child(None::<&gtk::Widget>);
    let glass = Glass::new(&child, radius, role);
    popover.set_child(Some(&glass));
    // A popover that follows the caret moves over a different background.
    let weak = glass.downgrade();
    popover.connect_notify_local(Some("pointing-to"), move |_, _| {
        if let Some(glass) = weak.upgrade() {
            glass.invalidate();
        }
    });
    popover.add_css_class("glass");
}

/// Make a menu open at its full height. A frosted menu's items take their
/// final size only once it is styled on screen, after GTK has already sized
/// the popup from the earlier, shorter measure (it asked for 258 px with
/// 274 px of items, so the last one was cut off). Measured again once the
/// menu shows, it is held at that height and laid out again.
pub(super) fn fit_menu_height(popover: &impl IsA<gtk::Popover>) {
    popover.as_ref().connect_map(|popover| {
        let weak = popover.downgrade();
        popover.add_tick_callback(move |_, _| {
            if let Some(popover) = weak.upgrade() {
                if let Some(child) = popover.child() {
                    let (_, width, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
                    let (_, height, _, _) = child.measure(gtk::Orientation::Vertical, width.max(child.width()));
                    if height > child.height().max(child.height_request()) {
                        child.set_size_request(-1, height);
                        popover.present();
                    }
                }
            }
            glib::ControlFlow::Break
        });
    });
}

// ── Tooltips ───────────────────────────────────────────────────────────────

/// Tooltip text as shown: the home folder as `~`.
fn shown_tip(text: &str) -> String {
    let home = glib::home_dir();
    let home = home.to_string_lossy();
    if !home.is_empty() && home != "/" {
        if let Some(rest) = text.strip_prefix(home.as_ref()) {
            if rest.is_empty() || rest.starts_with('/') {
                return format!("~{rest}");
            }
        }
    }
    text.to_owned()
}

/// `text` with the home folder shown as `~`, for paths in labels.
pub(super) fn home_short(text: &str) -> String {
    shown_tip(text)
}

fn is_path(text: &str) -> bool {
    !text.contains('\n') && (text.starts_with('/') || text.starts_with("~/") || text.starts_with("file:"))
}

/// The tooltip contents for `text`: one line for paths and names (long
/// paths lose their middle, never a wrap inside a name), wrapped only
/// between words for longer sentences.
fn tip_widget(text: &str) -> Glass {
    let label = gtk::Label::builder().label(text).xalign(0.0).css_classes(["glass-tip-label"]).build();
    if is_path(text) || !text.contains(' ') {
        label.set_single_line_mode(true);
        label.set_ellipsize(pango::EllipsizeMode::Middle);
        label.set_max_width_chars(72);
    } else {
        label.set_wrap(true);
        label.set_wrap_mode(pango::WrapMode::Word);
        label.set_max_width_chars(56);
        label.set_natural_wrap_mode(gtk::NaturalWrapMode::Word);
    }
    Glass::new(&label, 9.0, "tip")
}

/// Show `widget`'s tooltip text as a frosted tooltip under it.
pub(super) fn tip(widget: &impl IsA<gtk::Widget>, text: &str) {
    let widget = widget.as_ref();
    widget.set_tooltip_text(Some(text));
    install(widget);
}

/// A tooltip for a row whose `label` may be cut short: shown (under the
/// label itself) only while the label is ellipsized.
pub(super) fn tip_when_truncated(widget: &impl IsA<gtk::Widget>, label: &gtk::Label, text: &str) {
    let widget = widget.as_ref();
    widget.set_tooltip_text(Some(text));
    // SAFETY: the key is only ever set to `glib::WeakRef<gtk::Label>`.
    unsafe {
        widget.set_data("smd-tip-label", label.downgrade());
    }
    install(widget);
}

/// The label a row's tooltip stands for, when it is one (see above).
fn tip_label(widget: &gtk::Widget) -> Option<Option<gtk::Label>> {
    // SAFETY: the key is only ever set to `glib::WeakRef<gtk::Label>`.
    unsafe { widget.data::<glib::WeakRef<gtk::Label>>("smd-tip-label").map(|label| label.as_ref().upgrade()) }
}

/// Frost the tooltip `widget` already has (or will be given).
pub(super) fn install(widget: &impl IsA<gtk::Widget>) {
    let widget = widget.as_ref();
    // SAFETY: the key is only ever set to `bool`.
    unsafe {
        if widget.data::<bool>("smd-glass-tip").is_some() {
            return;
        }
        widget.set_data("smd-glass-tip", true);
    }
    let cached: RefCell<Option<(String, Glass)>> = RefCell::new(None);
    widget.connect_query_tooltip(move |widget, _, _, _, tooltip| {
        let Some(text) = widget.tooltip_text().filter(|text| !text.trim().is_empty()) else {
            return false;
        };
        let label = tip_label(widget);
        if let Some(label) = &label {
            match label {
                Some(label) if label.layout().is_ellipsized() => {}
                _ => return false,
            }
        }
        let text = shown_tip(&text);
        let mut cached = cached.borrow_mut();
        let glass = match cached.as_ref() {
            Some((known, glass)) if *known == text => glass.clone(),
            _ => {
                let glass = tip_widget(&text);
                *cached = Some((text, glass.clone()));
                glass
            }
        };
        tooltip.set_custom(Some(&glass));
        if let Some(native) = glass.native().filter(|native| native.css_name() == "tooltip") {
            native.add_css_class("glass");
        }
        let area = label
            .flatten()
            .and_then(|label| label.compute_bounds(widget))
            .map(|bounds| gdk::Rectangle::new(bounds.x() as i32, 0, bounds.width() as i32, widget.height()))
            .unwrap_or_else(|| place(widget));
        tooltip.set_tip_area(&area);
        true
    });
}

/// Where a tooltip hangs: under the whole widget, centred (GTK keeps it
/// near the pointer).
fn place(widget: &gtk::Widget) -> gdk::Rectangle {
    gdk::Rectangle::new(0, 0, widget.width(), widget.height())
}

/// A frosted tooltip for a note tab, placed where GTK's own cannot go:
/// under the tab, below the mode row, so it never covers the Live, Source,
/// Read and Split buttons. It never takes focus or the pointer.
/// `text` is asked for each time the tip shows, so it can change (a tab
/// whose note changed on disk says so).
pub(super) fn hover_tip(widget: &impl IsA<gtk::Widget>, text: impl Fn() -> String + 'static) {
    let widget = widget.as_ref();
    widget.update_property(&[gtk::accessible::Property::Description(&text())]);
    let text = Rc::new(move || shown_tip(&text()));
    let popover: Rc<RefCell<Option<gtk::Popover>>> = Rc::default();
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let hide = {
        let (popover, timer) = (popover.clone(), timer.clone());
        move || {
            if let Some(source) = timer.take() {
                source.remove();
            }
            if let Some(popover) = popover.take() {
                popover.popdown();
                popover.unparent();
            }
        }
    };
    let motion = gtk::EventControllerMotion::new();
    let weak = widget.downgrade();
    let (shown, wait) = (popover.clone(), timer.clone());
    motion.connect_enter(move |_, _, _| {
        if wait.borrow().is_some() || shown.borrow().is_some() {
            return;
        }
        let (weak, shown, text, done) = (weak.clone(), shown.clone(), text.clone(), wait.clone());
        let source = glib::timeout_add_local_once(std::time::Duration::from_millis(550), move || {
            done.take();
            let Some(widget) = weak.upgrade() else { return };
            if !widget.is_mapped() {
                return;
            }
            let bottom = widget
                .root()
                .and_then(|root| find_class(root.upcast_ref(), "document-mode-switcher"))
                .and_then(|switcher| switcher.parent())
                .and_then(|row| row.compute_bounds(&widget))
                .map(|row| (row.y() + row.height()).round() as i32)
                .filter(|bottom| *bottom > widget.height())
                .unwrap_or(widget.height());
            let tip = gtk::Popover::builder()
                .autohide(false)
                .has_arrow(false)
                .can_focus(false)
                .can_target(false)
                .position(gtk::PositionType::Bottom)
                .halign(gtk::Align::Start)
                .css_classes(["hover-tip"])
                .build();
            tip.set_child(Some(&tip_widget(&text())));
            tip.add_css_class("glass");
            tip.set_parent(&widget);
            tip.set_pointing_to(Some(&gdk::Rectangle::new(0, bottom - 4, widget.width(), 4)));
            tip.popup();
            shown.replace(Some(tip));
        });
        wait.replace(Some(source));
    });
    let leave = hide.clone();
    motion.connect_leave(move |_| leave());
    widget.add_controller(motion);
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    click.set_button(0);
    let pressed = hide.clone();
    click.connect_pressed(move |_, _, _, _| pressed());
    widget.add_controller(click);
    widget.connect_unmap(move |_| hide());
}

fn find_class(root: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
    if root.has_css_class(class) && root.is_mapped() {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = find_class(&widget, class) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

// ── Dialog backdrop ────────────────────────────────────────────────────────

mod backdrop_imp {
    use super::*;

    #[derive(Default)]
    pub struct Backdrop {
        pub(super) page: glib::WeakRef<gtk::Widget>,
        pub(super) panel: glib::WeakRef<gtk::Widget>,
        pub(super) radius: Cell<f32>,
        pub(super) blurred: RefCell<Option<(gdk::Texture, graphene::Rect)>>,
        pub(super) tried: Cell<u8>,
        pub(super) size: Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Backdrop {
        const NAME: &'static str = "SuperMdBackdrop";
        type Type = super::Backdrop;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("backdrop");
        }
    }

    impl ObjectImpl for Backdrop {}

    impl WidgetImpl for Backdrop {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            // The window was resized: the page under it changed.
            if self.size.replace((width, height)) != (width, height) && self.tried.get() > 0 {
                self.tried.set(0);
                self.blurred.take();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let backdrop = self.obj();
            if self.blurred.borrow().is_none() && self.tried.get() < TRIES {
                self.tried.set(self.tried.get() + 1);
                self.blurred.replace(backdrop.capture());
                retry_if_missing(backdrop.upcast_ref(), self.blurred.borrow().is_none() && self.tried.get() < TRIES);
            }
            let own = graphene::Rect::new(0.0, 0.0, backdrop.width() as f32, backdrop.height() as f32);
            let blurred = self.blurred.borrow();
            if let Some((texture, at)) = blurred.as_ref() {
                snapshot.append_texture(texture, at);
            }
            let light = luminance(&crate::appearance::Skin::role("surface")) > 0.5;
            let scrim = if blurred.is_some() {
                gdk::RGBA::new(0.03, 0.02, 0.02, if light { 0.34 } else { 0.5 })
            } else {
                gdk::RGBA::new(0.035, 0.024, 0.016, 0.58)
            };
            snapshot.append_color(&scrim, &own);
            // The panel's frosted surface: the page unscrimmed, tinted.
            let Some(panel) = self.panel.upgrade() else { return };
            let Some(bounds) = panel.compute_bounds(&*backdrop) else { return };
            snapshot.push_opacity(panel.opacity());
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, self.radius.get()));
            if let Some((texture, at)) = blurred.as_ref() {
                snapshot.append_texture(texture, at);
            }
            snapshot.append_color(&tint("surface-low", blurred.is_some()), &bounds);
            snapshot.pop();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct Backdrop(ObjectSubclass<backdrop_imp::Backdrop>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

thread_local! {
    static BACKDROPS: RefCell<Vec<glib::WeakRef<Backdrop>>> = const { RefCell::new(Vec::new()) };
}

impl Backdrop {
    /// A scrim over `page` with a frosted surface under `panel`, whose
    /// corners are `radius`.
    pub(super) fn new(page: &gtk::Widget, panel: &impl IsA<gtk::Widget>, radius: f32) -> Self {
        let backdrop: Backdrop = glib::Object::new();
        backdrop.imp().page.set(Some(page));
        backdrop.imp().panel.set(Some(panel.as_ref()));
        backdrop.imp().radius.set(radius);
        // The panel springs in by its margin and opacity, which redraws
        // only the panel: the surface under it follows each frame.
        for property in ["margin-top", "opacity"] {
            let weak = backdrop.downgrade();
            panel.as_ref().connect_notify_local(Some(property), move |_, _| {
                if let Some(backdrop) = weak.upgrade() {
                    backdrop.queue_draw();
                }
            });
        }
        BACKDROPS.with(|all| {
            let mut all = all.borrow_mut();
            all.retain(|weak| weak.upgrade().is_some());
            all.push(backdrop.downgrade());
        });
        backdrop
    }

    fn capture(&self) -> Option<(gdk::Texture, graphene::Rect)> {
        let page = self.imp().page.upgrade()?;
        let origin = page.compute_point(self, &graphene::Point::new(0.0, 0.0))?;
        let (width, height) = (page.width() as f32, page.height() as f32);
        if width < 1.0 || height < 1.0 {
            return None;
        }
        let content = gtk::WidgetPaintable::new(Some(&page)).current_image();
        let snapshot = gtk::Snapshot::new();
        snapshot.push_blur(f64::from(BLUR));
        // The page paints on the window's background, not its own.
        let mut paper = crate::appearance::Skin::role("surface");
        paper.set_alpha(1.0);
        snapshot.append_color(&paper, &graphene::Rect::new(-BLUR * 2.0, -BLUR * 2.0, width + BLUR * 4.0, height + BLUR * 4.0));
        content.snapshot(&snapshot, f64::from(width), f64::from(height));
        snapshot.pop();
        let area = graphene::Rect::new(0.0, 0.0, width, height);
        let texture = render(self.upcast_ref(), snapshot.to_node()?, &area)?;
        Some((texture, graphene::Rect::new(origin.x(), origin.y(), width, height)))
    }
}

/// The theme changed: frosted surfaces capture what is behind them again.
pub(super) fn refresh() {
    let all: Vec<Backdrop> = BACKDROPS.with(|all| all.borrow().iter().filter_map(glib::WeakRef::upgrade).collect());
    for backdrop in all {
        backdrop.imp().tried.set(0);
        backdrop.imp().blurred.take();
        backdrop.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltips_show_home_as_tilde() {
        let home = glib::home_dir().to_string_lossy().into_owned();
        assert_eq!(shown_tip(&format!("{home}/Documents/a.md")), "~/Documents/a.md");
        assert_eq!(shown_tip(&home), "~");
        assert_eq!(shown_tip(&format!("{home}x/a.md")), format!("{home}x/a.md"));
        assert_eq!(shown_tip("Close tab"), "Close tab");
        assert!(is_path("~/Documents/a.md") && !is_path("Close tab"));
    }
}

// ── Live frost over a canvas ───────────────────────────────────────────────

mod live_imp {
    use super::*;

    #[derive(Default)]
    pub struct LiveGlass {
        /// What lies behind, drawn live (it pans and zooms under the glass).
        pub(super) behind: RefCell<Option<(glib::WeakRef<gtk::Widget>, gtk::WidgetPaintable)>>,
        pub(super) radius: Cell<f32>,
        pub(super) role: Cell<&'static str>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LiveGlass {
        const NAME: &'static str = "SuperMdLiveGlass";
        type Type = super::LiveGlass;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
            class.set_css_name("glass");
        }
    }

    impl ObjectImpl for LiveGlass {
        fn dispose(&self) {
            self.behind.take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for LiveGlass {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let glass = self.obj();
            let bounds = glass
                .compute_bounds(&*glass)
                .unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, glass.width() as f32, glass.height() as f32));
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, self.radius.get()));
            let mut frosted = false;
            if let Some((widget, paintable)) = self.behind.borrow().as_ref() {
                if let Some(widget) = widget.upgrade() {
                    if let Some(origin) = widget.compute_point(&*glass, &graphene::Point::new(0.0, 0.0)) {
                        snapshot.push_blur(f64::from(BLUR));
                        snapshot.translate(&origin);
                        paintable.snapshot(snapshot, f64::from(widget.width()), f64::from(widget.height()));
                        snapshot.translate(&graphene::Point::new(-origin.x(), -origin.y()));
                        snapshot.pop();
                        frosted = true;
                    }
                }
            }
            snapshot.append_color(&tint(self.role.get(), frosted), &bounds);
            snapshot.pop();
            self.parent_snapshot(snapshot);
        }
    }
}

glib::wrapper! {
    /// A frosted panel floating over `behind` in the same window (an image
    /// viewer's controls over its canvas): the blur follows what moves
    /// underneath, as Android's floating viewer controls do.
    pub struct LiveGlass(ObjectSubclass<live_imp::LiveGlass>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LiveGlass {
    pub(super) fn new(child: &impl IsA<gtk::Widget>, behind: &impl IsA<gtk::Widget>, radius: f32, role: &'static str) -> Self {
        let glass: LiveGlass = glib::Object::new();
        glass.imp().radius.set(radius);
        glass.imp().role.set(role);
        let paintable = gtk::WidgetPaintable::new(Some(behind));
        let weak = glass.downgrade();
        paintable.connect_invalidate_contents(move |_| {
            if let Some(glass) = weak.upgrade() {
                glass.queue_draw();
            }
        });
        glass.imp().behind.replace(Some((behind.upcast_ref::<gtk::Widget>().downgrade(), paintable)));
        child.set_parent(&glass);
        glass.add_css_class("live-glass");
        glass
    }
}
