//! Step decks in Read, one step at a time (GTK's step cards): the drawn
//! controls, clicks and keys on them, and the full-screen presenter.
//!
//! A deck's controls are pictures in the text, tagged with the deck and
//! part (`stepnav::tag`). One event monitor reads clicks on them and the
//! deck keys, so the text view's own selection and keys stay as they are.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSAttributedStringAttachmentConveniences, NSAttributedStringNSExtendedStringDrawing,
    NSAttributedStringNSStringDrawing, NSStringDrawingOptions, NSAutoresizingMaskOptions, NSBackingStoreType, NSBezierPath,
    NSColor, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSFont, NSFontAttributeName, NSFontWeightBold,
    NSFontWeightRegular, NSForegroundColorAttributeName, NSImage, NSResponder, NSScreen, NSScrollView,
    NSStatusWindowLevel, NSTextAttachment, NSTextView, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSAttributedString, NSObject, NSDictionary, NSMutableAttributedString, NSPoint, NSRange, NSRect, NSSize,
    NSString,
};

use crate::stepnav::{self, Action};
use crate::style::{self, Ink};

/// The presenter's magnification (GTK: the deck at 1.45x).
const ZOOM: f64 = 1.45;
/// The presenter button in a deck's heading.
const ICON: f64 = 30.0;

/// Which part of a deck a control is (`deck:part`).
pub fn part_key() -> &'static NSString {
    ns_string!("RezeStep")
}

/// A `<details>` summary's section number.
pub fn details_key() -> &'static NSString {
    ns_string!("RezeDetails")
}

/// The deck a character belongs to (`deck:card`).
pub fn deck_key() -> &'static NSString {
    ns_string!("RezeDeck")
}

/// Every deck's place, by its identity (`stepnav::identity`).
#[derive(Default)]
pub struct Steps {
    current: RefCell<HashMap<u64, usize>>,
    counts: RefCell<HashMap<u64, usize>>,
    sources: RefCell<HashMap<u64, String>>,
    /// The deck last clicked: it takes the keys GTK gives a focused card.
    focused: Cell<Option<u64>>,
    presenter: RefCell<Option<Presenter>>,
    monitor: OnceCell<Retained<AnyObject>>,
    /// `<details>` sections flipped from how they start, by their number.
    pub details: RefCell<std::collections::HashSet<usize>>,
}

struct Presenter {
    window: Retained<NSWindow>,
    scroll: Retained<NSScrollView>,
    text: Retained<NSTextView>,
    deck: u64,
}

impl Steps {
    /// The step deck `deck` (of `count` steps) shows.
    pub fn current(&self, deck: u64, count: usize) -> usize {
        self.counts.borrow_mut().insert(deck, count);
        let current = self.current.borrow().get(&deck).copied().unwrap_or(0);
        current.min(count.saturating_sub(1))
    }

    /// The note's places, as it leaves the screen (a tab switch); a
    /// presenter still open closes.
    pub fn park(&self) -> HashMap<u64, usize> {
        if let Some(presenter) = self.presenter.borrow_mut().take() {
            presenter.window.orderOut(None);
            presenter.window.close();
        }
        self.focused.set(None);
        self.counts.borrow_mut().clear();
        self.sources.borrow_mut().clear();
        std::mem::take(&mut *self.current.borrow_mut())
    }

    /// A note's places, as it comes back.
    pub fn unpark(&self, places: HashMap<u64, usize>) {
        *self.current.borrow_mut() = places;
    }

    /// Keep a deck's source for the presenter.
    pub fn remember(&self, deck: u64, source: &str) {
        let mut sources = self.sources.borrow_mut();
        if !sources.contains_key(&deck) {
            sources.insert(deck, source.to_owned());
        }
    }
}

/// What the decks need from the app.
pub trait Host {
    fn steps(&self) -> &Steps;
    /// The window and text view while Read shows; `None` in the other modes.
    fn reader(&self) -> Option<(Retained<NSWindow>, Retained<NSTextView>)>;
    /// Paint Read again where it is (a deck changed step).
    fn repaint(&self);
    fn ink(&self) -> Ink;
    /// Show the `index`-th tab (for the probe).
    fn switch_tab(&self, index: usize);
    /// The note's folder, for pictures.
    fn folder(&self) -> Option<PathBuf>;
    /// Follow a link clicked in Read.
    fn follow(&self, target: &str);
}

