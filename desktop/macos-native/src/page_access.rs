//! The rendered note's text view (Read, Live, Split's reader) as VoiceOver
//! and the keyboard reach it: its links, `<details>` summaries, callout
//! folds and Python cells' buttons become accessibility links and buttons
//! (with their open state), task boxes checkboxes with their state, and
//! formulas, pictures and diagrams images named by their TeX, alt text or
//! kind. Tab and Shift+Tab (Control+Tab in Live, where Tab indents) walk
//! the controls with a focus ring; Return or Space presses one, as a click
//! does. The rules are `page_focus`, tested on every system.

use std::cell::{Cell, RefCell};

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityElement, NSAutoresizingMaskOptions, NSBezierPath, NSBorderType, NSColor, NSEvent, NSEventModifierFlags, NSResponder,
    NSScrollView, NSText, NSTextView, NSView,
};
use objc2_foundation::{NSArray, NSNotification, NSNumber, NSObject, NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::page_focus::{self, Kind};

/// One thing found in the page: where, what, its name and open state.
#[derive(Clone)]
struct Found {
    range: NSRange,
    kind: Kind,
    name: String,
    expanded: Option<bool>,
}

#[derive(Default)]
pub struct State {
    found: RefCell<Option<std::rc::Rc<Vec<Found>>>>,
    elements: RefCell<Option<Retained<NSArray<AnyObject>>>>,
    /// The focused control, as an index into `found`.
    focus: Cell<Option<usize>>,
    observing: Cell<bool>,
}

pub struct ControlIvars {
    owner: Weak<Page>,
    index: usize,
}

define_class!(
    /// One control of the page for VoiceOver: pressing it acts as a click.
    #[unsafe(super(NSAccessibilityElement, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezePageControl"]
    #[ivars = ControlIvars]
    struct Control;

    impl Control {
        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> Bool {
            let Some(owner) = self.ivars().owner.load() else { return Bool::NO };
            Bool::new(owner.press(self.ivars().index))
        }
    }
);

define_class!(
    /// The note's text view.
    /// A NoteText (`app::pictures`), so picture drops keep working.
    #[unsafe(super(crate::app::pictures::NoteText, NSTextView, NSText, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezePage"]
    #[ivars = State]
    pub struct Page;

    impl Page {
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray<AnyObject>>> {
            let base: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![super(self), accessibilityChildren] };
            let ours = self.elements();
            let link = unsafe { objc2_app_kit::NSAccessibilityLinkRole };
            let mut all: Vec<Retained<AnyObject>> = Vec::new();
            // The text view's own links would come twice (and unnamed for
            // drawn controls): ours take their place.
            for child in base.iter().flat_map(|list| list.iter()) {
                if role_of(&child).is_some_and(|role| &*role == link) {
                    continue;
                }
                all.push(child);
            }
            all.extend(ours.iter());
            Some(NSArray::from_retained_slice(&all))
        }

        /// AppKit's text views answer the older attribute calls, which
        /// VoiceOver's server prefers: children go through ours there too.
        #[unsafe(method_id(accessibilityAttributeValue:))]
        fn accessibility_attribute_value(&self, name: &NSString) -> Option<Retained<AnyObject>> {
            if is_children(name) {
                let children: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![self, accessibilityChildren] };
                children.map(|children| Retained::into_super(Retained::into_super(children)))
            } else {
                unsafe { msg_send![super(self), accessibilityAttributeValue: name] }
            }
        }

        #[unsafe(method(accessibilityArrayAttributeCount:))]
        fn accessibility_array_attribute_count(&self, name: &NSString) -> usize {
            if is_children(name) {
                let children: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![self, accessibilityChildren] };
                children.map_or(0, |children| children.count())
            } else {
                unsafe { msg_send![super(self), accessibilityArrayAttributeCount: name] }
            }
        }

        #[unsafe(method_id(accessibilityArrayAttributeValues:index:maxCount:))]
        fn accessibility_array_attribute_values(&self, name: &NSString, index: usize, max: usize) -> Option<Retained<NSArray<AnyObject>>> {
            if is_children(name) {
                let children: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![self, accessibilityChildren] };
                children.map(|children| {
                    let end = (index + max).min(children.count());
                    let slice: Vec<Retained<AnyObject>> = (index.min(end)..end).map(|at| children.objectAtIndex(at)).collect();
                    NSArray::from_retained_slice(&slice)
                })
            } else {
                unsafe { msg_send![super(self), accessibilityArrayAttributeValues: name, index: index, maxCount: max] }
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let flags = event.modifierFlags();
            let plain = !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
            let key = if plain {
                page_focus::key(
                    event.keyCode(),
                    flags.contains(NSEventModifierFlags::Shift),
                    flags.contains(NSEventModifierFlags::Control),
                    self.isEditable(),
                    self.ivars().focus.get().is_some(),
                )
            } else {
                page_focus::Key::Other
            };
            match key {
                page_focus::Key::Next | page_focus::Key::Previous => self.walk(key == page_focus::Key::Next),
                page_focus::Key::Press => {
                    if let Some(index) = self.ivars().focus.get() {
                        self.press(index);
                    }
                }
                page_focus::Key::Release => self.set_focus(None),
                page_focus::Key::Other => {
                    // Typing in Live lets go of the control first.
                    if self.isEditable() {
                        self.set_focus(None);
                    }
                    let _: () = unsafe { msg_send![super(self), keyDown: event] };
                }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.set_focus(None);
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> Bool {
            let resigned: Bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if resigned.as_bool() {
                self.set_focus(None);
            }
            resigned
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
            let Some(found) = self.ivars().focus.get().and_then(|index| self.found().get(index).cloned()) else { return };
            let r = self.rect_for(found.range);
            if r.size.width <= 0.0 {
                return;
            }
            let ring = NSRect::new(NSPoint::new(r.origin.x - 3.0, r.origin.y - 2.0), NSSize::new(r.size.width + 6.0, r.size.height + 4.0));
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ring, 4.0, 4.0);
            path.setLineWidth(3.0);
            NSColor::keyboardFocusIndicatorColor().setStroke();
            path.stroke();
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            // Lines wrap anew: the controls' frames change.
            self.ivars().elements.replace(None);
        }

        #[unsafe(method(rezeStorageEdited:))]
        fn storage_edited(&self, notification: &NSNotification) {
            let mine = unsafe { self.textStorage() };
            let same = match (notification.object(), mine) {
                (Some(object), Some(mine)) => std::ptr::eq(Retained::as_ptr(&object).cast::<u8>(), Retained::as_ptr(&mine).cast::<u8>()),
                _ => false,
            };
            if same {
                self.invalidate();
            }
        }
    }
);

