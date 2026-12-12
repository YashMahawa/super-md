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
        // A display formula's own line break starts its range: hiding it
        // would hide the typeset formula that replaces the range too.
        let display = buffer.tag_table().lookup("display-graphic");
        while first.char() == '\n' && !first.is_end() && !display.as_ref().is_some_and(|tag| first.has_tag(tag)) {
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
        // Pictures, tables, code and formulas copy from the right-click
        // menu, and pictures from a hover button, as in the note.
        let probe = graphics.as_ref().map(|graphics| crate::media_copy::graphics_probe(Rc::downgrade(graphics)));
        crate::context_menu::attach(view.upcast_ref(), probe.clone(), None);
        if let Some(probe) = probe {
            crate::media_copy::attach_hover(view.upcast_ref(), probe);
        }
        // A click on a picture opens the viewer. The note's view gets the
        // click (its pick stops at the card), so it passes it on here as
        // `card.open-at`; a card in a card passes it on again.
        view.add_css_class("step-card-view");
        let open_at = gio::SimpleAction::new("open-at", Some(glib::VariantTy::new("(dd)").unwrap()));
        let target = view.downgrade();
        let pictures = graphics.as_ref().map(Rc::downgrade);
        open_at.connect_activate(move |_, parameter| {
            let (Some(view), Some((x, y))) = (target.upgrade(), parameter.and_then(|value| value.get::<(f64, f64)>())) else {
                return;
            };
            let Some(text) = view.downcast_ref::<gtk::TextView>() else { return };
            if open_click(text, x, y) {
                return;
            }
            if crate::media_copy::on_button(text, x, y) {
                return;
            }
            if let (Some(graphics), Some(root)) = (pictures.as_ref().and_then(Weak::upgrade), outermost_overlay(view.upcast_ref())) {
                graphics.open_diagram(&root, x, y, |_, _, _| {});
            }
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&open_at);
        view.insert_action_group("card", Some(&actions));
        // In the presenter there is no enclosing note view to pass picture
        // clicks down to the slide. Links still use connect_reader above.
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = view.downgrade();
        click.connect_released(move |gesture, count, x, y| {
            let Some(view) = target.upgrade() else { return };
            if count != 1 || !view.root().is_some_and(|root| root.has_css_class("step-present")) {
                return;
            }
            if crate::links::iter_at(&view, x, y).is_some_and(|iter| {
                iter.paintable().is_some() && crate::links::href_at(&iter).is_none()
            }) && !crate::media_copy::on_button(&view, x, y) {
                let _ = view.activate_action("card.open-at", Some(&(x, y).to_variant()));
                gesture.set_state(gtk::EventSequenceState::Claimed);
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
            self.view.queue_resize();
        }
    }

    fn schedule(&self) {
        if let Some(graphics) = &self.graphics {
            graphics.schedule();
        }
    }

    fn preload(&self) {
        if let Some(graphics) = &self.graphics {
            graphics.preload();
        }
    }
}

/// Passes a click at (`x`, `y`) in `view` on to the step card under it:
/// GTK's pick stops at the text window, short of anchored widgets, so the
/// card's buttons and pictures never see it. Returns whether a button
/// took it (the caller claims the click so it is not handled twice).
pub(super) fn open_click(view: &gtk::TextView, x: f64, y: f64) -> bool {
    let point = gtk::graphene::Point::new(x as f32, y as f32);
    // Any button anchored in the page: a step card's, a code block's
    // fold row and copy button.
    if let Some(button) = button_at(view.upcast_ref(), view, &point) {
        button.emit_clicked();
        return true;
    }
    if let Some((inner, point)) = crate::context_menu::nested_view(view, x, y, "step-card-view") {
        let _ = inner.activate_action("card.open-at", Some(&(f64::from(point.x()), f64::from(point.y())).to_variant()));
    }
    false
}

thread_local! {
    static LIT: RefCell<glib::WeakRef<gtk::Button>> = RefCell::new(glib::WeakRef::new());
}

/// Hover for buttons anchored in Read: the reader's pick stops at the
/// text view's child layer, so they never see the pointer themselves.
/// Lights the button under (`x`, `y`) as `:hover` and reports whether
/// there is one, for the pointer cursor.
pub(super) fn hover_button(view: &gtk::TextView, x: Option<(f64, f64)>) -> bool {
    let found = x.and_then(|(x, y)| button_at(view.upcast_ref(), view, &gtk::graphene::Point::new(x as f32, y as f32)));
    LIT.with(|lit| {
        let previous = lit.borrow().upgrade();
        if previous != found {
            if let Some(previous) = previous {
                previous.unset_state_flags(gtk::StateFlags::PRELIGHT);
            }
            if let Some(button) = &found {
                button.set_state_flags(gtk::StateFlags::PRELIGHT, false);
            }
            lit.borrow().set(found.as_ref());
        }
    });
    found.is_some()
}

/// The innermost sensitive button in `widget` under `point` (in `view`'s
/// coordinates), including those in a card nested in a card.
fn button_at(widget: &gtk::Widget, view: &gtk::TextView, point: &gtk::graphene::Point) -> Option<gtk::Button> {
    let mut child = widget.first_child();
    while let Some(current) = child {
        if current.is_drawable() && current.compute_bounds(view).is_some_and(|bounds| bounds.contains_point(point)) {
            if let Some(found) = button_at(&current, view, point) {
                return Some(found);
            }
            if let Some(button) = current.downcast_ref::<gtk::Button>().filter(|button| button.is_sensitive()) {
                return Some(button.clone());
            }
        }
        child = current.next_sibling();
    }
    None
}

/// How far a presented step's text grows past the presenter's size: a
/// caption beside or under a picture stays near body size, so a short one
/// does not fill the side in display type; text alone grows more.
const SIDE_CAP: f64 = 1.12;
const UNDER_CAP: f64 = 1.1;
const ALONE_CAP: f64 = 1.4;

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

/// Gap between a presented step's media and its text.
const SIDE_GAP: i32 = 48;
/// The reader's card puts a picture beside its text from this inner width.
const INLINE_BESIDE: i32 = 860;
const INLINE_GAP: i32 = 28;

/// A presented step: its layout, its text (rebuilt at the size that fits)
/// and its media.
struct Slide {
    shape: crate::step_layout::Shape,
    text: String,
    header: gtk::Box,
    text_scroller: gtk::ScrolledWindow,
    media: Option<Body>,
    /// The text's size (the reader's points), fitted to its region.
    size: Cell<f64>,
    /// The media's height and width (shrunk while the step overflows).
    media_size: Cell<(f64, i32)>,
    /// The smallest size that ran past its region since the last fit: the
    /// text never grows back to it, so growing and shrinking settle.
    ceiling: Cell<f64>,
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
    bodies: Vec<RefCell<Body>>,
    /// The presenter's layout of each step (empty in the reader).
    slides: Vec<Slide>,
    /// In the reader, a step with a tall or square picture and some text:
    /// its row (side by side once the card is wide) and the picture.
    /// Also the picture's shape and the card's picture height, which size
    /// its column.
    inline: Vec<Option<(gtk::Box, Body, f64, f64)>>,
    /// The presenter's CSS (per-step text sizes).
    sizing: RefCell<Option<(gtk::CssProvider, std::collections::BTreeSet<u32>)>>,
    labels: Vec<String>,
    title: String,
    current: Cell<usize>,
    source: String,
    context: Context,
    presenting: bool,
    /// The deck this presenter mirrors (to hand the step back on exit).
    origin: RefCell<Weak<Deck>>,
    scroll_watch: RefCell<Option<(glib::WeakRef<gtk::Adjustment>, [glib::SignalHandlerId; 2])>>,
    /// A visibility check is queued for after the next layout.
    recheck: Cell<bool>,
    swiped: Cell<bool>,
    swipe: Cell<f64>,
    /// In the presenter: the heading, the step's own scroller and the
    /// controls, so the card fits the screen with the controls in view.
    fitting: Option<(gtk::Box, gtk::ScrolledWindow, gtk::Box)>,
    /// In the presenter: the room for a step, the tallest a picture may be,
    /// and each step's picture height (shrunk only while it overflows).
    room: Cell<i32>,
    tallest: Cell<f64>,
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
            .transition_duration(250)
            // A text view that was never laid out reports a stale height,
            // so the stage follows the shown step and glides between
            // heights instead of reserving the tallest.
            .vhomogeneous(false)
            .hhomogeneous(true)
            .interpolate_size(true)
            .css_classes(["step-cards-stage"])
            .build();
        let mut bodies = Vec::with_capacity(count);
        let mut slides = Vec::new();
        let mut inline = Vec::new();
        for (index, step) in deck.steps.iter().enumerate() {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
            page.add_css_class("step-cards-page");
            let header = gtk::Box::new(gtk::Orientation::Vertical, 0);
            header.append(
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
            header.append(&label);
            if !presenting {
                page.append(&header);
                // The presenter's rule, scaled down: a tall or square
                // picture with something to say sits beside its text when
                // the card is wide (see `resize`).
                let (media_text, text) = crate::step_layout::split_media(&step.body);
                let shape = (!media_text.trim().is_empty()).then(|| crate::step_layout::aspect(&media_text, context).unwrap_or(1.0));
                let beside = shape.is_some_and(|aspect| aspect < 1.45)
                    && text.trim().chars().count() >= 40
                    && crate::step_layout::Shape::forced().is_none();
                if beside {
                    let media = Body::new(&media_text, context, size, picture);
                    media.view.add_css_class("step-media");
                    media.view.set_valign(gtk::Align::Center);
                    let body = Body::new(&text, context, size, picture);
                    body.view.set_valign(gtk::Align::Center);
                    body.view.set_hexpand(true);
                    let row = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    row.add_css_class("step-inline-row");
                    row.append(&media.view);
                    row.append(&body.view);
                    page.append(&row);
                    stage.add_named(&page, Some(&index.to_string()));
                    bodies.push(RefCell::new(body));
                    inline.push(Some((row, media, shape.unwrap_or(1.0), picture)));
                    continue;
                }
                let body = Body::new(&step.body, context, size, picture);
                body.view.set_visible(!step.body.trim().is_empty());
                page.append(&body.view);
                stage.add_named(&page, Some(&index.to_string()));
                bodies.push(RefCell::new(body));
                inline.push(None);
                continue;
            }
            // The presenter: media and text side by side, media over a
            // caption, or text alone (see `step_layout`).
            let (media_text, text) = crate::step_layout::split_media(&step.body);
            let has_media = !media_text.trim().is_empty();
            let aspect = has_media.then(|| crate::step_layout::aspect(&media_text, context)).flatten();
            let shape = crate::step_layout::Shape::choose(has_media, aspect, text.trim().chars().count());
            let body = Body::new(&text, context, size, picture);
            body.view.set_visible(!text.trim().is_empty());
            // Scrolls only as a last resort (see `settle_fit`); until then it
            // is as tall as its text.
            let text_scroller = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&body.view)
                .css_classes(["step-text-scroller"])
                .build();
            let media = has_media.then(|| Body::new(&media_text, context, size, picture));
            if let Some(media) = &media {
                media.view.add_css_class("step-media");
                media.view.set_halign(gtk::Align::Center);
                media.view.set_valign(gtk::Align::Center);
                media.view.set_hexpand(false);
            }
            use crate::step_layout::Shape;
            match shape {
                Shape::MediaLeft | Shape::MediaRight => {
                    page.add_css_class("step-shape-beside");
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, SIDE_GAP);
                    row.set_vexpand(true);
                    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    column.set_valign(gtk::Align::Center);
                    column.append(&header);
                    column.append(&text_scroller);
                    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    holder.set_valign(gtk::Align::Center);
                    if let Some(media) = &media {
                        holder.append(&media.view);
                    }
                    if shape == Shape::MediaLeft {
                        row.append(&holder);
                        row.append(&column);
                    } else {
                        row.append(&column);
                        row.append(&holder);
                    }
                    page.append(&row);
                }
                Shape::Stacked => {
                    page.add_css_class("step-shape-stacked");
                    page.append(&header);
                    // The picture and its caption sit together in the
                    // middle of the room under the title.
                    let group = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    group.set_valign(gtk::Align::Center);
                    group.set_vexpand(true);
                    if let Some(media) = &media {
                        group.append(&media.view);
                    }
                    group.append(&text_scroller);
                    page.append(&group);
                }
                Shape::TextOnly => {
                    page.add_css_class("step-shape-text");
                    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    column.set_halign(gtk::Align::Center);
                    column.set_valign(gtk::Align::Center);
                    column.set_vexpand(true);
                    column.append(&header);
                    column.append(&text_scroller);
                    page.append(&column);
                }
            }
            stage.add_named(&page, Some(&index.to_string()));
            bodies.push(RefCell::new(body));
            slides.push(Slide { shape, text, header, text_scroller, media, size: Cell::new(size), media_size: Cell::new((0.0, 0)), ceiling: Cell::new(f64::INFINITY) });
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
            slides,
            inline,
            sizing: RefCell::new(None),
            labels,
            title,
            current: Cell::new(usize::MAX),
            source: source.to_owned(),
            context: context.clone(),
            presenting,
            origin: RefCell::new(Weak::new()),
            scroll_watch: RefCell::new(None),
            recheck: Cell::new(false),
            swiped: Cell::new(false),
            swipe: Cell::new(0.0),
            fitting: step_scroller.map(|scroller| (heading, scroller, controls)),
            room: Cell::new(0),
            tallest: Cell::new(0.0),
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
                if let Some((adjustment, handlers)) = deck.scroll_watch.take() {
                    if let Some(adjustment) = adjustment.upgrade() {
                        for handler in handlers {
                            adjustment.disconnect(handler);
                        }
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
        let moved = adjustment.connect_value_changed(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.check_visibility();
            }
        });
        // A zoom or a jump changes the page's range too.
        let weak = Rc::downgrade(self);
        let changed = adjustment.connect_changed(move |_| {
            if let Some(deck) = weak.upgrade() {
                deck.check_visibility();
            }
        });
        self.scroll_watch.replace(Some((adjustment.downgrade(), [moved, changed])));
    }

    /// Check now, and again once the page is laid out: mid-jump or
    /// mid-zoom the card's bounds are the old layout's, and a card judged
    /// far away then stayed blank until the next scroll.
    fn check_visibility(self: &Rc<Self>) {
        self.update_visibility();
        if self.recheck.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, move || {
            if let Some(deck) = weak.upgrade() {
                deck.recheck.set(false);
                deck.update_visibility();
            }
            glib::ControlFlow::Break
        });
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
            if let Some(body) = self.bodies.get(self.current.get()).map(RefCell::borrow) {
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
        self.bodies[index].borrow().schedule();
        if let Some(media) = self.slides.get(index).and_then(|slide| slide.media.as_ref()) {
            media.schedule();
        }
        if let Some(Some((_, media, _, _))) = self.inline.get(index) {
            media.schedule();
        }
        // The steps either side are typeset and loaded already, so moving
        // to them never shows a blank or half-drawn step.
        for near in [index.checked_sub(1), Some(index + 1)].into_iter().flatten().filter(|near| *near < count) {
            self.bodies[near].borrow().preload();
            if let Some(media) = self.slides.get(near).and_then(|slide| slide.media.as_ref()) {
                media.preload();
            }
            if let Some(Some((_, media, _, _))) = self.inline.get(near) {
                media.preload();
            }
        }
        if self.presenting {
            // The deck's intro opens the presentation; later steps get its
            // room (the title stays in the heading).
            if let Some(intro) = &self.intro {
                intro.view.set_visible(index == 0);
            }
            if let Some(window) = self.root.root().and_downcast::<gtk::Window>() {
                self.fit_presenter(window.width(), window.height());
            }
        }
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
        for (index, body) in self.bodies.iter().enumerate().filter(|_| self.slides.is_empty()) {
            match self.inline.get(index) {
                // Side by side from a wide card: the picture takes ~45%.
                Some(Some((row, media, aspect, height))) if inner >= INLINE_BESIDE => {
                    // As wide as the picture shows at the card's picture
                    // height, between 22% and 50% of the card.
                    let picture = ((height * aspect) as i32 + 24).clamp(inner * 22 / 100, inner / 2);
                    let text = inner - picture - INLINE_GAP;
                    row.set_orientation(gtk::Orientation::Horizontal);
                    row.set_spacing(INLINE_GAP);
                    media.resize(picture);
                    body.borrow().resize(text);
                }
                Some(Some((row, media, _, _))) => {
                    row.set_orientation(gtk::Orientation::Vertical);
                    row.set_spacing(0);
                    media.resize(inner);
                    body.borrow().resize(inner);
                }
                _ => body.borrow().resize(inner),
            }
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
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&scroller));
        window.set_child(Some(&overlay));

        // A transient window does not inherit the document's action group.
        // Return to the note before following a link so jumps are visible.
        let actions = gio::SimpleActionGroup::new();
        let follow = gio::SimpleAction::new("follow-link", Some(glib::VariantTy::STRING));
        let origin = self.root.downgrade();
        let presenter = window.downgrade();
        follow.connect_activate(move |_, parameter| {
            if let (Some(origin), Some(window)) = (origin.upgrade(), presenter.upgrade()) {
                window.close();
                let _ = origin.activate_action("note.follow-link", parameter);
            }
        });
        actions.add_action(&follow);
        window.insert_action_group("note", Some(&actions));
        // Fit again whenever the window's size settles (fullscreen, a
        // monitor change): cheap, and only on a size change.
        let last = Cell::new((0, 0));
        let target = Rc::downgrade(&copy);
        window.add_tick_callback(move |window, _| {
            let size = (window.width(), window.height());
            if let Some(copy) = target.upgrade() {
                if size.0 > 0 && last.replace(size) != size {
                    copy.fit_presenter(size.0, size.1);
                } else {
                    copy.settle_fit();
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
        let sizing = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&display, &sizing, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 21);
        copy.sizing.replace(Some((sizing.clone(), Default::default())));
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
            gtk::style_context_remove_provider_for_display(&WidgetExt::display(window), &sizing);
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
        if width <= 0 || height <= 0 {
            return;
        }
        let card = (width - 24).min(2200).max(320);
        self.root.set_size_request(card, -1);
        self.resize(card);
        let inner = (card - PRESENTER_PADDING).max(1);
        let natural = |widget: &gtk::Widget| widget.measure(gtk::Orientation::Vertical, inner).1;
        let intro = self
            .intro
            .as_ref()
            .filter(|intro| intro.view.is_visible())
            .map_or(0, |intro| natural(intro.view.upcast_ref()));
        // Frame padding (2 x 8), card padding (18 + 14), the controls'
        // rule and gaps (~28), and a little air.
        let chrome = 16 + 32 + 28 + 8 + natural(heading.upcast_ref()) + natural(controls.upcast_ref()) + intro;
        let room = (height - chrome).max(200);
        self.room.set(room);
        self.tallest.set(f64::from(inner));
        // Every step gets the same card: no jumps between steps.
        scroller.set_max_content_height(room);
        scroller.set_min_content_height(room);
        for index in 0..self.slides.len() {
            self.lay_out(index, inner, room, height);
        }
    }

    /// Size step `index`'s regions for a card `inner` wide and `room` tall:
    /// media fill theirs (up to 60% of the screen in a stack), text takes
    /// the largest size its region holds.
    fn lay_out(&self, index: usize, inner: i32, room: i32, screen: i32) {
        use crate::step_layout::Shape;
        let Some(slide) = self.slides.get(index) else { return };
        let header = slide.header.measure(gtk::Orientation::Vertical, -1).1;
        let base = self.context.size * 1.45;
        let chars = slide.text.trim().chars().count() as f64
            + 60.0 * slide.text.matches("\n\n").count() as f64
            + 160.0 * (slide.text.matches("$$").count() / 2 + slide.text.matches("```").count() / 2 + slide.text.matches("\n|").count()) as f64;
        // The size at which this much text about fills `area` (a glyph is
        // ~0.5 em wide, a line 1.6 em tall), within bounds.
        let fit = |area: f64, low: f64, high: f64| -> f64 {
            if chars < 1.0 {
                return base;
            }
            (area * 0.75 / (chars * 0.5 * 1.6)).sqrt().clamp(base * low, base * high)
        };
        let (text_width, text_height, wanted) = match slide.shape {
            Shape::MediaLeft | Shape::MediaRight => {
                let media = ((f64::from(inner - SIDE_GAP)) * 0.58) as i32;
                let text = inner - SIDE_GAP - media;
                if let Some(body) = &slide.media {
                    body.view.set_size_request(media, -1);
                    body.set_picture_height(f64::from(room), media);
                }
                slide.media_size.set((f64::from(room), media));
                let height = room - header;
                (text, height, fit(f64::from(text) * f64::from(height), 0.7, SIDE_CAP))
            }
            Shape::Stacked => {
                let wanted = fit(f64::from(inner) * f64::from(room) * 0.18, 0.7, UNDER_CAP);
                let lines = (chars * 0.5 * wanted / f64::from(inner)).ceil().max(1.0);
                let caption = ((lines * wanted * 1.6) as i32 + 12).min(room / 2);
                let media = (room - header - caption - 16).max(room * 55 / 100).min(screen * 60 / 100);
                if let Some(body) = &slide.media {
                    body.view.set_size_request(inner, -1);
                    body.set_picture_height(f64::from(media), inner);
                }
                slide.media_size.set((f64::from(media), inner));
                (inner, (room - header - media - 16).max(80), wanted)
            }
            Shape::TextOnly => {
                // Prose reads best in a measure; display maths, code and
                // tables use the whole width rather than scroll.
                let wide = ["$$", "```", "\n|"].iter().any(|mark| slide.text.contains(mark));
                let measure = if wide { inner } else { inner.min(1400) };
                let height = room - header;
                (measure, height, fit(f64::from(measure) * f64::from(height), 0.8, ALONE_CAP))
            }
        };
        slide.ceiling.set(f64::INFINITY);
        slide.text_scroller.set_max_content_height(text_height.max(80));
        slide.text_scroller.set_size_request(text_width, -1);
        slide.header.set_size_request(text_width, -1);
        if (wanted / slide.size.get() - 1.0).abs() > 0.06 {
            self.set_text_size(index, wanted);
        }
        self.bodies[index].borrow().resize(text_width);
    }

    /// Rebuild step `index`'s text at `size` (formulas are typeset for it).
    fn set_text_size(&self, index: usize, size: f64) {
        let Some(slide) = self.slides.get(index) else { return };
        let body = Body::new(&slide.text, &self.context, size, f64::from(self.room.get()));
        body.view.set_visible(!slide.text.trim().is_empty());
        let px = (size * crate::settings::system_text_scale()).round() as u32;
        body.view.add_css_class(&format!("step-size-{px}"));
        if let Some((provider, sizes)) = self.sizing.borrow_mut().as_mut() {
            if sizes.insert(px) {
                let css: String = sizes
                    .iter()
                    // Table cells keep the reader's size unless told.
                    .map(|px| format!(".step-cards-presenting textview.document-read.step-size-{px}, .step-cards-presenting textview.document-read.step-size-{px} .table-cell {{ font-size: {px}px; }}\n"))
                    .collect();
                provider.load_from_string(&css);
            }
        }
        slide.text_scroller.set_vscrollbar_policy(gtk::PolicyType::Never);
        slide.text_scroller.set_child(Some(&body.view));
        slide.size.set(size);
        let width = slide.text_scroller.width_request();
        if width > 0 {
            body.resize(width);
        }
        if index == self.current.get() {
            body.schedule();
        } else if index.abs_diff(self.current.get()) == 1 {
            body.preload();
        }
        self.bodies[index].replace(body);
    }

    /// Run each frame while presenting: while the shown step's text runs
    /// past its region it steps down in size (to 70% of the presenter's);
    /// what still does not fit scrolls inside the text column. Never clipped.
    fn settle_fit(&self) {
        let index = self.current.get();
        let Some(slide) = self.slides.get(index) else { return };
        let Some(child) = slide.text_scroller.child() else { return };
        let width = slide.text_scroller.width().max(1);
        // Only what is really laid out on screen: a page sliding in still
        // has its old (or no) allocation.
        let typesetting = self.bodies[index].borrow().graphics.as_ref().is_some_and(|graphics| graphics.busy());
        if !typesetting && child.is_mapped() {
            // A rebuilt step's formulas start once it is on screen.
            self.bodies[index].borrow().schedule();
        }
        if !child.is_visible() || child.height() == 0 || !child.is_mapped() || self.stage.is_transition_running() || typesetting {
            return;
        }
        // First the media give up what the step overflows by (to 35% of
        // the room), so the text keeps its size.
        if let (Some(media), Some((_, stage, _))) = (&slide.media, &self.fitting) {
            // From what is laid out: where the step's text and media end
            // against the bottom of its room.
            let bottom = |widget: &gtk::Widget| widget.compute_bounds(stage).map_or(0, |bounds| (bounds.y() + bounds.height()).ceil() as i32);
            let end = bottom(slide.text_scroller.upcast_ref()).max(bottom(media.view.upcast_ref()));
            let over = end - stage.height().max(self.room.get());
            let (height, width) = slide.media_size.get();
            let least = self.least_media(slide);
            if over > 2 && height > least {
                let height = (height - f64::from(over) - 6.0).max(least);
                slide.media_size.set((height, width));
                media.set_picture_height(height, width);
                if slide.shape == crate::step_layout::Shape::Stacked {
                    slide.text_scroller.set_max_content_height((slide.text_scroller.max_content_height() + over + 6).max(80));
                }
                return;
            }
            // The picture gave all it can: the text gets smaller.
            if over > 2 && slide.size.get() > self.context.size * 1.45 * 0.72 {
                slide.ceiling.set(slide.ceiling.get().min(slide.size.get()));
                self.set_text_size(index, (slide.size.get() * 0.92).max(self.context.size * 1.45 * 0.7));
                return;
            }
        }
        let tall = child.measure(gtk::Orientation::Vertical, width).1;
        let limit = slide.text_scroller.max_content_height();
        let base = self.context.size * 1.45;
        // A display formula, table or code block that grew wider than the
        // column scrolls sideways: the text grew too far.
        let base_size = self.context.size * 1.45;
        if slide.size.get() > base_size * 1.01 && runs_wide(&child) {
            slide.ceiling.set(slide.ceiling.get().min(slide.size.get()));
            self.set_text_size(index, (slide.size.get() * 0.94).max(base_size));
            return;
        }
        let over = tall > limit + 2;
        // Under a picture, the caption first takes room from the picture
        // (down to 35% of the room), then gets smaller.
        if over && slide.shape == crate::step_layout::Shape::Stacked {
            if let Some(media) = &slide.media {
                let (height, width) = slide.media_size.get();
                let least = self.least_media(slide);
                if height > least + 1.0 {
                    slide.ceiling.set(slide.ceiling.get().min(slide.size.get() * 1.001));
                    let give = f64::from(tall - limit).min(height - least).ceil();
                    slide.media_size.set((height - give, width));
                    media.set_picture_height(height - give, width);
                    slide.text_scroller.set_max_content_height(limit + give as i32);
                    return;
                }
            }
        }
        if over && slide.size.get() > base * 0.72 {
            slide.ceiling.set(slide.ceiling.get().min(slide.size.get()));
            self.set_text_size(index, (slide.size.get() * 0.92).max(base * 0.7));
        } else if over || !self.grow(index, tall) {
            let policy = if over { gtk::PolicyType::Automatic } else { gtk::PolicyType::Never };
            if slide.text_scroller.vscrollbar_policy() != policy {
                slide.text_scroller.set_vscrollbar_policy(policy);
            }
        }
    }

    /// How far a step's picture shrinks so its text fits: to 35% of the
    /// room, but only to half once the text has grown past the presenter's
    /// size (the text then gives way instead).
    fn least_media(&self, slide: &Slide) -> f64 {
        let grown = slide.size.get() > self.context.size * 1.45 * 1.01;
        f64::from(self.room.get()) * if grown { 0.5 } else { 0.35 }
    }

    /// Grow step `index`'s text (measured `tall` at its region's width)
    /// toward the largest size that fits the free height: up to `ALONE_CAP` times the
    /// presenter's size alone on a slide and `SIDE_CAP` or `UNDER_CAP` by a
    /// picture (which may give up to half the room to its caption).
    /// Returns whether it changed the size.
    fn grow(&self, index: usize, tall: i32) -> bool {
        use crate::step_layout::Shape;
        let Some(slide) = self.slides.get(index) else { return false };
        if slide.text.trim().is_empty() || tall <= 0 {
            return false;
        }
        let room = self.room.get();
        let header = slide.header.measure(gtk::Orientation::Vertical, -1).1;
        let base = self.context.size * 1.45;
        let (free, cap) = match slide.shape {
            Shape::TextOnly => (room - header - 8, ALONE_CAP),
            Shape::MediaLeft | Shape::MediaRight => (room - header - 8, SIDE_CAP),
            Shape::Stacked => {
                let shown = slide.media.as_ref().map_or(0, |media| media.view.measure(gtk::Orientation::Vertical, slide.text_scroller.width().max(1)).1);
                let spare = (shown - room / 2).max(0);
                (room - header - 16 - shown + spare, UNDER_CAP)
            }
        };
        let size = slide.size.get();
        let most = (base * cap).min(slide.ceiling.get() * 0.97);
        if free <= 0 || size >= most * 0.99 || f64::from(tall) > f64::from(free) * 0.8 {
            return false;
        }
        // Wrapped text grows about with the square of its size, a short
        // line only linearly: the square root under-shoots, then repeats.
        let factor = (f64::from(free) * 0.85 / f64::from(tall)).sqrt().clamp(1.04, 1.3);
        let next = (size * factor).min(most);
        if next <= size * 1.01 {
            return false;
        }
        slide.text_scroller.set_max_content_height(slide.text_scroller.max_content_height().max(free - 12));
        self.set_text_size(index, next);
        true
    }

    fn close_presenter(&self) {
        if let Some(window) = self.root.root().and_downcast::<gtk::Window>() {
            window.close();
        }
    }
}

/// Whether a block under `widget` is wider than its column (it scrolls
/// sideways).
fn runs_wide(widget: &gtk::Widget) -> bool {
    if let Some(scroller) = widget.downcast_ref::<gtk::ScrolledWindow>() {
        let adjustment = scroller.hadjustment();
        if scroller.hscrollbar_policy() != gtk::PolicyType::Never
            && scroller.is_visible()
            && adjustment.page_size() > 0.0
            && adjustment.upper() > adjustment.page_size() + 2.0
        {
            return true;
        }
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if runs_wide(&next) {
            return true;
        }
        child = next.next_sibling();
    }
    false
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
    use super::{Body, Context, Deck};
    use gtk::{gio, prelude::*};

    #[gtk::test]
    fn presenter_has_viewer_overlay_and_forwards_note_links() {
        let context = Context {
            file: gio::File::for_path("/nonexistent/note.md"),
            format: crate::note::Format::Markdown { utf8_bom: false },
            size: 18.0,
        };
        let deck = Deck::new("## One\n\n[Jump](#two)\n\n## Two\n\nDone.", &context).unwrap();
        let parent = gtk::Window::builder().child(&deck.root).build();
        let actions = gio::SimpleActionGroup::new();
        let follow = gio::SimpleAction::new("follow-link", Some(gtk::glib::VariantTy::STRING));
        let followed = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = followed.clone();
        follow.connect_activate(move |_, value| seen.set(value.and_then(gtk::glib::Variant::str) == Some("#two")));
        actions.add_action(&follow);
        parent.insert_action_group("note", Some(&actions));
        parent.present();
        deck.present();
        let window = gtk::Window::list_toplevels().into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.transient_for().as_ref() == Some(&parent)).unwrap();
        let child = window.child().unwrap();
        let overlay = child.is::<gtk::Overlay>();
        let _ = child.activate_action("note.follow-link", Some(&"#two".to_variant()));
        window.close();
        parent.close();
        assert!(overlay && followed.get(), "overlay={overlay}, followed={}", followed.get());
    }

    /// A step that opens with display maths keeps the formula visible:
    /// only blank lines before it are hidden, never the formula's range.
    #[gtk::test]
    fn a_step_opening_with_display_maths_keeps_it_visible() {
        let context = Context {
            file: gio::File::for_path("/nonexistent/note.md"),
            format: crate::note::Format::Markdown { utf8_bom: false },
            size: 18.0,
        };
        let body = Body::new("$$\ny = \\frac{1}{3}\n$$\n\nAfter.", &context, 18.0, 400.0);
        let buffer = body.view.buffer();
        let display = buffer.tag_table().lookup("display-graphic").expect("a display formula");
        let mut iter = buffer.start_iter();
        while !iter.has_tag(&display) {
            assert!(iter.forward_char(), "no display formula");
        }
        let hidden = iter.tags().iter().any(|tag| tag.is_invisible());
        assert!(!hidden, "the formula's range starts hidden");
    }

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