/// Answer clicks and keys on decks for as long as the app runs.
pub fn watch<H: Host + Message + 'static>(host: Retained<H>) {
    let steps_host = host.clone();
    let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit hands the monitor a live event.
        let taken = handle(&*host, unsafe { event.as_ref() });
        if taken {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown | NSEventMask::KeyDown, &block)
    };
    if let Some(monitor) = monitor {
        let _ = steps_host.steps().monitor.set(monitor);
    }
}

/// One event: `true` when a deck took it.
fn handle<H: Host>(host: &H, event: &NSEvent) -> bool {
    let steps = host.steps();
    let presenter = steps.presenter.borrow().as_ref().map(|p| (p.window.clone(), p.text.clone(), p.deck));
    let number = event.windowNumber();
    match event.r#type() {
        NSEventType::LeftMouseDown => {
            let view = match (&presenter, host.reader()) {
                (Some((window, text, _)), _) if window.windowNumber() == number => text.clone(),
                (None, Some((window, text))) if window.windowNumber() == number => text,
                _ => return false,
            };
            let point = view.convertPoint_fromView(event.locationInWindow(), None);
            click(host, &view, point)
        }
        NSEventType::KeyDown => {
            let flags = event.modifierFlags();
            if flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option) {
                return false;
            }
            let code = event.keyCode();
            if let Some((_, _, deck)) = presenter {
                // The presenter covers the screen: every key is its own.
                if let Some(action) = stepnav::key(code, true, true) {
                    act(host, deck, action);
                }
                return true;
            }
            let Some((window, text)) = host.reader() else { return false };
            if window.windowNumber() != number || !first_responder(&window, &text) {
                return false;
            }
            // A link or summary Tab focused takes Return and Space itself.
            if crate::page_access::holds_focus(&text) {
                return false;
            }
            // The deck under the pointer, else the one last clicked.
            let point = text.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
            let hovered = tag_at(&text, point, deck_key()).and_then(|(tag, _)| stepnav::untag(&tag).map(|(deck, _)| deck));
            let focused = steps.focused.get().filter(|deck| steps.counts.borrow().contains_key(deck));
            let Some(deck) = hovered.or(focused) else { return false };
            let Some(action) = stepnav::key(code, Some(deck) == focused, false) else { return false };
            act(host, deck, action);
            true
        }
        _ => false,
    }
}

/// No modifier held (Shift or Command extend a selection instead).
fn event_is_plain_click() -> bool {
    !NSEvent::modifierFlags_class().intersects(NSEventModifierFlags::Shift | NSEventModifierFlags::Command | NSEventModifierFlags::Option | NSEventModifierFlags::Control)
}

fn first_responder(window: &NSWindow, text: &NSTextView) -> bool {
    window
        .firstResponder()
        .is_some_and(|responder| std::ptr::eq(Retained::as_ptr(&responder).cast::<AnyObject>(), (text as *const NSTextView).cast()))
}

/// A click at `point` (in `view`) on a deck's controls.
fn click<H: Host>(host: &H, view: &NSTextView, point: NSPoint) -> bool {
    let steps = host.steps();
    if let Some((tag, _)) = tag_at(view, point, deck_key()) {
        if let Some((deck, _)) = stepnav::untag(&tag) {
            steps.focused.set(Some(deck));
        }
    }
    // A `<details>` summary opens or closes its section, as GTK's.
    if let Some((tag, _)) = tag_at(view, point, details_key()) {
        if let Ok(section) = tag.parse::<usize>() {
            let mut flipped = steps.details.borrow_mut();
            if !flipped.remove(&section) {
                flipped.insert(section);
            }
            drop(flipped);
            host.repaint();
            return true;
        }
    }
    // A link: followed here, as the page's own clicks are, rather than
    // left to the text view (which does not follow them reliably).
    if let Some((target, _)) = tag_at(view, point, unsafe { objc2_app_kit::NSLinkAttributeName }) {
        if event_is_plain_click() {
            host.follow(&target);
            return true;
        }
    }
    let Some((tag, rect)) = tag_at(view, point, part_key()) else { return false };
    let Some((deck, part)) = stepnav::untag(&tag) else { return false };
    steps.focused.set(Some(deck));
    // The click is the deck's, but the page keeps the keyboard, as a
    // click on it would.
    if let Some(window) = view.window() {
        window.makeFirstResponder(Some(view as &NSResponder));
    }
    let (x, y) = (point.x - rect.origin.x, point.y - rect.origin.y);
    let presenting = steps.presenter.borrow().as_ref().is_some_and(|p| p.deck == deck);
    let action = match part {
        "heading" if x >= rect.size.width - ICON && y <= ICON => Some(if presenting { Action::Exit } else { Action::Present }),
        "controls" => {
            let count = steps.counts.borrow().get(&deck).copied().unwrap_or(0);
            let current = steps.current(deck, count);
            layout(rect.size.width, count, current).hit(x, y, count)
        }
        _ => None,
    };
    if let Some(action) = action {
        act(host, deck, action);
    }
    true
}