/// A scroll view holding a `Page`, as `NSTextView::scrollableTextView` makes one.
pub fn scrollable(mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(480.0, 360.0)));
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(false);
    scroll.setBorderType(NSBorderType::NoBorder);
    scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    let size = scroll.contentSize();
    let this = Page::alloc(mtm).set_ivars(State::default());
    let page: Retained<Page> = unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), size)] };
    page.setMinSize(NSSize::new(0.0, size.height));
    page.setMaxSize(NSSize::new(f64::from(f32::MAX), f64::from(f32::MAX)));
    page.setVerticallyResizable(true);
    page.setHorizontallyResizable(false);
    page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    if let Some(container) = unsafe { page.textContainer() } {
        container.setContainerSize(NSSize::new(size.width, f64::from(f32::MAX)));
        container.setWidthTracksTextView(true);
    }
    scroll.setDocumentView(Some(&page));
    page.observe();
    scroll
}

/// The page behind a text view, when it is one.
fn page(text: &NSTextView) -> Option<&Page> {
    let object: &AnyObject = text;
    object.downcast_ref::<Page>()
}

/// Whether a control of this text view holds the keyboard (decks then
/// leave Space alone).
pub fn holds_focus(text: &NSTextView) -> bool {
    page(text).is_some_and(|page| page.ivars().focus.get().is_some())
}

