//! Page-style magnification matching the Qt reader (`src/documentZoom.ts`).
//!
//! The document is laid out once at the pane width and then magnified as a
//! whole, so wrapping, math and tables keep their relative positions like a
//! PDF. Vertical position lives in the scrolled window's adjustment (document
//! units); horizontal position is a screen-space pan with a reading margin on
//! either side once the page is wider than the pane. Scrollbars stay unscaled.
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Point = (f64, f64);

/// The heading a buffer offset of a view falls under.
pub(super) type SectionLookup = Rc<dyn Fn(&gtk::TextView, i32) -> Option<String>>;

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Surface {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) view: glib::WeakRef<gtk::TextView>,
        pub(super) scroll: glib::WeakRef<gtk::Adjustment>,
        pub(super) horizontal: RefCell<Option<gtk::Adjustment>>,
        pub(super) vbar: RefCell<Option<gtk::Scrollbar>>,
        pub(super) hbar: RefCell<Option<gtk::Scrollbar>>,
        pub(super) scale: Cell<Option<f64>>,
        pub(super) pending_top: Cell<Option<f64>>,
        pub(super) pending_left: Cell<Option<f64>>,
        pub(super) pointer: Cell<Option<Point>>,
        pub(super) focus: Cell<Option<Point>>,
        pub(super) glide: Cell<Option<(f64, Point, Point)>>,
        pub(super) glide_tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) last_frame: Cell<i64>,
        /// Shown beside the thumb while the page scrollbar is dragged.
        pub(super) pill: RefCell<Option<(gtk::Box, gtk::Label, gtk::Label)>>,
        pub(super) dragging: Cell<bool>,
        pub(super) wake_bar: RefCell<Option<Rc<dyn Fn()>>>,
        pub(super) section: RefCell<Option<super::SectionLookup>>,
        /// The scale the page is laid out for (0 = 1): below 100% a settled
        /// zoom lays the page out again at the wider width, so wide maths,
        /// pictures and tables re-fit (see `Surface::settle`).
        pub(super) layout_scale: Cell<f64>,
        pub(super) settle: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Surface {
        const NAME: &'static str = "SuperMdZoomSurface";
        type Type = super::Surface;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Surface {
        fn dispose(&self) {
            if let Some(tick) = self.glide_tick.take() {
                tick.remove();
            }
            if let Some(timer) = self.settle.take() {
                timer.remove();
            }
            for bar in [self.vbar.take(), self.hbar.take()].into_iter().flatten() {
                bar.unparent();
            }
            if let Some((pill, _, _)) = self.pill.take() {
                pill.unparent();
            }
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Surface {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.child
                .borrow()
                .as_ref()
                .map_or((0, 0, -1, -1), |child| child.measure(orientation, for_size))
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let surface = self.obj();
            let scale = surface.scale();
            let (_, space, room) = surface.layout(width, scale);
            surface.offer_wide_room(scale);
            if let Some(horizontal) = self.horizontal.borrow().as_ref() {
                // A page that has just grown wider than the pane (opened
                // magnified, or the pane narrowed) starts at its line starts.
                let was_wide = horizontal.upper() > horizontal.page_size() + 0.5;
                let value = self
                    .pending_left
                    .take()
                    .unwrap_or_else(|| {
                        if space > f64::from(width) && !was_wide {
                            super::line_starts_pan(room)
                        } else {
                            horizontal.value()
                        }
                    })
                    .clamp(0.0, (space - f64::from(width)).max(0.0));
                horizontal.configure(
                    value,
                    0.0,
                    space.max(f64::from(width)),
                    f64::from(width) * 0.1,
                    f64::from(width) * 0.9,
                    f64::from(width),
                );
            }
            let x = surface.translation(width, scale);
            crate::formula_texture::set_device_scale(scale * f64::from(surface.scale_factor()));
            let transform = gsk::Transform::new()
                .translate(&graphene::Point::new(x as f32, 0.0))
                .scale(scale as f32, scale as f32);
            // Layout stays at the pane width; only the visible document height
            // changes. Source code instead wraps to the magnified width.
            let laid_out = surface.laid_out(width);
            child.allocate(
                laid_out,
                (f64::from(height) / scale).ceil() as i32,
                -1,
                Some(transform),
            );
            if let (Some(top), Some(scroll)) = (self.pending_top.take(), self.scroll.upgrade()) {
                scroll.set_value(top.clamp(scroll.lower(), (scroll.upper() - scroll.page_size()).max(0.0)));
            }
            let mut bar_width = 0;
            if let Some(bar) = self.vbar.borrow().as_ref() {
                let (_, natural, _, _) = bar.measure(gtk::Orientation::Horizontal, -1);
                bar_width = natural;
                bar.allocate(natural, height, -1, Some(gsk::Transform::new().translate(
                    &graphene::Point::new((width - natural) as f32, 0.0),
                )));
            }
            if let Some((pill, _, _)) = self.pill.borrow().as_ref() {
                let shown = self.dragging.get();
                pill.set_child_visible(shown);
                if shown {
                    let (_, pill_width, _, _) = pill.measure(gtk::Orientation::Horizontal, -1);
                    let pill_width = pill_width.min((width - bar_width - 24).max(80));
                    let (_, pill_height, _, _) = pill.measure(gtk::Orientation::Vertical, pill_width);
                    let centre = surface.thumb_centre(f64::from(height));
                    let y = (centre - f64::from(pill_height) / 2.0)
                        .clamp(8.0, f64::from((height - pill_height - 8).max(8)));
                    let x = (width - bar_width - pill_width - 10).max(8);
                    pill.allocate(pill_width, pill_height, -1, Some(gsk::Transform::new().translate(
                        &graphene::Point::new(x as f32, y as f32),
                    )));
                }
            }
            if let Some(bar) = self.hbar.borrow().as_ref() {
                let overflow = space > f64::from(width) + 0.5;
                bar.set_child_visible(overflow);
                if overflow {
                    let (_, natural, _, _) = bar.measure(gtk::Orientation::Vertical, -1);
                    bar.allocate(width, natural, -1, Some(gsk::Transform::new().translate(
                        &graphene::Point::new(0.0, (height - natural) as f32),
                    )));
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let surface = self.obj();
            // Draw the scrollbars and pill first, into their own node, and
            // put them over the page afterwards. Drawing the page can lay out
            // more text and move the scroll range, which re-queues the
            // scrollbar thumb's allocation; drawing the thumb after that
            // ("Trying to snapshot GtkGizmo … without a current allocation")
            // left it unallocated mid-scroll. Drawn first, it uses this
            // frame's allocation and moves on the next frame.
            let overlay = gtk::Snapshot::new();
            for bar in [self.vbar.borrow().clone(), self.hbar.borrow().clone()].into_iter().flatten() {
                if bar.should_layout() {
                    surface.snapshot_child(&bar, &overlay);
                }
            }
            if let Some((pill, _, _)) = self.pill.borrow().as_ref() {
                if pill.should_layout() {
                    surface.snapshot_child(pill, &overlay);
                }
            }
            if let Some(child) = self.child.borrow().as_ref().filter(|child| child.should_layout()) {
                surface.snapshot_child(child, snapshot);
            }
            if let Some(node) = overlay.to_node() {
                snapshot.append_node(node);
            }
        }
    }
}

glib::wrapper! {
    pub struct Surface(ObjectSubclass<imp::Surface>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

use gtk::subclass::prelude::ObjectSubclassIsExt;

impl Surface {
    pub(super) fn new(
        child: &impl IsA<gtk::Widget>,
        pane: &gtk::ScrolledWindow,
        view: &gtk::TextView,
    ) -> Self {
        let surface: Self = glib::Object::new();
        surface.set_hexpand(true);
        surface.set_vexpand(true);
        surface.set_overflow(gtk::Overflow::Hidden);
        child.set_parent(&surface);
        let imp = surface.imp();
        imp.child.replace(Some(child.clone().upcast()));
        let scroll = pane.vadjustment();
        imp.scroll.set(Some(&scroll));
        imp.view.set(Some(view));
        // The pane's own scrollbar would be magnified with the page.
        pane.set_vscrollbar_policy(gtk::PolicyType::External);
        let vbar = gtk::Scrollbar::new(gtk::Orientation::Vertical, Some(&scroll));
        vbar.add_css_class("document-scrollbar");
        imp.wake_bar.replace(Some(crate::chrome::autohide(&vbar)));
        vbar.set_parent(&surface);
        surface.install_pill(&vbar, &scroll);
        imp.vbar.replace(Some(vbar));
        let horizontal = gtk::Adjustment::new(0.0, 0.0, 1.0, 1.0, 1.0, 1.0);
        let target = surface.downgrade();
        horizontal.connect_value_changed(move |_| {
            if let Some(surface) = target.upgrade() {
                surface.queue_allocate();
            }
        });
        let hbar = gtk::Scrollbar::new(gtk::Orientation::Horizontal, Some(&horizontal));
        hbar.add_css_class("document-scrollbar");
        crate::chrome::autohide(&hbar);
        hbar.set_parent(&surface);
        hbar.set_child_visible(false);
        imp.hbar.replace(Some(hbar));
        imp.horizontal.replace(Some(horizontal));
        surface.install_input();
        surface
    }

    /// Zoomed out, wide blocks keep their size on screen and show more of
    /// themselves, into the page's margins (`ReaderView::set_wide_room`):
    /// the column's width on screen at 100 %, in page pixels, up to the
    /// page less a gutter each side. Applied after this allocation.
    fn offer_wide_room(&self, scale: f64) {
        let Some(reader) = self.imp().view.upgrade().and_downcast::<crate::decorations::ReaderView>() else {
            return;
        };
        let column = reader.column_width();
        let room = if scale < 0.999 && column > 0 {
            let room = (f64::from(column) / scale).min(f64::from(reader.width() - 32)) as i32 / 4 * 4;
            if room > column { room } else { 0 }
        } else {
            0
        };
        if room != reader.wide_room() {
            glib::idle_add_local_once(move || reader.set_wide_room(room));
        }
    }

    pub(super) fn scale(&self) -> f64 {
        self.imp().scale.get().unwrap_or(1.0)
    }

    /// The reading column inside the unscaled child: (left, width).
    fn column(&self, width: i32) -> (f64, f64) {
        let width = f64::from(self.laid_out(width));
        self.imp().view.upgrade().map_or((0.0, width), |view| {
            let left = f64::from(view.left_margin());
            let right = f64::from(view.right_margin());
            (left, (width - left - right).max(1.0))
        })
    }

    /// (column screen left at pan 0, horizontal space, side room), as in
    /// `applyDocumentZoom`: a magnified page can slide until either edge has a
    /// reading margin; a page narrower than the pane stays centred.
    fn layout(&self, width: i32, scale: f64) -> (f64, f64, f64) {
        let viewport = f64::from(width);
        if self.reflows() {
            return (0.0, viewport, 0.0);
        }
        let scaled = self.column(width).1 * scale;
        if scaled + 32.0 > viewport {
            let room = (viewport * 0.25).max(16.0);
            (room, scaled + 2.0 * room, room)
        } else {
            (((viewport - scaled) / 2.0).max(16.0), viewport, 0.0)
        }
    }

    fn pan(&self) -> f64 {
        self.imp().pending_left.get().unwrap_or_else(|| {
            self.imp()
                .horizontal
                .borrow()
                .as_ref()
                .map_or(0.0, gtk::Adjustment::value)
        })
    }

    /// Source code reflows to the magnified width, as a code editor's zoom,
    /// rather than becoming a page wider than the pane: its line numbers
    /// and line ends would otherwise sit off either edge.
    /// The width the child is laid out at for a surface `width` wide.
    fn laid_out(&self, width: i32) -> i32 {
        let scale = if self.reflows() { self.scale() } else { self.layout_scale() };
        (f64::from(width) / scale).floor() as i32
    }

    fn layout_scale(&self) -> f64 {
        Some(self.imp().layout_scale.get()).filter(|scale| *scale > 0.0).unwrap_or(1.0)
    }

    /// Once a zoom comes to rest: below 100% the page is laid out again so
    /// its column fills the pane, as a browser's zoom-out (an equation,
    /// picture or table that scrolled sideways re-fits when it now fits);
    /// at 100% and above it is magnified like a PDF.
    fn settle(&self) {
        self.imp().settle.take();
        if !crate::zoom::zoom_out_reflows() {
            // Pure magnification: back to the pane-width layout if the
            // setting was just turned off.
            if self.imp().layout_scale.get() > 0.0 {
                self.imp().layout_scale.set(0.0);
                self.queue_allocate();
            }
            return;
        }
        self.relayout_for_zoom();
    }

    fn relayout_for_zoom(&self) {
        if self.reflows() || self.imp().glide.get().is_some() {
            return;
        }
        let target = self.scale().min(1.0);
        if (target - self.layout_scale()).abs() < 0.005 {
            return;
        }
        // The line at the top of the pane stays there through the reflow.
        let kept = self.imp().view.upgrade().and_then(|view| {
            let top = self.top() as i32;
            let (line, line_top) = view.line_at_y(top);
            Some((view.downcast::<crate::decorations::ReaderView>().ok()?, line, top - line_top))
        });
        self.imp().layout_scale.set(target);
        self.imp().pending_left.set(Some(0.0));
        self.queue_allocate();
        if let Some((reader, line, below)) = kept.filter(|_| self.top() >= 1.0) {
            reader.jump_keeping(&line, below);
            reader.extend_jump(std::time::Duration::from_millis(800));
        }
    }

    fn settle_later(&self) {
        if let Some(timer) = self.imp().settle.take() {
            timer.remove();
        }
        let weak = self.downgrade();
        let timer = glib::timeout_add_local_once(std::time::Duration::from_millis(220), move || {
            if let Some(surface) = weak.upgrade() {
                surface.settle();
            }
        });
        self.imp().settle.replace(Some(timer));
    }

    fn reflows(&self) -> bool {
        self.imp().view.upgrade().is_some_and(|view| view.has_css_class("source-code"))
    }

    fn translation(&self, width: i32, scale: f64) -> f64 {
        if self.reflows() {
            return 0.0;
        }
        let (left, space, room) = self.layout(width, scale);
        let pan = if center_locked() {
            // Locked, a page that fits is centred; one wider than the pane
            // keeps its line starts in view rather than clipping both sides.
            if space > f64::from(width) {
                line_starts_pan(room).clamp(0.0, space - f64::from(width))
            } else {
                ((space - f64::from(width)) / 2.0).max(0.0)
            }
        } else {
            self.pan().clamp(0.0, (space - f64::from(width)).max(0.0))
        };
        left - pan - self.column(width).0 * scale
    }

    fn top(&self) -> f64 {
        self.imp().pending_top.get().unwrap_or_else(|| {
            self.imp()
                .scroll
                .upgrade()
                .map_or(0.0, |scroll| scroll.value())
        })
    }

    /// The unscaled document point under a surface point.
    pub(super) fn anchor_at(&self, (x, y): Point) -> Point {
        let scale = self.scale();
        (
            (x - self.translation(self.width(), scale)) / scale,
            self.top() + y / scale,
        )
    }

    fn apply(&self, scale: f64, focus: Option<Point>, anchor: Option<Point>) {
        let width = self.width();
        let height = f64::from(self.height());
        let old = self.scale();
        let (old_left, _, _) = self.layout(width, old);
        let visible_left = old_left - self.pan();
        let top = self.top();
        let target = focus.unwrap_or((
            f64::from(width) / 2.0,
            if top < 1.0 { 0.0 } else { height * 0.35 },
        ));
        let point = anchor.unwrap_or_else(|| self.anchor_at(target));
        self.imp().scale.set(Some(scale));
        let (left, space, room) = self.layout(width, scale);
        let column = self.column(width).0;
        let mut pan = left - column * scale + point.0 * scale - target.0;
        // Keyboard and slider zoom has no focal point: keep line starts where
        // they were instead of pushing them off the left edge.
        if focus.is_none() && space > f64::from(width) && visible_left >= 0.0 {
            pan = left - visible_left.min(room);
        }
        self.imp()
            .pending_left
            .set(Some(pan.clamp(0.0, (space - f64::from(width)).max(0.0))));
        self.imp()
            .pending_top
            .set(Some((point.1 - target.1 / scale).max(0.0)));
        self.queue_allocate();
        self.settle_later();
    }

    /// Glide to a new scale like the Qt reader: notches and key steps animate,
    /// continuous pinch frames apply directly. The focal document point stays
    /// fixed throughout.
    pub(super) fn zoom_to(&self, scale: f64, focus: Option<Point>, anchor: Option<Point>) {
        let imp = self.imp();
        let current = imp.glide.get().map(|(goal, _, _)| goal).unwrap_or(self.scale());
        if (current - scale).abs() < f64::EPSILON && imp.glide.get().is_none() {
            return;
        }
        let animate = (scale / self.scale()).ln().abs() > 0.03
            && self.is_mapped()
            && crate::motion::enabled(self.upcast_ref());
        let target = focus.unwrap_or((
            f64::from(self.width()) / 2.0,
            if self.top() < 1.0 { 0.0 } else { f64::from(self.height()) * 0.35 },
        ));
        if !animate {
            self.stop_glide();
            self.apply(scale, focus, anchor);
            return;
        }
        let anchor = match imp.glide.get() {
            Some((_, previous, held)) if previous == target && anchor.is_none() => held,
            _ => anchor.unwrap_or_else(|| self.anchor_at(target)),
        };
        // Line-start preservation applies to unfocused steps at their final scale.
        imp.glide.set(Some((scale, target, anchor)));
        imp.focus.set(focus);
        if imp.glide_tick.borrow().is_some() {
            return;
        }
        imp.last_frame.set(0);
        let tick = self.add_tick_callback(|surface, clock| {
            let imp = surface.imp();
            let Some((goal, target, anchor)) = imp.glide.get() else {
                imp.glide_tick.take();
                return glib::ControlFlow::Break;
            };
            let now = clock.frame_time();
            let elapsed = if imp.last_frame.get() == 0 {
                1000.0 / 60.0
            } else {
                ((now - imp.last_frame.get()) as f64 / 1000.0).clamp(0.0, 100.0)
            };
            imp.last_frame.set(now);
            let current = surface.scale();
            let mut next = current + (goal - current) * (1.0 - 0.68_f64.powf(elapsed / (1000.0 / 60.0)));
            if (goal - next).abs() * 100.0 < 0.08 {
                next = goal;
            }
            let done = next == goal;
            let focus = imp.focus.get();
            if done && focus.is_none() {
                surface.apply(next, None, Some(anchor));
            } else {
                surface.apply(next, Some(target), Some(anchor));
            }
            if done {
                imp.glide.set(None);
                imp.glide_tick.take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        imp.glide_tick.replace(Some(tick));
    }

    fn stop_glide(&self) {
        let imp = self.imp();
        imp.glide.set(None);
        if let Some(tick) = imp.glide_tick.take() {
            tick.remove();
        }
    }

    /// The last pointer position over this surface, used as the keyboard focus.
    pub(super) fn pointer(&self) -> Option<Point> {
        self.imp().pointer.get()
    }

    /// Apply immediately about a focal point (pinch frames, touchpad deltas).
    pub(super) fn zoom_now(&self, scale: f64, focus: Point, anchor: Option<Point>) {
        self.stop_glide();
        self.apply(scale, Some(focus), anchor);
    }

    /// A hidden pane (the Source half outside Split) follows without animation.
    pub(super) fn zoom_now_unfocused(&self, scale: f64) {
        self.stop_glide();
        if self.width() > 0 {
            self.apply(scale, None, None);
        } else {
            self.imp().scale.set(Some(scale));
        }
    }

    pub(super) fn zoom_centered(&self, scale: f64) {
        self.zoom_to(scale, self.pointer(), None);
    }

    fn scroll_by(&self, dx: f64, dy: f64) {
        let scale = self.scale();
        if dy != 0.0 {
            if let Some(scroll) = self.imp().scroll.upgrade() {
                self.stop_glide();
                let top = (scroll.value() + dy / scale)
                    .clamp(scroll.lower(), (scroll.upper() - scroll.page_size()).max(0.0));
                scroll.set_value(top);
            }
        }
        if dx != 0.0 && !center_locked() {
            if let Some(horizontal) = self.imp().horizontal.borrow().as_ref() {
                horizontal.set_value(
                    (horizontal.value() + dx)
                        .clamp(0.0, (horizontal.upper() - horizontal.page_size()).max(0.0)),
                );
            }
        }
    }

    /// Whether the pointer is over a sideways scroller (table, display
    /// formula, code) that can still move in the direction of `dx`.
    fn sideways_child(&self, dx: f64) -> bool {
        let Some((x, y)) = self.imp().pointer.get() else {
            return false;
        };
        let mut widget = self.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(current) = widget {
            if current == *self.upcast_ref::<gtk::Widget>() {
                break;
            }
            // A sideways swipe over a step card turns its steps.
            if current.has_css_class("step-cards") {
                return true;
            }
            if let Some(scroller) = current.downcast_ref::<gtk::ScrolledWindow>() {
                let adjustment = scroller.hadjustment();
                let room = adjustment.upper() - adjustment.page_size();
                if scroller.hscrollbar_policy() != gtk::PolicyType::Never
                    && room > 0.5
                    && ((dx > 0.0 && adjustment.value() < room - 0.5) || (dx < 0.0 && adjustment.value() > 0.5))
                {
                    return true;
                }
            }
            widget = current.parent();
        }
        false
    }

    /// Name the section at a buffer offset of the surface's view, for the
    /// drag pill (the note's outline knows the headings).
    pub(super) fn set_section_lookup(&self, lookup: SectionLookup) {
        self.imp().section.replace(Some(lookup));
    }

    /// Vertical centre of the page scrollbar's thumb, in surface pixels.
    fn thumb_centre(&self, height: f64) -> f64 {
        let Some(scroll) = self.imp().scroll.upgrade() else { return height / 2.0 };
        let range = (scroll.upper() - scroll.lower()).max(1.0);
        let track = (height - 8.0).max(1.0);
        let thumb = (track * scroll.page_size() / range).clamp(48.0_f64.min(track), track);
        let movable = (range - scroll.page_size()).max(1.0);
        let fraction = ((scroll.value() - scroll.lower()) / movable).clamp(0.0, 1.0);
        4.0 + fraction * (track - thumb) + thumb / 2.0
    }

    fn update_pill(&self) {
        let imp = self.imp();
        let (Some(scroll), Some(view)) = (imp.scroll.upgrade(), imp.view.upgrade()) else { return };
        let pill = imp.pill.borrow();
        let Some((_, section, percent)) = pill.as_ref() else { return };
        let movable = (scroll.upper() - scroll.lower() - scroll.page_size()).max(1.0);
        let fraction = ((scroll.value() - scroll.lower()) / movable).clamp(0.0, 1.0);
        percent.set_label(&format!("{:.0}%", fraction * 100.0));
        let visible = view.visible_rect();
        let (iter, _) = view.line_at_y(visible.y() + 4);
        let title = imp.section.borrow().as_ref().and_then(|lookup| lookup(&view, iter.offset()));
        section.set_visible(title.is_some());
        section.set_label(title.as_deref().unwrap_or(""));
    }

    fn install_pill(&self, bar: &gtk::Scrollbar, scroll: &gtk::Adjustment) {
        let pill = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        pill.add_css_class("scroll-pill");
        pill.set_can_target(false);
        let section = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(36)
            .xalign(0.0)
            .build();
        let percent = gtk::Label::new(None);
        percent.add_css_class("scroll-pill-percent");
        pill.append(&section);
        pill.append(&percent);
        pill.set_parent(self);
        pill.set_child_visible(false);
        self.imp().pill.replace(Some((pill, section, percent)));

        // The scrollbar's inner GtkRange marks itself `.dragging` while its
        // thumb is held.
        let range = std::iter::successors(bar.first_child(), |child| child.next_sibling())
            .find(|child| child.is::<gtk::Range>())
            .unwrap_or_else(|| bar.clone().upcast());
        let target = self.downgrade();
        range.connect_notify_local(Some("css-classes"), move |bar, _| {
            let Some(surface) = target.upgrade() else { return };
            let dragging = bar.has_css_class("dragging");
            if surface.imp().dragging.replace(dragging) != dragging {
                if dragging {
                    surface.update_pill();
                }
                surface.queue_allocate();
            }
        });
        let target = self.downgrade();
        scroll.connect_value_changed(move |_| {
            if let Some(surface) = target.upgrade() {
                if surface.imp().dragging.get() {
                    surface.update_pill();
                    surface.queue_allocate();
                }
            }
        });
    }

    fn install_input(&self) {
        let motion = gtk::EventControllerMotion::new();
        let target = self.downgrade();
        motion.connect_motion(move |_, x, y| {
            if let Some(surface) = target.upgrade() {
                surface.imp().pointer.set(Some((x, y)));
                // Bring the scrollbar back as the pointer nears it.
                if x >= f64::from(surface.width()) - 36.0 {
                    if let Some(wake) = surface.imp().wake_bar.borrow().as_ref() {
                        wake();
                    }
                }
            }
        });
        let target = self.downgrade();
        motion.connect_leave(move |_| {
            if let Some(surface) = target.upgrade() {
                surface.imp().pointer.set(None);
            }
        });
        self.add_controller(motion);

        // Scroll distances are screen pixels, as in Qt, whatever the zoom.
        let input = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
        );
        input.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = self.downgrade();
        // Touchpad scrolling here is ours, so is the glide after lift-off.
        let glide = crate::momentum::Momentum::new();
        let stopping = glide.clone();
        let gliding = Rc::new(Cell::new(false));
        let claimed = gliding.clone();
        input.connect_scroll(move |input, dx, dy| {
            stopping.stop();
            claimed.set(false);
            let Some(surface) = target.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if input
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
            {
                // Zoom::bind handles modifier zoom.
                return glib::Propagation::Proceed;
            }
            // A sideways swipe over a table or wide formula scrolls it, as
            // in the Qt reader; the page pans only once it hits its edge.
            if dx.abs() > dy.abs() && surface.sideways_child(dx) {
                return glib::Propagation::Proceed;
            }
            let space = surface
                .imp()
                .horizontal
                .borrow()
                .as_ref()
                .map_or(0.0, |h| h.upper() - h.page_size());
            let scale = surface.scale();
            if (scale - 1.0).abs() < 1e-6 && space <= 0.0 {
                return glib::Propagation::Proceed;
            }
            let (dx, dy) = if input.unit() == gdk::ScrollUnit::Wheel {
                let step = f64::from(surface.height()).max(1.0).powf(2.0 / 3.0);
                (dx * step, dy * step)
            } else {
                let speed = crate::fonts::ReadingFont::get().map_or(1.25, |font| font.touchpad_speed());
                (dx * speed, dy * speed)
            };
            surface.scroll_by(if space > 0.0 { dx } else { 0.0 }, dy);
            claimed.set(input.unit() == gdk::ScrollUnit::Surface);
            glib::Propagation::Stop
        });
        let target = self.downgrade();
        input.connect_decelerate(move |_, _, velocity| {
            let Some(surface) = target.upgrade().filter(|_| gliding.get()) else { return };
            let speed = crate::momentum::speed();
            let weak = surface.downgrade();
            glide.start(&surface, velocity * speed, move |delta| {
                let Some(surface) = weak.upgrade() else { return false };
                let Some(scroll) = surface.imp().scroll.upgrade() else { return false };
                let before = scroll.value();
                surface.scroll_by(0.0, delta);
                (scroll.value() - before).abs() > 0.01
            });
        });
        self.add_controller(input);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_MIDDLE);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let start = Rc::new(Cell::new((0.0, 0.0)));
        let target = self.downgrade();
        let origin = start.clone();
        drag.connect_drag_begin(move |gesture, _, _| {
            let Some(surface) = target.upgrade() else {
                return;
            };
            let space = surface
                .imp()
                .horizontal
                .borrow()
                .as_ref()
                .map_or(0.0, |h| h.upper() - h.page_size());
            if space <= 0.0 && surface.scale() <= 1.0 {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            origin.set((surface.pan(), surface.top()));
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        let target = self.downgrade();
        drag.connect_drag_update(move |_, dx, dy| {
            let Some(surface) = target.upgrade() else {
                return;
            };
            let (pan, top) = start.get();
            if let Some(horizontal) = surface.imp().horizontal.borrow().as_ref() {
                horizontal.set_value(
                    (pan - dx).clamp(0.0, (horizontal.upper() - horizontal.page_size()).max(0.0)),
                );
            }
            if let Some(scroll) = surface.imp().scroll.upgrade() {
                scroll.set_value(top - dy / surface.scale());
            }
        });
        self.add_controller(drag);
    }
}

/// Wheel-notch zoom factor matching Chromium's `exp(-deltaY * .002)` with a
/// 100 px notch.
pub(super) fn wheel_factor(unit: gdk::ScrollUnit, dy: f64) -> f64 {
    if unit == gdk::ScrollUnit::Wheel {
        (-dy * 0.2).exp()
    } else {
        (-dy * 0.01).exp()
    }
}

thread_local! {
    static CENTER_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// The Qt "Lock document to centre" toggle: a magnified page stays centred
/// and horizontal scrolling is ignored.
pub(super) fn set_center_lock(locked: bool) {
    CENTER_LOCK.with(|cell| cell.set(locked));
}

/// The pan that puts the reading column's left edge 16 px from the pane's.
fn line_starts_pan(room: f64) -> f64 {
    (room - 16.0).max(0.0)
}

fn center_locked() -> bool {
    CENTER_LOCK.with(std::cell::Cell::get)
}

/// Lay out every zoom surface under `root` again (after the lock changes).
pub(super) fn relayout_all(root: &impl IsA<gtk::Widget>) {
    let mut stack = vec![root.as_ref().clone()];
    while let Some(widget) = stack.pop() {
        if let Some(surface) = widget.downcast_ref::<Surface>() {
            surface.queue_allocate();
            surface.queue_draw();
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            stack.push(next.clone());
            child = next.next_sibling();
        }
    }
}

#[cfg(test)]
mod reflow_tests {
    use super::Surface;
    use gtk::subclass::prelude::ObjectSubclassIsExt;

    /// Zoom is pure magnification: a settled zoom-out keeps the layout.
    #[gtk::test]
    fn a_settled_zoom_out_keeps_the_layout() {
        let view = crate::decorations::ReaderView::new();
        let pane = gtk::ScrolledWindow::builder().child(&view).build();
        let surface = Surface::new(&pane, &pane, &view);
        surface.imp().scale.set(Some(0.5));
        surface.settle();
        assert_eq!(surface.laid_out(800), 800);
    }

    /// Opted in, below 100% a settled zoom lays the page out at the wider
    /// width (so wide blocks re-fit); at 100% and above it is magnified.
    #[gtk::test]
    fn an_opted_in_zoom_out_lays_the_page_out_wider() {
        let view = crate::decorations::ReaderView::new();
        let pane = gtk::ScrolledWindow::builder().child(&view).build();
        let surface = Surface::new(&pane, &pane, &view);
        assert_eq!(surface.laid_out(800), 800);
        surface.imp().scale.set(Some(0.5));
        // Mid-gesture the old layout holds.
        assert_eq!(surface.laid_out(800), 800);
        surface.relayout_for_zoom();
        assert_eq!(surface.laid_out(800), 1600);
        assert_eq!(surface.column(800).1, 1600.0);
        surface.imp().scale.set(Some(1.5));
        surface.relayout_for_zoom();
        assert_eq!(surface.laid_out(800), 800);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::subclass::prelude::*;

    #[gtk::test]
    fn snapshot_skips_unallocated_hidden_children() {
        let view = gtk::TextView::new();
        let pane = gtk::ScrolledWindow::builder().child(&view).build();
        let surface = Surface::new(&pane, &pane, &view);
        let snapshot = gtk::Snapshot::new();
        // Before size_allocate runs, hidden/unallocated children must not be snapshotted.
        surface.imp().snapshot(&snapshot);
    }
}