/// The tag `key` on the character drawn at `point` (in `view`), and that
/// character's box; only a point on the character itself counts.
fn tag_at(view: &NSTextView, point: NSPoint, key: &NSString) -> Option<(String, NSRect)> {
    let layout = unsafe { view.layoutManager() }?;
    let container = unsafe { view.textContainer() }?;
    let storage = unsafe { view.textStorage() }?;
    let origin = view.textContainerOrigin();
    let inside = NSPoint::new(point.x - origin.x, point.y - origin.y);
    let glyph = layout.glyphIndexForPoint_inTextContainer(inside, &container);
    let mut rect = layout.boundingRectForGlyphRange_inTextContainer(NSRange::new(glyph, 1), &container);
    let holds = inside.x >= rect.origin.x
        && inside.x <= rect.origin.x + rect.size.width
        && inside.y >= rect.origin.y
        && inside.y <= rect.origin.y + rect.size.height;
    if !holds {
        return None;
    }
    let index = layout.characterIndexForGlyphAtIndex(glyph);
    if index >= storage.length() {
        return None;
    }
    let value = unsafe { storage.attribute_atIndex_effectiveRange(key, index, std::ptr::null_mut()) }?;
    let tag = value.downcast::<NSString>().ok()?.to_string();
    rect.origin.x += origin.x;
    rect.origin.y += origin.y;
    // An attachment's box can include the line's leading: the picture sits
    // at the bottom of it.
    if let Some(picture) = attachment_size(&storage, index) {
        rect.origin.y += (rect.size.height - picture.height).max(0.0);
        rect.size = picture;
    }
    Some((tag, rect))
}

fn attachment_size(storage: &NSAttributedString, index: usize) -> Option<NSSize> {
    let value = unsafe { storage.attribute_atIndex_effectiveRange(objc2_app_kit::NSAttachmentAttributeName, index, std::ptr::null_mut()) }?;
    let attachment = value.downcast::<NSTextAttachment>().ok()?;
    Some(attachment.bounds().size)
}

/// Do what a control or key asks of `deck`.
fn act<H: Host>(host: &H, deck: u64, action: Action) {
    let steps = host.steps();
    match action {
        Action::Present => present(host, deck),
        Action::Exit => close(host),
        _ => {
            let count = steps.counts.borrow().get(&deck).copied().unwrap_or(0);
            let current = steps.current(deck, count);
            let Some(next) = stepnav::target(current, count, action) else { return };
            steps.current.borrow_mut().insert(deck, next);
            let presenting = steps.presenter.borrow().as_ref().is_some_and(|p| p.deck == deck);
            if presenting {
                paint_presenter(host);
            } else {
                host.repaint();
            }
        }
    }
}

// ---- Drawing -------------------------------------------------------------

fn text(text: &str, font: &NSFont, color: &NSColor) -> Retained<NSAttributedString> {
    let keys: [&NSString; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let values: [&AnyObject; 2] = [font, color];
    let attributes = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) }
}

/// A Previous or Next button's label: the arrow and the word (GTK
/// `.step-cards-arrow`: 15px bold, the glyph 1.5x and regular).
fn button_label(next: bool, color: &NSColor) -> Retained<NSAttributedString> {
    let glyph = text(if next { "\u{203a}" } else { "\u{2039}" }, &NSFont::systemFontOfSize_weight(22.0, unsafe { NSFontWeightRegular }), color);
    let word = text(if next { "Next" } else { "Previous" }, &NSFont::systemFontOfSize_weight(15.0, unsafe { NSFontWeightBold }), color);
    let gap = text("  ", &NSFont::systemFontOfSize(15.0), color);
    let label = NSMutableAttributedString::new();
    for piece in if next { [&word, &gap, &glyph] } else { [&glyph, &gap, &word] } {
        label.appendAttributedString(piece);
    }
    Retained::into_super(label)
}