/// For the probe: walk `steps` tab stops forward, as Tab would.
pub fn probe_tab(text: &NSTextView, steps: usize) {
    let Some(page) = page(text) else { return eprintln!("reze-probe tab: not a page") };
    for _ in 0..steps {
        page.walk(true);
    }
    let found = page.found();
    let name = page.ivars().focus.get().and_then(|index| found.get(index)).map(|found| found.name.clone());
    eprintln!("reze-probe tab {steps}: {}", name.as_deref().unwrap_or("(none)"));
}

/// Each run of `key` in `storage` with its value.
fn spans(storage: &objc2_foundation::NSAttributedString, key: &NSString, each: &mut dyn FnMut(NSRange, Retained<AnyObject>)) {
    let length = storage.length();
    let full = NSRange::new(0, length);
    let mut at = 0;
    while at < length {
        let mut span = NSRange::new(0, 0);
        let value = unsafe { storage.attribute_atIndex_longestEffectiveRange_inRange(key, at, &mut span, full) };
        if let Some(value) = value {
            each(span, value);
        }
        at = (span.location + span.length).max(at + 1);
    }
}

fn is_children(name: &NSString) -> bool {
    let name = name.to_string();
    name == "AXChildren" || name == "AXVisibleChildren" || name == "AXChildrenInNavigationOrder"
}

fn role_of(object: &AnyObject) -> Option<Retained<NSString>> {
    let responds: bool = unsafe { msg_send![object, respondsToSelector: sel!(accessibilityRole)] };
    if !responds {
        return None;
    }
    unsafe { msg_send![object, accessibilityRole] }
}

impl Page {
    fn observe(&self) {
        if self.ivars().observing.replace(true) {
            return;
        }
        let center = objc2_foundation::NSNotificationCenter::defaultCenter();
        let observer: &AnyObject = self;
        unsafe { center.addObserver_selector_name_object(observer, sel!(rezeStorageEdited:), Some(objc2_app_kit::NSTextStorageDidProcessEditingNotification), None) };
    }

    /// The text changed: find the controls again when next asked, keeping
    /// the focus on the same stop (a summary pressed stays focused).
    fn invalidate(&self) {
        let had = self.ivars().elements.replace(None).is_some();
        self.ivars().found.replace(None);
        if had {
            unsafe { objc2_app_kit::NSAccessibilityPostNotification(self, objc2_app_kit::NSAccessibilityLayoutChangedNotification) };
        }
    }

    fn found(&self) -> std::rc::Rc<Vec<Found>> {
        if let Some(found) = self.ivars().found.borrow().clone() {
            return found;
        }
        let made = std::rc::Rc::new(self.scan());
        self.ivars().found.replace(Some(made.clone()));
        made
    }

