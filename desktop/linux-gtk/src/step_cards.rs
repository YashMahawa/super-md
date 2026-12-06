//! Step decks (`smd-steps`) as slide-like cards: one step at a time, each a
//! full Markdown body (maths, images, GIFs, code, tables, diagrams) drawn
//! by a small reader of its own. Previous/Next buttons, dots, arrow keys
//! (focused or hovered), Home/End, sideways swipes, and a full-screen
//! presenter. The card's height glides between steps.
use crate::decorations::ReaderView;
use crate::graphics::GraphicsPreview;
use crate::i18n::tr;
use crate::note;
use gtk::{gdk, gio, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Up to this many steps show dots; longer decks show a slider.
const MAX_DOTS: usize = 15;
/// Pictures inside a card stop at this height, so a step reads as a slide.
const PICTURE_HEIGHT: f64 = 360.0;
/// Horizontal padding of the card (CSS `.step-cards` padding, both sides).
/// The card's horizontal padding and its 1 px border, each side. The
/// steps get the card's width less this, so the card never asks for more
/// than its column: 2 px more fed back through the reader's width into
/// the Split pane and grew it a step at a time, freezing the window
/// ("layout continuously requested").
const PADDING: i32 = 2 * (26 + 1);
const PRESENTER_PADDING: i32 = 2 * (44 + 1);

/// What a deck needs to draw its steps: the note (for its pictures) and
/// the reading size.
#[derive(Clone)]
pub(super) struct Context {
    pub file: gio::File,
    pub format: note::Format,
    pub size: f64,
}

/// Whether `source` (an `smd-steps` block's body) is a deck.
pub(super) fn valid(source: &str) -> bool {
    smd_document::parse_steps(source).is_some()
}

/// One step's body: its reader and that reader's pictures and formulas.
struct Body {
    view: gtk::TextView,
    graphics: Option<Rc<GraphicsPreview>>,
    nested: Vec<Rc<Deck>>,
}

impl Body {
    fn new(markdown: &str, context: &Context, size: f64, picture: f64) -> Self {
        let view = ReaderView::new();
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_focusable(false);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_pixels_inside_wrap(5);
        view.set_hexpand(true);
        view.add_css_class("document-read");
        view.add_css_class("step-cards-body");
        let blocks = smd_document::rich_presentation(markdown);
        let (buffer, graphics, decorations, _, code, _) = crate::preview_buffer(&blocks, size, false, false);
        // The card's padding frames the step: no margin above its first
        // block or below its last.
        let flush = gtk::TextTag::builder().pixels_above_lines(0).build();
        let flush_end = gtk::TextTag::builder().pixels_below_lines(0).build();
        buffer.tag_table().add(&flush);
        buffer.tag_table().add(&flush_end);
        // A picture paragraph starts with an empty line: hide it, so the
        // picture itself is the first line.
        let mut first = buffer.start_iter();
        while first.char() == '\n' && !first.is_end() {
            first.forward_char();
        }
        if first.offset() > 0 {
            let hidden = gtk::TextTag::builder().invisible(true).build();
            buffer.tag_table().add(&hidden);
            buffer.apply_tag(&hidden, &buffer.start_iter(), &first);
        }
        let mut first_end = first;
        first_end.forward_line();
        buffer.apply_tag(&flush, &buffer.start_iter(), &first_end);
        let mut last_start = buffer.end_iter();
        last_start.set_line_offset(0);
        if last_start.offset() == buffer.end_iter().offset() {
            last_start.backward_line();
        }
        buffer.apply_tag(&flush_end, &last_start, &buffer.end_iter());
        let reader = view.downcast_ref::<ReaderView>().unwrap();
        reader.install(&buffer, decorations);
        let (decks, code): (Vec<_>, Vec<_>) = code.into_iter().partition(|header| header.language == "smd-steps");
        reader.mount_code(code, context.file.parent().and_then(|folder| folder.path()));
        let nested = reader.mount_steps(decks, &Context { size, ..context.clone() });
        let graphics = GraphicsPreview::new(&view, &buffer, graphics, context.file.clone(), context.format.clone(), size);
        if let Some(graphics) = &graphics {
            graphics.set_max_picture_height(picture);
            if size > context.size * 1.2 {
                // The presenter: diagrams fill the slide.
                graphics.set_picture_scale(2.2);
            }
        }
        crate::links::connect_reader(&view);
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        let target = view.downgrade();
        let pictures = graphics.as_ref().map(Rc::downgrade);
        click.connect_released(move |gesture, presses, x, y| {
            let (Some(view), Some(graphics)) = (target.upgrade(), pictures.as_ref().and_then(Weak::upgrade)) else {
                return;
            };
            if presses == 1 {
                if let Some(root) = outermost_overlay(view.upcast_ref()) {
                    if graphics.open_diagram(&root, x, y, |_, _, _| {}) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            }
        });
        view.add_controller(click);
        // Formulas and pictures load once the step is on screen and laid
        // out (a freshly mapped view has no height yet).
        let weak = graphics.as_ref().map(Rc::downgrade);
        view.connect_map(move |view| {
            let weak = weak.clone();
            view.add_tick_callback(move |view, _| {
                if view.height() == 0 && view.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                if let Some(graphics) = weak.as_ref().and_then(Weak::upgrade) {
                    graphics.schedule();
                }
                glib::ControlFlow::Break
            });
        });
        Self { view, graphics, nested }
    }

    fn resize(&self, width: i32) {
        self.view.set_size_request(width.max(1), -1);
        if let Some(reader) = self.view.downcast_ref::<ReaderView>() {
            reader.resize_tables(width);
        }
        if let Some(graphics) = &self.graphics {
            graphics.resize_pictures(width);
        }
        for deck in &self.nested {
            deck.resize(width);
        }
    }

    fn set_picture_height(&self, height: f64, width: i32) {
        if let Some(graphics) = &self.graphics {
            graphics.set_max_picture_height(height);
            graphics.resize_pictures(width);
        }
    }

    fn schedule(&self) {
        if let Some(graphics) = &self.graphics {
            graphics.schedule();
        }
    }
}

/// The app's root overlay (where viewers and toasts go): the outermost
/// overlay above `widget`.
fn outermost_overlay(widget: &gtk::Widget) -> Option<gtk::Overlay> {
    let mut found = None;
    let mut current = widget.parent();
    while let Some(widget) = current {
        if let Some(overlay) = widget.downcast_ref::<gtk::Overlay>() {
            found = Some(overlay.clone());
        }
        current = widget.parent();
    }
    found
}

pub(super) struct Deck {
    root: gtk::Box,
    stage: gtk::Stack,
    progress: gtk::Label,
    previous: gtk::Button,
    next: gtk::Button,
    dots: Vec<gtk::Button>,
    slider: Option<crate::slider::Slider>,
    intro: Option<Body>,
    bodies: Vec<Body>,
    labels: Vec<String>,
    title: String,
    current: Cell<usize>,
    source: String,
    context: Context,
    presenting: bool,
    /// The deck this presenter mirrors (to hand the step back on exit).
    origin: RefCell<Weak<Deck>>,
    scroll_watch: RefCell<Option<(glib::WeakRef<gtk::Adjustment>, glib::SignalHandlerId)>>,
    swiped: Cell<bool>,
    swipe: Cell<f64>,
    /// In the presenter: the heading, the step's own scroller and the
    /// controls, so the card fits the screen with the controls in view.
    fitting: Option<(gtk::Box, gtk::ScrolledWindow, gtk::Box)>,
}

thread_local! {
    /// The deck under the pointer, for arrow keys while it is hovered.
    static HOVERED: RefCell<Weak<Deck>> = RefCell::new(Weak::new());
}

impl Deck {
    /// The deck for `source`, or `None` when it is not a valid deck.
    pub(super) fn new(source: &str, context: &Context) -> Option<Rc<Self>> {
        Self::build(source, context, false, 0)
    }

    fn build(source: &str, context: &Context, presenting: bool, start: usize) -> Option<Rc<Self>> {
        let deck = smd_document::parse_steps(source)?;
        let size = if presenting { context.size * 1.45 } else { context.size };
        let count = deck.steps.len();
        let labels: Vec<String> = (0..count).map(|index| deck.label(index)).collect();
        let title = deck.title.trim().to_owned();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Group)
            .focusable(true)
            .css_classes(["step-cards"])
            .build();
        if presenting {
            root.add_css_class("step-cards-presenting");
        }
        let name = if title.is_empty() { tr("Step") } else { title.as_str() };
        root.update_property(&[gtk::accessible::Property::Label(&trf!("{title} step cards", title = name))]);

        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        heading.add_css_class("step-cards-heading");
        let title_label = gtk::Label::builder()
            .label(&title)
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["step-cards-title"])
            .build();
        title_label.set_visible(!title.is_empty());
        heading.append(&title_label);
        if title.is_empty() {
            heading.append(&gtk::Box::builder().hexpand(true).build());
        }
        let progress = gtk::Label::builder().css_classes(["step-cards-progress"]).valign(gtk::Align::Center).build();
        heading.append(&progress);
        let present = if presenting {
            crate::chrome::action_button("smd-fullscreen-exit-symbolic", tr("Exit presentation (Esc)"))
        } else {
            crate::chrome::action_button("smd-fullscreen-symbolic", tr("Present full screen"))
        };
        present.add_css_class("step-cards-present");
        present.set_valign(gtk::Align::Center);
        heading.append(&present);
        root.append(&heading);

        // Pictures stay short enough that a step reads as one slide; in the
        // presenter, under half the screen.
        let picture = if presenting {
            gdk::Display::default()
                .and_then(|display| display.monitors().item(0).and_downcast::<gdk::Monitor>())
                .map_or(480.0, |monitor| f64::from(monitor.geometry().height()) * 0.44)
        } else {
            PICTURE_HEIGHT * size / crate::fonts::DEFAULT_SIZE
        };
        let intro = (!deck.intro.is_empty()).then(|| Body::new(&deck.intro, context, size, picture));
        if let Some(intro) = &intro {
            intro.view.add_css_class("step-cards-intro");
            root.append(&intro.view);
        }

        let stage = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(220)
            // A text view that was never laid out reports a stale height,
            // so the stage follows the shown step and glides between
            // heights instead of reserving the tallest.
            .vhomogeneous(false)
            .hhomogeneous(true)
            .interpolate_size(true)
            .css_classes(["step-cards-stage"])
            .build();
        let mut bodies = Vec::with_capacity(count);
        for (index, step) in deck.steps.iter().enumerate() {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
            page.add_css_class("step-cards-page");
            page.append(
                &gtk::Label::builder()
                    .label(&trf!("Step {number}", number = index + 1).to_uppercase())
                    .xalign(0.0)
                    .css_classes(["step-cards-kicker"])
                    .build(),
            );
            let label = gtk::Label::builder()
                .label(&labels[index])
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(["step-cards-step-title"])
                .build();
            page.append(&label);
            let body = Body::new(&step.body, context, size, picture);
            body.view.set_visible(!step.body.trim().is_empty());
            page.append(&body.view);
            stage.add_named(&page, Some(&index.to_string()));
            bodies.push(body);
        }
        // The presenter never runs off the screen: a step taller than the
        // room left under the heading and above the controls scrolls in
        // place (see `fit_presenter`), so Previous/Next stay visible.
        let step_scroller = presenting.then(|| {
            let scroller = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vscrollbar_policy(gtk::PolicyType::Automatic)
                .propagate_natural_height(true)
                .child(&stage)
                .css_classes(["step-cards-scroller"])
                .build();
            root.append(&scroller);
            scroller
        });
        if step_scroller.is_none() {
            root.append(&stage);
        }

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        controls.add_css_class("step-cards-controls");
        // The arrows point the way the row reads (mirrored in RTL).
        let rtl = gtk::Widget::default_direction() == gtk::TextDirection::Rtl;
        let (back, forward) = if rtl { ("›", "‹") } else { ("‹", "›") };
        let previous = gtk::Button::builder().css_classes(["step-cards-arrow"]).build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.append(&gtk::Label::builder().label(back).css_classes(["step-cards-glyph"]).build());
        row.append(&gtk::Label::new(Some(tr("Previous"))));
        previous.set_child(Some(&row));
        crate::glass::tip(&previous, tr("Previous step (←)"));
        let next = gtk::Button::builder().css_classes(["step-cards-arrow", "step-cards-next"]).build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.append(&gtk::Label::new(Some(tr("Next"))));
        row.append(&gtk::Label::builder().label(forward).css_classes(["step-cards-glyph"]).build());
        next.set_child(Some(&row));
        crate::glass::tip(&next, tr("Next step (→)"));
        controls.append(&previous);
        let middle = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .hexpand(true)
            .halign(gtk::Align::Fill)
            .valign(gtk::Align::Center)
            .css_classes(["step-cards-track"])
            .build();
        let mut dots = Vec::new();
        let mut slider = None;
        if count <= MAX_DOTS {
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(4)
                .hexpand(true)
                .halign(gtk::Align::Center)
                .build();
            for (index, label) in labels.iter().enumerate() {
                let dot = gtk::Button::builder()
                    .css_classes(["step-cards-dot"])
                    .valign(gtk::Align::Center)
                    .focus_on_click(false)
                    .build();
                dot.set_child(Some(
                    &gtk::Box::builder()
                        .css_classes(["step-cards-dot-mark"])
                        .halign(gtk::Align::Center)
                        .valign(gtk::Align::Center)
                        .build(),
                ));
                let name = trf!("Step {number}: {label}", number = index + 1, label = label);
                dot.set_tooltip_text(Some(&name));
                dot.update_property(&[gtk::accessible::Property::Label(&name)]);
                row.append(&dot);
                dots.push(dot);
            }
            middle.append(&row);
        } else {
            let bar = crate::slider::Slider::with_range(1.0, count as f64, 1.0);
            bar.set_hexpand(true);
            bar.set_valign(gtk::Align::Center);
            bar.update_property(&[gtk::accessible::Property::Label(tr("Step"))]);
            middle.append(&bar);
            slider = Some(bar);
        }
        controls.append(&middle);
        controls.append(&next);
        root.append(&controls);

        let deck = Rc::new(Self {
            root,
            stage,
            progress,
            previous,
            next,
            dots,
            slider,
            intro,
            bodies,
            labels,
            title,
            current: Cell::new(usize::MAX),
            source: source.to_owned(),
            context: context.clone(),
            presenting,
            origin: RefCell::new(Weak::new()),
            scroll_watch: RefCell::new(None),
            swiped: Cell::new(false),
            swipe: Cell::new(0.0),
            fitting: step_scroller.map(|scroller| (heading, scroller, controls)),
        });
        deck.show(start.min(count - 1), false);
        deck.connect(&present);
        Some(deck)
    }

    pub(super) fn widget(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn connect(self: &Rc<Self>, present: &gtk::Button) {
        let weak = Rc::downgrade(self);
        self.previous.connect_clicked(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.step(-1);
            }
        });
        let weak = Rc::downgrade(self);
        self.next.connect_clicked(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.step(1);
            }
        });
        for (index, dot) in self.dots.iter().enumerate() {
            let weak = Rc::downgrade(self);
            dot.connect_clicked(move |_| {
                if let Some(deck) = weak.upgrade() {
                    deck.show(index, true);
                }
            });
        }
        if let Some(slider) = &self.slider {
            let weak = Rc::downgrade(self);
            slider.connect_value_changed(move |slider| {
                if let Some(deck) = weak.upgrade() {
                    deck.show((slider.value().round() as usize).saturating_sub(1), true);
                }
            });
        }
        let weak = Rc::downgrade(self);
        present.connect_clicked(move |_| {
            if let Some(deck) = weak.upgrade() {
                if deck.presenting {
                    deck.close_presenter();
                } else {
                    deck.present();
                }
            }
        });

        // Keys go to the card before its steps' readers see them.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(deck) = weak.upgrade() else { return glib::Propagation::Proceed };
            if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
                return glib::Propagation::Proceed;
            }
            if deck.key(key, true) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.root.add_controller(keys);

        // A click anywhere on the card focuses it (for the arrow keys)
        // without stealing clicks from its buttons, links and pictures; a
        // press on its own surface is claimed so the page's reader keeps
        // its selection and does not take the focus back.
        let focus = gtk::GestureClick::new();
        focus.set_propagation_phase(gtk::PropagationPhase::Capture);
        focus.connect_pressed(|gesture, _, _, _| {
            if let Some(widget) = gesture.widget() {
                widget.grab_focus();
            }
        });
        self.root.add_controller(focus);
        let claim = gtk::GestureClick::new();
        claim.connect_pressed(|gesture, _, x, y| {
            let Some(root) = gesture.widget() else { return };
            // Buttons, dots, the slider and the steps' own text keep their
            // presses; only the card's bare surface is claimed.
            let mut widget = root.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(current) = widget {
                if current == root {
                    break;
                }
                if current.is::<gtk::Button>() || current.is::<gtk::TextView>() || current.has_css_class("step-cards-track") {
                    return;
                }
                widget = current.parent();
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        self.root.add_controller(claim);

        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_enter(move |_, _, _| {
            HOVERED.with(|hovered| hovered.replace(weak.clone()));
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            HOVERED.with(|hovered| {
                if hovered.borrow().ptr_eq(&weak) {
                    hovered.replace(Weak::new());
                }
            });
        });
        self.root.add_controller(motion);

        // Sideways touchpad swipes (and tilt wheels) turn the steps; one
        // step per swipe. Vertical scrolling still moves the page.
        let swipe = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = Rc::downgrade(self);
        swipe.connect_scroll_begin(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.swipe.set(0.0);
                deck.swiped.set(false);
            }
        });
        let weak = Rc::downgrade(self);
        swipe.connect_scroll_end(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.swipe.set(0.0);
                deck.swiped.set(false);
            }
        });
        let weak = Rc::downgrade(self);
        swipe.connect_scroll(move |controller, dx, dy| {
            let Some(deck) = weak.upgrade() else { return glib::Propagation::Proceed };
            if dx.abs() <= dy.abs() || controller.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            let rtl = deck.root.direction() == gtk::TextDirection::Rtl;
            let forward = (dx > 0.0) != rtl;
            if controller.unit() == gdk::ScrollUnit::Wheel {
                deck.step(if forward { 1 } else { -1 });
                return glib::Propagation::Stop;
            }
            if deck.swiped.get() {
                return glib::Propagation::Stop;
            }
            let total = deck.swipe.get() + dx;
            deck.swipe.set(total);
            if total.abs() > 46.0 {
                deck.swiped.set(true);
                deck.step(if (total > 0.0) != rtl { 1 } else { -1 });
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(swipe);

        // Pictures load (and GIFs play) only near the screen: the steps
        // leave the page's drawing while the card is far off screen.
        let weak = Rc::downgrade(self);
        self.root.connect_map(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.watch_scrolling();
                deck.update_visibility();
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_unmap(move |_| {
            if let Some(deck) = weak.upgrade() {
                if let Some((adjustment, handler)) = deck.scroll_watch.take() {
                    if let Some(adjustment) = adjustment.upgrade() {
                        adjustment.disconnect(handler);
                    }
                }
            }
        });
    }

    fn watch_scrolling(self: &Rc<Self>) {
        if self.scroll_watch.borrow().is_some() {
            return;
        }
        let Some(scroller) = self.root.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else {
            return;
        };
        let adjustment = scroller.vadjustment();
        let weak = Rc::downgrade(self);
        let handler = adjustment.connect_value_changed(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.update_visibility();
            }
        });
        self.scroll_watch.replace(Some((adjustment.downgrade(), handler)));
    }

    /// Hide the stage while the card is more than a screen away.
    fn update_visibility(&self) {
        let near = self
            .root
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_then(|scroller| {
                let bounds = self.root.compute_bounds(&scroller)?;
                let height = scroller.height() as f32;
                Some(bounds.y() + bounds.height() > -height && bounds.y() < 2.0 * height)
            })
            .unwrap_or(true);
        if self.stage.is_child_visible() != near {
            self.stage.set_child_visible(near);
        }
        if near {
            if let Some(body) = self.bodies.get(self.current.get()) {
                body.schedule();
            }
            if let Some(intro) = &self.intro {
                intro.schedule();
            }
        }
    }

    /// Handle a navigation key; `focused` allows the keys a hovered (but
    /// unfocused) card leaves to the page.
    fn key(self: &Rc<Self>, key: gdk::Key, focused: bool) -> bool {
        let rtl = self.root.direction() == gtk::TextDirection::Rtl;
        match key {
            gdk::Key::Left | gdk::Key::KP_Left => self.step(if rtl { 1 } else { -1 }),
            gdk::Key::Right | gdk::Key::KP_Right => self.step(if rtl { -1 } else { 1 }),
            gdk::Key::Page_Up | gdk::Key::KP_Page_Up if focused => self.step(-1),
            gdk::Key::Page_Down | gdk::Key::KP_Page_Down | gdk::Key::space if focused => self.step(1),
            gdk::Key::Home | gdk::Key::KP_Home if focused => self.show(0, true),
            gdk::Key::End | gdk::Key::KP_End if focused => self.show(usize::MAX, true),
            gdk::Key::Escape if self.presenting => self.close_presenter(),
            gdk::Key::F5 | gdk::Key::f if focused && !self.presenting => self.present(),
            _ => return false,
        }
        true
    }

    fn step(&self, delta: isize) {
        let target = self.current.get() as isize + delta;
        if target >= 0 && (target as usize) < self.bodies.len() {
            self.show(target as usize, true);
        }
    }

    fn show(&self, index: usize, announce: bool) {
        let count = self.bodies.len();
        let index = index.min(count - 1);
        let before = self.current.replace(index);
        if before == index {
            return;
        }
        let rtl = self.root.direction() == gtk::TextDirection::Rtl;
        self.stage.set_transition_type(if before == usize::MAX {
            gtk::StackTransitionType::None
        } else if (index > before) != rtl {
            gtk::StackTransitionType::SlideLeft
        } else {
            gtk::StackTransitionType::SlideRight
        });
        self.stage.set_visible_child_name(&index.to_string());
        self.progress.set_text(&format!("{} / {}", index + 1, count));
        self.previous.set_sensitive(index > 0);
        self.next.set_sensitive(index + 1 < count);
        for (position, dot) in self.dots.iter().enumerate() {
            if position == index {
                dot.add_css_class("current");
            } else {
                dot.remove_css_class("current");
            }
            if position < index {
                dot.add_css_class("done");
            } else {
                dot.remove_css_class("done");
            }
        }
        if let Some(slider) = &self.slider {
            if (slider.value() - (index + 1) as f64).abs() > 0.5 {
                slider.set_value((index + 1) as f64);
            }
        }
        let place = trf!("Step {number} of {count}: {label}", number = index + 1, count = count, label = self.labels[index]);
        self.root.update_property(&[gtk::accessible::Property::Description(&place)]);
        if announce {
            self.root.announce(&place, gtk::AccessibleAnnouncementPriority::Medium);
        }
        self.bodies[index].schedule();
    }

    /// Fit the card to the reading column.
    pub(super) fn resize(&self, width: i32) {
        let width = width.max(1);
        if !self.presenting {
            self.root.set_size_request(width, -1);
        }
        let inner = (width - if self.presenting { PRESENTER_PADDING } else { PADDING }).max(1);
        if let Some(intro) = &self.intro {
            intro.resize(inner);
        }
        for body in &self.bodies {
            body.resize(inner);
        }
    }

    /// Show the deck full screen at a larger size; Esc returns.
    fn present(self: &Rc<Self>) {
        let Some(parent) = self.root.root().and_downcast::<gtk::Window>() else { return };
        let Some(copy) = Self::build(&self.source, &self.context, true, self.current.get()) else { return };
        copy.origin.replace(Rc::downgrade(self));
        let window = gtk::Window::builder()
            .transient_for(&parent)
            .modal(true)
            .decorated(false)
            .title(if self.title.is_empty() { tr("Step") } else { self.title.as_str() })
            .css_classes(["supermd-window", "step-present"])
            .build();
        let frame = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .css_classes(["step-present-frame"])
            .build();
        frame.append(&copy.root);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&frame)
            .build();
        window.set_child(Some(&scroller));
        // Fit again whenever the window's size settles (fullscreen, a
        // monitor change): cheap, and only on a size change.
        let last = Cell::new((0, 0));
        let target = Rc::downgrade(&copy);
        window.add_tick_callback(move |window, _| {
            let size = (window.width(), window.height());
            if size.0 > 0 && last.replace(size) != size {
                if let Some(copy) = target.upgrade() {
                    copy.fit_presenter(size.0, size.1);
                }
            }
            glib::ControlFlow::Continue
        });
        // The steps' text grows with the presenter (their size is CSS).
        let provider = gtk::CssProvider::new();
        let px = self.context.size * crate::settings::system_text_scale() * 1.45;
        provider.load_from_string(&format!(".step-cards-presenting textview.document-read {{ font-size: {px:.1}px; }}"));
        let display = WidgetExt::display(&window);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20);
        let held = RefCell::new(Some(copy.clone()));
        let fit = {
            let copy = Rc::downgrade(&copy);
            move |window: &gtk::Window| {
                if let Some(copy) = copy.upgrade() {
                    copy.fit_presenter(window.width(), window.height());
                }
            }
        };
        window.connect_default_width_notify(fit.clone());
        window.connect_maximized_notify(fit.clone());
        window.connect_fullscreened_notify(fit.clone());
        window.connect_map(move |window| {
            let window = window.clone();
            let fit = fit.clone();
            glib::idle_add_local_once(move || fit(&window));
        });
        window.connect_close_request(move |window| {
            gtk::style_context_remove_provider_for_display(&WidgetExt::display(window), &provider);
            if let Some(copy) = held.take() {
                if let Some(origin) = copy.origin.borrow().upgrade() {
                    origin.show(copy.current.get(), false);
                    origin.root.grab_focus();
                }
            }
            glib::Propagation::Proceed
        });
        window.fullscreen();
        window.present();
        copy.root.grab_focus();
    }

    /// Size the presenter's card to a `width` x `height` window: as wide as
    /// reads well, and never taller than the window. Pictures take the room
    /// the heading, step title and controls leave; a longer step scrolls
    /// inside the card.
    fn fit_presenter(&self, width: i32, height: i32) {
        let Some((heading, scroller, controls)) = &self.fitting else { return };
        let card = (f64::from(width) * 0.88).min(1600.0) as i32;
        self.root.set_size_request(card, -1);
        self.resize(card);
        let inner = (card - PRESENTER_PADDING).max(1);
        let natural = |widget: &gtk::Widget| widget.measure(gtk::Orientation::Vertical, inner).1;
        let intro = self.intro.as_ref().map_or(0, |intro| natural(intro.view.upcast_ref()));
        // Frame padding (2 x 28), card padding (26 + 22), the controls' rule
        // and gaps (~40), and a little air.
        let chrome = 56 + 48 + 40 + 24 + natural(heading.upcast_ref()) + natural(controls.upcast_ref()) + intro;
        let room = (height - chrome).max(160);
        scroller.set_max_content_height(room);
        // The step's kicker and title (~ 2 lines) and a few lines of text
        // share the room with its picture.
        let picture = (f64::from(room) * 0.62 - 90.0).max(140.0);
        for body in &self.bodies {
            body.set_picture_height(picture, inner);
        }
    }

    fn close_presenter(&self) {
        if let Some(window) = self.root.root().and_downcast::<gtk::Window>() {
            window.close();
        }
    }
}