fn button_width(next: bool) -> f64 {
    button_label(next, &NSColor::textColor()).size().width.ceil() + 32.0
}

/// Where a controls row `width` wide puts its parts.
fn layout(width: f64, count: usize, current: usize) -> stepnav::Controls {
    stepnav::controls(width, button_width(false), button_width(true), count, current)
}

/// A picture drawn by `draw` whenever AppKit needs it, at the screen's
/// own resolution (a top-left origin), as a text attachment `rise` points
/// below the baseline.
pub(crate) fn picture(size: NSSize, rise: f64, draw: impl Fn() + 'static) -> Retained<NSAttributedString> {
    let handler = RcBlock::new(move |_rect: NSRect| -> Bool {
        draw();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, true, &handler);
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(&image));
    attachment.setBounds(NSRect::new(NSPoint::new(0.0, -rise), size));
    NSAttributedString::attributedStringWithAttachment(&attachment)
}

fn rect(r: stepnav::Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.width, r.height))
}

fn pill(r: NSRect, fill: &NSColor, border: Option<&NSColor>) {
    let radius = r.size.height.min(r.size.width) / 2.0;
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius);
    fill.setFill();
    path.fill();
    if let Some(border) = border {
        let inset = NSRect::new(NSPoint::new(r.origin.x + 0.5, r.origin.y + 0.5), NSSize::new(r.size.width - 1.0, r.size.height - 1.0));
        let edge = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(inset, radius - 0.5, radius - 0.5);
        edge.setLineWidth(1.0);
        border.setStroke();
        edge.stroke();
    }
}

fn centred(label: &NSAttributedString, r: NSRect) {
    let size = label.size();
    label.drawAtPoint(NSPoint::new(
        r.origin.x + (r.size.width - size.width) / 2.0,
        r.origin.y + (r.size.height - size.height) / 2.0,
    ));
}

/// A deck's controls row, `width` wide: a rule, then Previous, a dot per
/// step (or a slider) and Next, as GTK's `.step-cards-controls`.
pub fn controls(width: f64, count: usize, current: usize, ink: &Ink) -> Retained<NSAttributedString> {
    let row = layout(width, count, current);
    let height = row.height();
    let first = current == 0;
    let last = current + 1 >= count;
    let fade = |color: &NSColor, off: bool| if off { color.colorWithAlphaComponent(0.38) } else { color.retain() };
    let rule = ink.line.colorWithAlphaComponent(0.7);
    let previous_fill = fade(&ink.raised, first);
    let previous_edge = fade(&ink.line.colorWithAlphaComponent(0.9), first);
    let previous_label = button_label(false, &fade(&ink.text, first));
    let next_fill = fade(&ink.accent, last);
    let next_label = button_label(true, &fade(&ink.on_accent, last));
    let quiet = ink.muted.colorWithAlphaComponent(0.32);
    let done = ink.accent.colorWithAlphaComponent(0.45);
    let accent = ink.accent.clone();
    let knob = row.knob(current, count);
    picture(NSSize::new(width, height), 0.0, move || {
        let line = NSBezierPath::bezierPath();
        line.moveToPoint(NSPoint::new(0.0, 0.5));
        line.lineToPoint(NSPoint::new(width, 0.5));
        line.setLineWidth(1.0);
        rule.setStroke();
        line.stroke();
        pill(rect(row.previous), &previous_fill, Some(&previous_edge));
        centred(&previous_label, rect(row.previous));
        pill(rect(row.next), &next_fill, None);
        centred(&next_label, rect(row.next));
        for (index, dot) in row.dots.iter().enumerate() {
            let mark = if index == current { 24.0 } else { 8.0 };
            let r = NSRect::new(NSPoint::new(dot.x + (dot.width - mark) / 2.0, dot.y + 9.0), NSSize::new(mark, 8.0));
            let color = match index.cmp(&current) {
                std::cmp::Ordering::Less => &done,
                std::cmp::Ordering::Equal => &accent,
                std::cmp::Ordering::Greater => &quiet,
            };
            pill(r, color, None);
        }
        if let (Some(track), Some(knob)) = (row.track, knob) {
            let middle = track.y + track.height / 2.0;
            pill(NSRect::new(NSPoint::new(track.x, middle - 2.0), NSSize::new(track.width, 4.0)), &quiet, None);
            pill(NSRect::new(NSPoint::new(track.x, middle - 2.0), NSSize::new((knob - track.x).max(4.0), 4.0)), &accent, None);
            let dot = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(knob - 8.0, middle - 8.0), NSSize::new(16.0, 16.0)));
            accent.setFill();
            dot.fill();
        }
    })
}