    /// Every control, checkbox and named picture in the text, in order.
    fn scan(&self) -> Vec<Found> {
        let Some(storage) = (unsafe { self.textStorage() }) else { return Vec::new() };
        let length = storage.length();
        let text_of = |range: NSRange| storage.attributedSubstringFromRange(range).string().to_string();
        let mut out: Vec<Found> = Vec::new();
        let spans = |key: &NSString, each: &mut dyn FnMut(NSRange, Retained<AnyObject>)| spans(&storage, key, each);
        let tip_key = unsafe { objc2_app_kit::NSToolTipAttributeName };
        let tip_at = |at: usize| unsafe { storage.attribute_atIndex_effectiveRange(tip_key, at, std::ptr::null_mut()) }.and_then(|tip| tip.downcast::<NSString>().ok()).map(|tip| tip.to_string());
        spans(unsafe { objc2_app_kit::NSLinkAttributeName }, &mut |range, value| {
            let target = if let Some(text) = value.downcast_ref::<NSString>() {
                text.to_string()
            } else if let Some(url) = value.downcast_ref::<objc2_foundation::NSURL>() {
                url.absoluteString().map(|text| text.to_string()).unwrap_or_default()
            } else {
                return;
            };
            let kind = Kind::of_link(&target);
            let text = text_of(range);
            let name = page_focus::name(&kind, &text, tip_at(range.location).as_deref());
            out.push(Found { range, expanded: page_focus::expanded(&text).filter(|_| matches!(kind, Kind::Button(_))), kind, name });
        });
        spans(crate::steps::details_key(), &mut |range, value| {
            let Some(section) = value.downcast_ref::<NSString>().and_then(|text| text.to_string().parse().ok()) else { return };
            let text = text_of(range);
            let kind = Kind::Details(section);
            out.push(Found { range, name: page_focus::name(&kind, &text, None), expanded: page_focus::expanded(&text), kind });
        });
        spans(&NSString::from_str(page_focus::TASK), &mut |range, value| {
            let ticked = value.downcast_ref::<NSString>().is_some_and(|text| text.to_string() == "1");
            let end = range.location + range.length;
            let after = text_of(NSRange::new(end, (length - end).min(400)));
            out.push(Found { range, kind: Kind::Task(ticked), name: page_focus::task_name(&after), expanded: None });
        });
        spans(&NSString::from_str(page_focus::LABEL), &mut |range, value| {
            let Some(label) = value.downcast_ref::<NSString>().map(|text| text.to_string()) else { return };
            out.push(Found { range, kind: Kind::Image, name: label, expanded: None });
        });
        out.sort_by_key(|found| (found.range.location, !found.kind.focusable()));
        out.truncate(5000);
        out
    }