/// Arrow keys over a hovered (unfocused) card in the reader turn its
/// steps; everything else stays with the page. Attach to the Read view.
pub(super) fn hover_keys(view: &gtk::TextView) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = view.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        if state.intersects(
            gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK,
        ) {
            return glib::Propagation::Proceed;
        }
        if !matches!(key, gdk::Key::Left | gdk::Key::Right | gdk::Key::KP_Left | gdk::Key::KP_Right) {
            return glib::Propagation::Proceed;
        }
        let Some(view) = target.upgrade() else { return glib::Propagation::Proceed };
        let Some(deck) = HOVERED.with(|hovered| hovered.borrow().upgrade()) else {
            return glib::Propagation::Proceed;
        };
        if !deck.root.is_mapped() || !deck.root.is_ancestor(&view) {
            return glib::Propagation::Proceed;
        }
        if deck.key(key, false) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    view.add_controller(keys);
}

#[cfg(test)]
mod tests {
    use super::{Context, Deck};
    use gtk::{gio, prelude::*};

    /// A card resized to a column never asks for more width than it: any
    /// excess fed back through the reader into the Split pane, which grew
    /// a step at a time and froze the window.
    #[gtk::test]
    fn a_resized_card_never_asks_for_more_than_its_column() {
        let source = "{\"title\": \"Deck\", \"steps\": [{\"label\": \"One\", \"description\": \"Some prose for the first step.\"}, {\"label\": \"Two\", \"description\": \"More prose.\"}]}";
        let context = Context {
            file: gio::File::for_path("/nonexistent/note.md"),
            format: crate::note::Format::Markdown { utf8_bom: false },
            size: 18.0,
        };
        // The app's stylesheet: the card's padding and border.
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let deck = Deck::new(source, &context).expect("a deck");
        for width in [360, 517, 712, 1100] {
            deck.resize(width);
            let (minimum, _, _, _) = deck.widget().measure(gtk::Orientation::Horizontal, -1);
            assert!(minimum <= width, "a {width} px column: the card asks for {minimum} px");
        }
    }
}