/// A deck's heading, `width` wide: its title on the left (wrapping), and
/// against the right edge its place ("2 / 5") on an accent chip and the
/// button that presents it full screen (or leaves the presenter).
pub fn heading(title: &str, place: &str, ink: &Ink, presenting: bool, width: f64) -> Retained<NSAttributedString> {
    let label = text(place, &NSFont::systemFontOfSize_weight(12.5, unsafe { NSFontWeightBold }), &ink.accent);
    let size = label.size();
    let chip = NSSize::new(size.width.ceil() + 20.0, size.height.ceil() + 6.0);
    let side = chip.width + 8.0 + ICON;
    let title = text(title, &NSFont::systemFontOfSize_weight(style::body() * 0.86, unsafe { NSFontWeightBold }), &ink.muted);
    let room = (width - side - 16.0).max(40.0);
    let wrap = NSStringDrawingOptions::UsesLineFragmentOrigin;
    let tall = title.boundingRectWithSize_options_context(NSSize::new(room, f64::MAX), wrap, None).size.height.ceil();
    let height = ICON.max(tall);
    let fill = ink.accent.colorWithAlphaComponent(0.14);
    let icon = ink.muted.clone();
    let well = ink.text.colorWithAlphaComponent(0.06);
    picture(NSSize::new(width, height), 0.0, move || {
        // The title's first line centred on the buttons.
        let first = title.size().height.min(tall);
        title.drawWithRect_options_context(
            NSRect::new(NSPoint::new(0.0, ((ICON - first) / 2.0).max(0.0)), NSSize::new(room, tall)),
            wrap,
            None,
        );
        let chip_rect = NSRect::new(NSPoint::new(width - side, (ICON - chip.height) / 2.0), chip);
        pill(chip_rect, &fill, None);
        centred(&label, chip_rect);
        let button = NSRect::new(NSPoint::new(width - ICON, 0.0), NSSize::new(ICON, ICON));
        pill(button, &well, None);
        // Four corners: outward to present, inward to leave.
        let (cx, cy) = (width - ICON / 2.0, ICON / 2.0);
        let path = NSBezierPath::bezierPath();
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (elbow, reach) = if presenting { (2.5, 4.0) } else { (7.0, -4.5) };
            let corner = NSPoint::new(cx + sx * elbow, cy + sy * elbow);
            path.moveToPoint(NSPoint::new(corner.x + sx * reach, corner.y));
            path.lineToPoint(corner);
            path.lineToPoint(NSPoint::new(corner.x, corner.y + sy * reach));
        }
        path.setLineWidth(1.6);
        icon.setStroke();
        path.stroke();
    })
}

// ---- The presenter -------------------------------------------------------

define_class!(
    /// A borderless window that still takes the keyboard.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezePresenterWindow"]
    struct PresenterWindow;

    impl PresenterWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            true
        }
    }
);