    /// Where `range` is drawn, in the view's coordinates.
    fn rect_for(&self, range: NSRange) -> NSRect {
        let (Some(layout), Some(container)) = (unsafe { self.layoutManager() }, unsafe { self.textContainer() }) else {
            return NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        };
        let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut()) };
        let mut r = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
        let origin = self.textContainerOrigin();
        r.origin.x += origin.x;
        r.origin.y += origin.y;
        r
    }

    fn elements(&self) -> Retained<NSArray<AnyObject>> {
        if let Some(made) = self.ivars().elements.borrow().clone() {
            return made;
        }
        use objc2_app_kit::{NSAccessibilityButtonRole, NSAccessibilityCheckBoxRole, NSAccessibilityImageRole};
        let mtm = self.mtm();
        let found = self.found();
        let mut out: Vec<Retained<AnyObject>> = Vec::with_capacity(found.len());
        for (index, item) in found.iter().enumerate() {
            let element = Control::alloc(mtm).set_ivars(ControlIvars { owner: Weak::from(self), index });
            let element: Retained<Control> = unsafe { msg_send![super(element), init] };
            let role = unsafe {
                match item.kind {
                    Kind::Link(_) => objc2_app_kit::NSAccessibilityLinkRole,
                    Kind::Button(_) | Kind::Details(_) => NSAccessibilityButtonRole,
                    Kind::Task(_) => NSAccessibilityCheckBoxRole,
                    Kind::Image => NSAccessibilityImageRole,
                }
            };
            element.setAccessibilityRole(Some(role));
            element.setAccessibilityLabel(Some(&NSString::from_str(&item.name)));
            if let Kind::Task(ticked) = item.kind {
                let value = NSNumber::new_bool(ticked);
                unsafe { element.setAccessibilityValue(Some(&*value as &AnyObject)) };
            }
            if let Some(open) = item.expanded {
                element.setAccessibilityExpanded(open);
                element.setAccessibilityHelp(Some(&NSString::from_str(if open { "Expanded" } else { "Collapsed" })));
            }
            if let Kind::Link(target) = &item.kind {
                element.setAccessibilityHelp(Some(&NSString::from_str(target)));
            }
            element.setAccessibilityFocused(self.ivars().focus.get() == Some(index));
            unsafe { element.setAccessibilityParent(Some(self)) };
            element.setAccessibilityFrameInParentSpace(self.rect_for(item.range));
            out.push(Retained::into_super(Retained::into_super(Retained::into_super(element))));
        }
        let made = NSArray::from_retained_slice(&out);
        self.ivars().elements.replace(Some(made.clone()));
        made
    }

    /// Tab: the next (or previous) control; past the last, the window's
    /// next control.
    fn walk(&self, forward: bool) {
        let found = self.found();
        let stops: Vec<usize> = (0..found.len()).filter(|index| found[*index].kind.focusable()).collect();
        let at = self.ivars().focus.get().and_then(|focus| stops.iter().position(|stop| *stop == focus));
        match page_focus::step(at, stops.len(), forward) {
            Some(next) => self.set_focus(Some(stops[next])),
            None => {
                self.set_focus(None);
                if let Some(window) = self.window() {
                    if forward {
                        window.selectNextKeyView(None);
                    } else {
                        window.selectPreviousKeyView(None);
                    }
                }
            }
        }
    }

    fn set_focus(&self, index: Option<usize>) {
        let before = self.ivars().focus.replace(index);
        if before == index {
            return;
        }
        let found = self.found();
        if let Some(old) = before.and_then(|index| found.get(index)) {
            let r = self.rect_for(old.range);
            self.setNeedsDisplayInRect(NSRect::new(NSPoint::new(r.origin.x - 6.0, r.origin.y - 5.0), NSSize::new(r.size.width + 12.0, r.size.height + 10.0)));
        }
        let Some(item) = index.and_then(|index| found.get(index)) else { return };
        self.scrollRangeToVisible(item.range);
        if self.isEditable() {
            // Live: the caret on the control, as a click there puts it.
            self.setSelectedRange(NSRange::new(item.range.location, 0));
        }
        let r = self.rect_for(item.range);
        self.setNeedsDisplayInRect(NSRect::new(NSPoint::new(r.origin.x - 6.0, r.origin.y - 5.0), NSSize::new(r.size.width + 12.0, r.size.height + 10.0)));
        // VoiceOver follows the keyboard.
        self.ivars().elements.replace(None);
        let elements = self.elements();
        if let Some(index) = index.filter(|index| *index < elements.count()) {
            let element = elements.objectAtIndex(index);
            unsafe { objc2_app_kit::NSAccessibilityPostNotification(&element, objc2_app_kit::NSAccessibilityFocusedUIElementChangedNotification) };
        }
    }

    /// Act on control `index` as a click on it does.
    fn press(&self, index: usize) -> bool {
        let Some(item) = self.found().get(index).cloned() else { return false };
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![self, delegate] };
        let Some(delegate) = delegate else { return false };
        match &item.kind {
            Kind::Link(target) | Kind::Button(target) => {
                let target = NSString::from_str(target);
                let text: &NSTextView = self;
                let link: &AnyObject = &target;
                let _: Bool = unsafe { msg_send![&*delegate, textView: text, clickedOnLink: link, atIndex: item.range.location] };
                true
            }
            Kind::Details(section) => {
                let responds: bool = unsafe { msg_send![&*delegate, respondsToSelector: sel!(toggleDetails:)] };
                if responds {
                    let section = NSString::from_str(&section.to_string());
                    let _: () = unsafe { msg_send![&*delegate, toggleDetails: &*section] };
                }
                responds
            }
            Kind::Task(_) | Kind::Image => false,
        }
    }
}

/// For the probe: the accessibility tree under `root` as VoiceOver's API
/// sees it, one element a line, indented by depth.
pub fn dump(root: &AnyObject) -> String {
    let mut out = String::new();
    let mut count = 0;
    walk_tree(root, 0, &mut out, &mut count);
    out
}