/// Show `deck` alone, full screen and larger (GTK's presenter).
fn present<H: Host>(host: &H, deck: u64) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let steps = host.steps();
    if steps.presenter.borrow().is_some() || !steps.sources.borrow().contains_key(&deck) {
        return;
    }
    let Some(screen) = NSScreen::mainScreen(mtm) else { return };
    let frame = screen.frame();
    let window: Retained<PresenterWindow> = unsafe {
        msg_send![
            PresenterWindow::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    let window: Retained<NSWindow> = Retained::into_super(window);
    unsafe { window.setReleasedWhenClosed(false) };
    window.setLevel(NSStatusWindowLevel);
    window.setTitle(ns_string!("Reze presenter"));
    let scroll: Retained<NSScrollView> = NSTextView::scrollableTextView(mtm);
    let Some(content) = window.contentView() else { return };
    scroll.setFrame(content.bounds());
    scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    scroll.setHasVerticalScroller(true);
    scroll.setAllowsMagnification(true);
    scroll.setMagnification(ZOOM);
    let Some(text) = scroll.documentView().and_then(|view| view.downcast::<NSTextView>().ok()) else { return };
    let _ = unsafe { text.layoutManager() };
    text.setEditable(false);
    text.setSelectable(true);
    text.setRichText(true);
    content.addSubview(&scroll as &NSView);
    steps.focused.set(Some(deck));
    steps.presenter.replace(Some(Presenter { window: window.clone(), scroll, text: text.clone(), deck }));
    paint_presenter(host);
    window.makeKeyAndOrderFront(None);
    window.makeFirstResponder(Some(&text as &NSResponder));
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

/// Lay the presenter's deck out for its screen, centred top to bottom.
fn paint_presenter<H: Host>(host: &H) {
    let steps = host.steps();
    let Some((window, scroll, text, deck)) =
        steps.presenter.borrow().as_ref().map(|p| (p.window.clone(), p.scroll.clone(), p.text.clone(), p.deck))
    else {
        return;
    };
    let Some(source) = steps.sources.borrow().get(&deck).cloned() else { return };
    let ink = host.ink();
    let frame: &NSColor = &ink.frame;
    window.setBackgroundColor(Some(frame));
    scroll.setBackgroundColor(frame);
    text.setBackgroundColor(frame);
    text.setDrawsBackground(true);
    let shown = scroll.contentSize();
    let (wide, tall) = (shown.width / ZOOM, shown.height / ZOOM);
    let side = 12.0;
    let padding = unsafe { text.textContainer() }.map_or(5.0, |container| container.lineFragmentPadding());
    // The page is the magnified view's width: AppKit leaves the text
    // view as wide as the unmagnified screen.
    let height = text.frame().size.height;
    text.setFrameSize(NSSize::new(wide, height));
    if let Some(container) = unsafe { text.textContainer() } {
        container.setSize(NSSize::new(wide - 2.0 * side, f64::MAX));
    }
    let folder = host.folder();
    let page = style::Page {
        scale: window.backingScaleFactor() * ZOOM,
        ink: &ink,
        folder: folder.as_deref(),
        width: (wide - 2.0 * side - 2.0 * padding).max(200.0),
        steps: Some(steps),
    };
    // Pictures under half the screen, as GTK's.
    let content = style::presenter(&source, &page, tall * 0.44);
    if let Some(storage) = unsafe { text.textStorage() } {
        storage.setAttributedString(&content);
    }
    let used = match (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) {
        (Some(layout), Some(container)) => {
            layout.ensureLayoutForTextContainer(&container);
            layout.usedRectForTextContainer(&container).size.height
        }
        _ => 0.0,
    };
    text.setTextContainerInset(NSSize::new(side, ((tall - used) / 2.0).max(8.0)));
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(0.0, 0.0));
    scroll.reflectScrolledClipView(&clip);
}

/// Leave the presenter, back to the page at the step it reached.
fn close<H: Host>(host: &H) {
    let Some(presenter) = host.steps().presenter.borrow_mut().take() else { return };
    presenter.window.orderOut(None);
    presenter.window.close();
    host.repaint();
    if let Some((window, text)) = host.reader() {
        window.makeKeyAndOrderFront(None);
        window.makeFirstResponder(Some(&text as &NSResponder));
    }
}

// ---- The probe -----------------------------------------------------------

/// For the real-machine probe: work the first deck as a reader would,
/// from `script`, `;`-separated: `next`, `previous`, `dot:N`, `present`
/// (clicks on its controls), `key:CODE`, `deck:N` (work the note's N-th
/// deck from here on, scrolled to the top) or `tab:N` (show that tab).
/// Every step but the last runs at once; the last click or key goes
/// through AppKit's event queue, as a real one does.
pub fn probe<H: Host>(host: &H, script: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let commands: Vec<&str> = script.split(';').map(str::trim).filter(|c| !c.is_empty()).collect();
    let mut which = 0usize;
    let mut scrolled = false;
    for (index, command) in commands.iter().enumerate() {
        if let Some(n) = command.strip_prefix("tab:") {
            host.switch_tab(n.parse().unwrap_or(0));
            eprintln!("reze-probe deck {command}");
            continue;
        }
        let Some((window, text)) = host.reader() else { return };
        window.makeFirstResponder(Some(&text as &NSResponder));
        if let Some(n) = command.strip_prefix("deck:") {
            which = n.parse().unwrap_or(0);
            scroll_to_deck(&text, which);
            scrolled = true;
            continue;
        }
        if !scrolled {
            scroll_to_deck(&text, which);
            scrolled = true;
        }
        let events = probe_events(host, &window, &text, which, command);
        let last = index + 1 == commands.len();
        for event in events {
            if last {
                NSApplication::sharedApplication(mtm).postEvent_atStart(&event, false);
            } else {
                handle(host, &event);
            }
        }
        if !last {
            eprintln!("reze-probe deck {command}");
        }
    }
}

/// The `n`-th deck's tagged parts: (part, box in the text view).
fn deck_parts(text: &NSTextView, n: usize) -> Vec<(String, NSRect)> {
    let (Some(storage), Some(layout), Some(container)) =
        (unsafe { text.textStorage() }, unsafe { text.layoutManager() }, unsafe { text.textContainer() })
    else {
        return Vec::new();
    };
    layout.ensureLayoutForTextContainer(&container);
    let origin = text.textContainerOrigin();
    let mut decks: Vec<u64> = Vec::new();
    let mut parts = Vec::new();
    let length = storage.length();
    let mut index = 0;
    while index < length {
        let mut range = NSRange::new(0, 0);
        let value = unsafe { storage.attribute_atIndex_effectiveRange(part_key(), index, &mut range) };
        if let Some((deck, part)) = value.and_then(|v| v.downcast::<NSString>().ok()).and_then(|tag| {
            stepnav::untag(&tag.to_string()).map(|(deck, part)| (deck, part.to_owned()))
        }) {
            if !decks.contains(&deck) {
                decks.push(deck);
            }
            if decks.len() == n + 1 && decks[n] == deck {
                let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(NSRange::new(range.location, 1), std::ptr::null_mut()) };
                let mut rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
                if let Some(size) = attachment_size(&storage, range.location) {
                    rect.origin.y += (rect.size.height - size.height).max(0.0);
                    rect.size = size;
                }
                rect.origin.x += origin.x;
                rect.origin.y += origin.y;
                parts.push((part, rect));
            }
        }
        index = (range.location + range.length).max(index + 1);
    }
    parts
}

fn scroll_to_deck(text: &NSTextView, n: usize) {
    if let Some((_, rect)) = deck_parts(text, n).first() {
        text.scrollPoint(NSPoint::new(0.0, (rect.origin.y - 40.0).max(0.0)));
    }
}

fn probe_events<H: Host>(host: &H, window: &NSWindow, text: &NSTextView, n: usize, command: &str) -> Vec<Retained<NSEvent>> {
    let number = window.windowNumber();
    if let Some(code) = command.strip_prefix("key:").and_then(|code| code.parse::<u16>().ok()) {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags::empty(),
            0.0,
            number,
            None,
            ns_string!(""),
            ns_string!(""),
            false,
            code,
        );
        return event.into_iter().collect();
    }
    let parts = deck_parts(text, n);
    let spot = |part: &str| parts.iter().find(|(name, _)| name == part).map(|(_, rect)| *rect);
    let point = match command {
        "present" => spot("heading").map(|r| NSPoint::new(r.origin.x + r.size.width - ICON / 2.0, r.origin.y + ICON / 2.0)),
        _ => spot("controls").and_then(|r| {
            // This deck at its step: where its buttons and dots are.
            let tag = tag_at(text, NSPoint::new(r.origin.x + 1.0, r.origin.y + r.size.height - 1.0), part_key())?.0;
            let (deck, _) = stepnav::untag(&tag)?;
            let steps = host.steps();
            let count = steps.counts.borrow().get(&deck).copied()?;
            let row = layout(r.size.width, count, steps.current(deck, count));
            let target = match command {
                "next" => row.next,
                "previous" => row.previous,
                _ => *row.dots.get(command.strip_prefix("dot:")?.parse::<usize>().ok()?)?,
            };
            Some(NSPoint::new(r.origin.x + target.x + target.width / 2.0, r.origin.y + target.y + target.height / 2.0))
        }),
    };
    let Some(point) = point else {
        eprintln!("reze-probe deck {command}: no such control");
        return Vec::new();
    };
    let location = text.convertPoint_toView(point, None);
    [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp]
        .into_iter()
        .filter_map(|kind| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                location,
                NSEventModifierFlags::empty(),
                0.0,
                number,
                None,
                0,
                1,
                1.0,
            )
        })
        .collect()
}