fn string_of(object: &AnyObject, selector: objc2::runtime::Sel) -> Option<String> {
    let responds: bool = unsafe { msg_send![object, respondsToSelector: selector] };
    if !responds {
        return None;
    }
    let value: Option<Retained<AnyObject>> = unsafe { msg_send![object, performSelector: selector] };
    let value = value?;
    if let Some(text) = value.downcast_ref::<NSString>() {
        return Some(text.to_string()).filter(|text| !text.is_empty());
    }
    if let Some(number) = value.downcast_ref::<NSNumber>() {
        return Some(number.stringValue().to_string());
    }
    let description: Retained<NSString> = unsafe { msg_send![&*value, description] };
    Some(description.to_string().chars().take(80).collect())
}

fn walk_tree(object: &AnyObject, depth: usize, out: &mut String, count: &mut usize) {
    use std::fmt::Write;
    *count += 1;
    if *count > 6000 || depth > 40 {
        return;
    }
    let ignored: bool = {
        let responds: bool = unsafe { msg_send![object, respondsToSelector: sel!(isAccessibilityElement)] };
        responds && !unsafe { msg_send![object, isAccessibilityElement] }
    };
    let role = string_of(object, sel!(accessibilityRole)).unwrap_or_else(|| "?".into());
    let mut line = format!("{}{role}", "  ".repeat(depth));
    for (name, selector) in [
        ("label", sel!(accessibilityLabel)),
        ("title", sel!(accessibilityTitle)),
        ("value", sel!(accessibilityValue)),
        ("help", sel!(accessibilityHelp)),
    ] {
        if let Some(value) = string_of(object, selector) {
            let value: String = value.replace('\n', " ").chars().take(100).collect();
            let _ = write!(line, " {name}=\"{value}\"");
        }
    }
    let responds: bool = unsafe { msg_send![object, respondsToSelector: sel!(isAccessibilityExpanded)] };
    if responds && role.contains("Button") {
        let open: bool = unsafe { msg_send![object, isAccessibilityExpanded] };
        let _ = write!(line, " expanded={open}");
    }
    if ignored {
        line.push_str(" (group, not read)");
    }
    let _ = writeln!(out, "{line}");
    let responds: bool = unsafe { msg_send![object, respondsToSelector: sel!(accessibilityChildren)] };
    if !responds {
        return;
    }
    let children: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![object, accessibilityChildren] };
    for child in children.iter().flat_map(|list| list.iter()) {
        walk_tree(&child, depth + 1, out, count);
    }
}

/// For the probe: with `REZE_PROBE_AX=<file>`, write every window's
/// accessibility tree there once the note (and Settings) have settled.
/// `REZE_PROBE_FOCUS=swatches` first gives the Settings swatches the
/// keyboard, so the shot shows their focus ring.
pub fn probe_dump_later(mtm: MainThreadMarker) {
    let Some(path) = std::env::var_os("REZE_PROBE_AX") else { return };
    let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let mut out = String::new();
        for window in app.windows().iter() {
            if !window.isVisible() {
                continue;
            }
            if std::env::var("REZE_PROBE_FOCUS").as_deref() == Ok("swatches") && window.title().to_string() == "Settings" {
                if let Some(content) = window.contentView() {
                    for view in content.subviews().iter() {
                        if view.downcast_ref::<crate::swatches::Swatches>().is_some() {
                            window.makeKeyAndOrderFront(None);
                            window.makeFirstResponder(Some(&*view as &NSResponder));
                        }
                    }
                }
            }
            out.push_str(&format!("== window \"{}\"\n", window.title()));
            out.push_str(&dump(&window));
        }
        match std::fs::write(&path, out) {
            Ok(()) => eprintln!("reze-probe ax dump written"),
            Err(error) => eprintln!("reze-probe ax dump: {error}"),
        }
    });
    let delay = std::env::var("REZE_PROBE_AX_DELAY").ok().and_then(|d| d.parse().ok()).unwrap_or(2.5);
    unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(delay, false, &block) };
}
