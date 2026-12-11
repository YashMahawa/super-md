//! The find bar, as GTK's (`linux-gtk/src/find.rs`, Qt's reading search):
//! a floating card at the top of the note, centred, at most 960 points
//! wide, with the words, the match count, previous and next, Match case,
//! Whole word and Regular expression (each of those two shown only while
//! on: ⌥⌘W, ⌥⌘R), Find and replace where the note's Markdown is (Live,
//! Source, Split) and close. Every match gets a quiet wash and the shown
//! one GTK's orange; close matches (no exact one) a cooler blue. The logic
//! is `crate::find`.

use std::cell::{Cell, OnceCell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSAutoresizingMaskOptions, NSBezierPath, NSColor, NSControl, NSControlTextEditingDelegate, NSEvent,
    NSEventModifierFlags, NSGraphicsContext, NSMenu, NSResponder, NSScrollView, NSShadow, NSTextField, NSTextFieldDelegate,
    NSTextView, NSView,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::chrome::{draw_text, icon, manrope, mix, outline, round, width};
use crate::find::{Movement, Options, Outcome};
use crate::style::Ink;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Replace,
    Next,
    Previous,
    Word,
    Regex,
}

const TITLES: [(&str, Action); 6] = [
    ("Find…", Action::Open),
    ("Find and Replace…", Action::Replace),
    ("Find Next", Action::Next),
    ("Find Previous", Action::Previous),
    ("Match Whole Word", Action::Word),
    ("Regular Expression", Action::Regex),
];

impl Action {
    pub fn from_tag(tag: isize) -> Self {
        TITLES.get(tag.max(0) as usize).map_or(Action::Open, |(_, action)| *action)
    }
}

/// Tag the Edit menu's find items for `Action::from_tag`, with GTK's keys
/// in macOS's spelling (⌥⌘F replace, ⌥⌘W whole word, ⌥⌘R pattern).
pub fn tag_menu(menu: &NSMenu) {
    for (index, (title, action)) in TITLES.iter().enumerate() {
        if let Some(item) = menu.itemWithTitle(&NSString::from_str(title)) {
            item.setTag(index as isize);
            if matches!(action, Action::Replace | Action::Word | Action::Regex) {
                item.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
            }
        }
    }
}

const MAX_WIDTH: f64 = 960.0;
const PAD: f64 = 14.0;
const ROW: f64 = 44.0;
const GAP: f64 = 7.0;
const TOP: f64 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Previous,
    Next,
    Case,
    Word,
    Regex,
    ReplaceToggle,
    Close,
    ReplaceOne,
    ReplaceAll,
}

/// Where everything sits in a bar `bounds` wide (flipped).
struct Spots {
    card: NSRect,
    field: NSRect,
    status: NSRect,
    buttons: Vec<(Part, NSRect)>,
    replace: Option<NSRect>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn inside(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x && p.x < r.origin.x + r.size.width && p.y >= r.origin.y && p.y < r.origin.y + r.size.height
}

fn pill_font() -> Retained<objc2_app_kit::NSFont> {
    manrope(15.0, 500.0)
}

pub struct State {
    text: OnceCell<Retained<NSTextView>>,
    find: OnceCell<Retained<NSTextField>>,
    with: OnceCell<Retained<NSTextField>>,
    ink: RefCell<Option<Ink>>,
    options: Cell<Options>,
    replacing: Cell<bool>,
    /// The shown match, in the text's UTF-16 units.
    active: Cell<Option<(usize, usize)>>,
    /// Where to search from when no match is shown (the caret).
    anchor: Cell<usize>,
    status: RefCell<String>,
    loose: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeFindBar"]
    #[ivars = State]
    pub struct Bar;

    impl Bar {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.paint();
        }

        /// Only the card takes clicks; the note shows and works around it.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            if self.on_card(point) { unsafe { msg_send![super(self), hitTest: point] } } else { None }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let part = self.spots().buttons.into_iter().find(|(_, r)| inside(*r, point)).map(|(part, _)| part);
            if let Some(part) = part {
                self.press(part);
            }
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            unsafe { msg_send![super(self), setFrameSize: size] }
            self.place();
        }

        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, notification: &NSNotification) {
            let object = notification.object();
            let from_find = object.as_deref().and_then(|object| object.downcast_ref::<NSTextField>()).is_some_and(|field| self.ivars().find.get().is_some_and(|find| std::ptr::eq(field, &**find)));
            if from_find {
                self.search(Movement::Update, true);
            }
        }

        /// Return finds the next match (Shift+Return the previous; in the
        /// replace field, Return replaces); Escape closes.
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, control: &NSControl, _view: &NSTextView, command: Sel) -> bool {
            self.command(control, command)
        }
    }

    unsafe impl NSObjectProtocol for Bar {}
    unsafe impl NSControlTextEditingDelegate for Bar {}
    unsafe impl NSTextFieldDelegate for Bar {}
);

thread_local! {
    /// One bar per note view (each window has its own).
    static BARS: RefCell<Vec<Retained<Bar>>> = const { RefCell::new(Vec::new()) };
}

/// The bar made for `text`, if any.
fn bar_for(text: &NSTextView) -> Option<Retained<Bar>> {
    BARS.with(|bars| bars.borrow().iter().find(|bar| bar.ivars().text.get().is_some_and(|mine| std::ptr::eq(&**mine, text))).cloned())
}

fn field(mtm: MainThreadMarker, placeholder: &str, bar: &Bar) -> Retained<NSTextField> {
    let field = NSTextField::new(mtm);
    field.setBezeled(false);
    field.setBordered(false);
    field.setDrawsBackground(false);
    field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
    field.setFont(Some(&manrope(16.0, 400.0)));
    field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
    unsafe { field.setDelegate(Some(ProtocolObject::from_ref(bar))) };
    field.cell().inspect(|cell| cell.setScrollable(true));
    bar.addSubview(&field);
    field
}

/// Work the find bar over `scroll`'s note `text`, painted in `ink`.
pub fn act(scroll: &NSScrollView, text: &Retained<NSTextView>, ink: Ink, action: Action) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let bar = bar_for(text).unwrap_or_else(|| {
        {
            let this = Bar::alloc(mtm).set_ivars(State {
                text: OnceCell::new(),
                find: OnceCell::new(),
                with: OnceCell::new(),
                ink: RefCell::new(None),
                options: Cell::new(Options::default()),
                replacing: Cell::new(false),
                active: Cell::new(None),
                anchor: Cell::new(0),
                status: RefCell::new(String::new()),
                loose: Cell::new(false),
            });
            let this: Retained<Bar> = unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 600.0, 80.0)] };
            this.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);
            let _ = this.ivars().find.set(field(mtm, "Find in this note", &this));
            let _ = this.ivars().with.set(field(mtm, "Replace with", &this));
            let _ = this.ivars().text.set(text.clone());
            BARS.with(|bars| bars.borrow_mut().push(this.clone()));
            this
        }
    });
    *bar.ivars().ink.borrow_mut() = Some(ink);
    if let Some(ink) = bar.ivars().ink.borrow().as_ref() {
        for field in [bar.ivars().find.get(), bar.ivars().with.get()].into_iter().flatten() {
            field.setTextColor(Some(&ink.text));
        }
    }
    let shown = unsafe { bar.superview() }.is_some();
    if !shown {
        let bounds = scroll.bounds();
        let top = if scroll.isFlipped() { 0.0 } else { bounds.size.height - 200.0 };
        bar.setFrame(rect(0.0, top, bounds.size.width, 200.0));
        // Pinned to the scroll view's top edge, whichever way it counts.
        bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | if scroll.isFlipped() { NSAutoresizingMaskOptions::ViewMaxYMargin } else { NSAutoresizingMaskOptions::ViewMinYMargin });
        scroll.addSubview(&bar);
        bar.ivars().anchor.set(text.selectedRange().location);
        bar.ivars().active.set(None);
    }
    let editable = text.isEditable();
    let (find, with) = (bar.ivars().find.get().unwrap(), bar.ivars().with.get().unwrap());
    let window = bar.window();
    let mut options = bar.ivars().options.get();
    match action {
        Action::Open | Action::Replace => {
            // macOS's habit: a selection becomes the words to find.
            let selection = text.selectedRange();
            if !shown && selection.length > 0 && selection.length < 200 {
                let all = text.string();
                let units: Vec<u16> = all.to_string().encode_utf16().collect();
                if let Some(words) = units.get(selection.location..selection.location + selection.length) {
                    let words = String::from_utf16_lossy(words);
                    if !words.contains('\n') {
                        find.setStringValue(&NSString::from_str(&words));
                    }
                }
            }
            if action == Action::Replace {
                bar.ivars().replacing.set(editable);
            }
            let target = if action == Action::Replace && editable && !find.stringValue().is_empty() { with } else { find };
            if let Some(window) = &window {
                window.makeFirstResponder(Some(target));
            }
            unsafe { target.selectText(None) };
        }
        Action::Word => options.word = !options.word,
        Action::Regex => options.regex = !options.regex,
        Action::Next | Action::Previous => {}
    }
    bar.ivars().options.set(options);
    bar.place();
    let movement = match action {
        Action::Next => Movement::Next,
        Action::Previous => Movement::Previous,
        _ => Movement::Update,
    };
    bar.search(movement, true);
}

/// For the probe: find `words` (`--find`), with `+case`, `+word`,
/// `+regex`, `+replace=WITH` and `+next` steps after a `|`.
pub fn probe(scroll: &NSScrollView, text: &Retained<NSTextView>, ink: impl Fn() -> Ink, script: &str) {
    let (words, steps) = script.split_once('|').unwrap_or((script, ""));
    act(scroll, text, ink(), Action::Open);
    let Some(bar) = bar_for(text) else { return };
    if let Some(find) = bar.ivars().find.get() {
        find.setStringValue(&NSString::from_str(words));
    }
    bar.search(Movement::Update, true);
    for step in steps.split(',').map(str::trim).filter(|step| !step.is_empty()) {
        match step {
            "case" => bar.press(Part::Case),
            "next" => bar.press(Part::Next),
            "word" => act(scroll, text, ink(), Action::Word),
            "regex" => act(scroll, text, ink(), Action::Regex),
            "all" => bar.press(Part::ReplaceAll),
            "one" => bar.press(Part::ReplaceOne),
            _ => {
                if let Some(with) = step.strip_prefix("replace=") {
                    act(scroll, text, ink(), Action::Replace);
                    if let Some(field) = bar.ivars().with.get() {
                        field.setStringValue(&NSString::from_str(with));
                    }
                }
            }
        }
    }
    eprintln!("reze-probe find {words:?}: {}", bar.ivars().status.borrow());
}

/// The note was laid out again (a mode, a tab, a repaint): find again in
/// it, without moving the page.
pub fn refresh(text: &NSTextView) {
    let Some(bar) = bar_for(text).filter(|bar| unsafe { bar.superview() }.is_some()) else { return };
    {
        if !text.isEditable() {
            bar.ivars().replacing.set(false);
        }
        bar.place();
        bar.search(Movement::Update, false);
    }
}

impl Bar {
    fn on_card(&self, point: NSPoint) -> bool {
        let Some(superview) = (unsafe { self.superview() }) else { return false };
        let local = self.convertPoint_fromView(point, Some(&*superview));
        inside(self.spots().card, local)
    }

    fn command(&self, control: &NSControl, command: Sel) -> bool {
        let in_with = self.ivars().with.get().is_some_and(|with| std::ptr::eq(control, &***with));
        if command == sel!(insertNewline:) {
            let shift = NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|event| event.modifierFlags().contains(NSEventModifierFlags::Shift));
            if in_with {
                self.replace(false);
            } else {
                self.search(if shift { Movement::Previous } else { Movement::Next }, true);
            }
            return true;
        }
        if command == sel!(cancelOperation:) {
            self.close();
            return true;
        }
        false
    }

    fn editable(&self) -> bool {
        self.ivars().text.get().is_some_and(|text| text.isEditable())
    }

    fn spots(&self) -> Spots {
        let bounds = self.bounds();
        let w = (bounds.size.width - 48.0).min(MAX_WIDTH).max(320.0);
        let x = ((bounds.size.width - w) / 2.0).round();
        let options = self.ivars().options.get();
        let replacing = self.ivars().replacing.get() && self.editable();
        let height = PAD * 2.0 + ROW + if replacing { GAP + ROW } else { 0.0 };
        let card = rect(x, TOP, w, height);
        let y = TOP + PAD;
        let mut parts = vec![Part::Close];
        if self.editable() {
            parts.push(Part::ReplaceToggle);
        }
        if options.regex {
            parts.push(Part::Regex);
        }
        if options.word {
            parts.push(Part::Word);
        }
        parts.extend([Part::Case, Part::Next, Part::Previous]);
        let mut right = x + w - PAD;
        let mut buttons = Vec::new();
        for part in parts {
            right -= ROW;
            buttons.push((part, rect(right, y, ROW, ROW)));
            right -= GAP;
        }
        let status_w = if self.ivars().status.borrow().is_empty() { 0.0 } else { (width(&self.ivars().status.borrow(), &manrope(15.0, 500.0)).ceil() + 20.0).max(60.0) };
        let status = rect(right - status_w, y, status_w, ROW);
        let field = rect(x + PAD, y, (status.origin.x - GAP - x - PAD).max(120.0), ROW);
        let mut replace = None;
        if replacing {
            let y = y + ROW + GAP;
            let mut right = x + w - PAD;
            for (part, label) in [(Part::ReplaceAll, "Replace all"), (Part::ReplaceOne, "Replace")] {
                let pill = width(label, &pill_font()).ceil() + 32.0;
                right -= pill;
                buttons.push((part, rect(right, y, pill, ROW)));
                right -= GAP;
            }
            replace = Some(rect(x + PAD, y, (right - x - PAD).max(120.0), ROW));
        }
        Spots { card, field, status, buttons, replace }
    }

    fn place(&self) {
        let at = self.spots();
        // The bar's own height follows the card's, from the scroll view's top.
        let height = at.card.origin.y + at.card.size.height + 24.0;
        let frame = self.frame();
        if (frame.size.height - height).abs() > 0.5 {
            if let Some(superview) = unsafe { self.superview() } {
                let y = if superview.isFlipped() { 0.0 } else { superview.bounds().size.height - height };
                self.setFrame(rect(0.0, y, superview.bounds().size.width, height));
                return;
            }
        }
        let inner = |r: NSRect| rect(r.origin.x + 14.0, r.origin.y + 11.0, r.size.width - 28.0, 22.0);
        if let Some(find) = self.ivars().find.get() {
            find.setFrame(inner(at.field));
        }
        if let Some(with) = self.ivars().with.get() {
            with.setHidden(at.replace.is_none());
            if let Some(r) = at.replace {
                with.setFrame(inner(r));
            }
        }
        self.setNeedsDisplay(true);
    }

    fn press(&self, part: Part) {
        let mut options = self.ivars().options.get();
        match part {
            Part::Previous => return self.search(Movement::Previous, true),
            Part::Next => return self.search(Movement::Next, true),
            Part::Close => return self.close(),
            Part::ReplaceOne => return self.replace(false),
            Part::ReplaceAll => return self.replace(true),
            Part::Case => options.case = !options.case,
            Part::Word => options.word = !options.word,
            Part::Regex => options.regex = !options.regex,
            Part::ReplaceToggle => {
                let on = !self.ivars().replacing.get();
                self.ivars().replacing.set(on);
                if let (true, Some(with), Some(window)) = (on, self.ivars().with.get(), self.window()) {
                    self.place();
                    window.makeFirstResponder(Some(with));
                }
            }
        }
        self.ivars().options.set(options);
        self.place();
        self.search(Movement::Update, true);
    }

    fn term(&self) -> String {
        self.ivars().find.get().map(|find| find.stringValue().to_string()).unwrap_or_default()
    }

    fn clear(&self, text: &NSTextView) {
        let Some(layout) = (unsafe { text.layoutManager() }) else { return };
        let length = unsafe { text.textStorage() }.map_or(0, |storage| storage.length());
        let all = NSRange::new(0, length);
        unsafe {
            for key in [objc2_app_kit::NSBackgroundColorAttributeName, objc2_app_kit::NSForegroundColorAttributeName, objc2_app_kit::NSUnderlineStyleAttributeName] {
                layout.removeTemporaryAttribute_forCharacterRange(key, all);
            }
        }
    }

    /// Find again and show the chosen match; `reveal` scrolls to it.
    fn search(&self, movement: Movement, reveal: bool) {
        let Some(text) = self.ivars().text.get() else { return };
        self.clear(text);
        let shown = text.string().to_string();
        let outcome = crate::find::search(&shown, &self.term(), self.ivars().options.get());
        self.ivars().loose.set(false);
        let status = match outcome {
            Outcome::Empty => {
                self.ivars().active.set(None);
                String::new()
            }
            Outcome::Invalid => {
                self.ivars().active.set(None);
                "Invalid pattern".to_owned()
            }
            Outcome::Found { ranges, .. } if ranges.is_empty() => {
                self.ivars().active.set(None);
                "No matches".to_owned()
            }
            Outcome::Found { ranges, loose } => {
                let anchor = self.ivars().anchor.get();
                let current = self.ivars().active.get().unwrap_or((anchor, anchor));
                let index = crate::find::choose(&ranges, current, movement).unwrap_or(0);
                let chosen = ranges[index];
                self.ivars().active.set(Some(chosen));
                self.ivars().anchor.set(chosen.0);
                self.ivars().loose.set(loose);
                self.paint_matches(text, &ranges, chosen, loose);
                if reveal {
                    self.reveal(text, chosen);
                }
                crate::find::status(index, ranges.len(), loose)
            }
        };
        *self.ivars().status.borrow_mut() = status;
        self.place();
    }

    fn paint_matches(&self, text: &NSTextView, ranges: &[(usize, usize)], chosen: (usize, usize), loose: bool) {
        let Some(layout) = (unsafe { text.layoutManager() }) else { return };
        let srgb = |r: f64, g: f64, b: f64, a: f64| NSColor::colorWithSRGBRed_green_blue_alpha(r / 255.0, g / 255.0, b / 255.0, a);
        // Every other match: a quieter wash, as in Typora and Obsidian.
        let wash = srgb(242.0, 196.0, 146.0, 0.38);
        for &(start, end) in ranges.iter().take(5_000) {
            unsafe { layout.addTemporaryAttribute_value_forCharacterRange(objc2_app_kit::NSBackgroundColorAttributeName, &wash, NSRange::new(start, end - start)) };
        }
        let (background, foreground) = if loose { (srgb(169.0, 201.0, 239.0, 1.0), srgb(16.0, 35.0, 58.0, 1.0)) } else { (srgb(242.0, 196.0, 146.0, 1.0), srgb(56.0, 34.0, 15.0, 1.0)) };
        let range = NSRange::new(chosen.0, chosen.1 - chosen.0);
        unsafe {
            layout.addTemporaryAttribute_value_forCharacterRange(objc2_app_kit::NSBackgroundColorAttributeName, &background, range);
            layout.addTemporaryAttribute_value_forCharacterRange(objc2_app_kit::NSForegroundColorAttributeName, &foreground, range);
            if loose {
                let style = objc2_foundation::NSNumber::new_isize(0x01 | 0x0200); // single, dotted
                layout.addTemporaryAttribute_value_forCharacterRange(objc2_app_kit::NSUnderlineStyleAttributeName, &style, range);
            }
        }
    }

    /// Scroll the match into view below the card (GTK's 14 % from the
    /// top); in Live and Source the caret goes to it, so a formula or table
    /// shows its Markdown there.
    fn reveal(&self, text: &NSTextView, (start, end): (usize, usize)) {
        if text.isEditable() {
            text.setSelectedRange(NSRange::new(start, 0));
        }
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(NSRange::new(start, end - start), std::ptr::null_mut()) };
        let mut found = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
        let origin = text.textContainerOrigin();
        found.origin.x += origin.x;
        found.origin.y += origin.y;
        let Some(scroll) = text.enclosingScrollView() else { return };
        let clip = scroll.contentView();
        let visible = clip.documentVisibleRect();
        let magnification = scroll.magnification().max(0.1);
        let covered = (self.spots().card.origin.y + self.spots().card.size.height + 12.0) / magnification;
        let fits = found.origin.y >= visible.origin.y + covered && found.origin.y + found.size.height <= visible.origin.y + visible.size.height - 16.0;
        if fits {
            return;
        }
        let room = (text.frame().size.height - visible.size.height).max(0.0);
        let y = (found.origin.y - (0.14 * visible.size.height).max(covered + 8.0)).clamp(0.0, room);
        clip.scrollToPoint(NSPoint::new(visible.origin.x, y.round()));
        scroll.reflectScrolledClipView(&clip);
    }

    /// Replace the shown match (or every one) as one undoable edit.
    fn replace(&self, all: bool) {
        let Some(text) = self.ivars().text.get().filter(|text| text.isEditable()) else { return };
        let Some(storage) = (unsafe { text.textStorage() }) else { return };
        let with = self.ivars().with.get().map(|with| with.stringValue().to_string()).unwrap_or_default();
        let shown = text.string().to_string();
        let from = self.ivars().active.get().map_or(self.ivars().anchor.get(), |active| active.0);
        let edits = crate::find::plan_replace(&shown, &self.term(), self.ivars().options.get(), &with, from, all);
        if edits.is_empty() {
            return;
        }
        self.clear(text);
        text.breakUndoCoalescing();
        let undo = text.undoManager();
        if let Some(undo) = &undo {
            undo.beginUndoGrouping();
        }
        for edit in edits.iter().rev() {
            let range = NSRange::new(edit.start, edit.length);
            let replacement = NSString::from_str(&edit.text);
            if text.shouldChangeTextInRange_replacementString(range, Some(&replacement)) {
                storage.replaceCharactersInRange_withString(range, &replacement);
            }
        }
        if let Some(undo) = &undo {
            undo.endUndoGrouping();
        }
        text.didChangeText();
        let last = &edits[edits.len() - 1];
        self.ivars().active.set(None);
        self.ivars().anchor.set(if all { 0 } else { last.start + last.text.encode_utf16().count() });
        self.search(Movement::Update, true);
        if all {
            *self.ivars().status.borrow_mut() = format!("Replaced {}", edits.len());
            self.ivars().loose.set(false);
            self.place();
        }
    }

    fn close(&self) {
        let Some(text) = self.ivars().text.get() else { return };
        self.clear(text);
        self.removeFromSuperview();
        if let Some(window) = text.window() {
            window.makeFirstResponder(Some(text));
        }
        // As macOS's own find bar: the shown match stays selected.
        if let Some((start, end)) = self.ivars().active.take() {
            text.setSelectedRange(NSRange::new(start, end - start));
        }
    }

    fn paint(&self) {
        let Some(ink) = self.ivars().ink.borrow().as_ref().map(|ink| (ink.raised.clone(), ink.line.clone(), ink.paper.clone(), ink.text.clone(), ink.muted.clone(), ink.accent.clone(), ink.on_accent.clone())) else { return };
        let (raised, line, paper, text, muted, accent, on_accent) = ink;
        let at = self.spots();
        let scale = self.window().map_or(2.0, |window| window.backingScaleFactor());
        let options = self.ivars().options.get();
        NSGraphicsContext::saveGraphicsState_class();
        let shadow = NSShadow::new();
        shadow.setShadowColor(Some(&NSColor::blackColor().colorWithAlphaComponent(0.34)));
        shadow.setShadowBlurRadius(24.0);
        shadow.setShadowOffset(NSSize::new(0.0, -6.0));
        shadow.set();
        round(at.card, 24.0, &raised);
        NSGraphicsContext::restoreGraphicsState_class();
        outline(at.card, 24.0, &line);
        for r in std::iter::once(at.field).chain(at.replace) {
            round(r, 14.0, &paper);
            outline(r, 14.0, &line);
        }
        let status = self.ivars().status.borrow().clone();
        if !status.is_empty() {
            let font = manrope(15.0, if self.ivars().loose.get() { 650.0 } else { 500.0 });
            let middle = at.status.origin.y + ROW / 2.0;
            if self.ivars().loose.get() {
                let blue = NSColor::colorWithSRGBRed_green_blue_alpha(169.0 / 255.0, 201.0 / 255.0, 239.0 / 255.0, 1.0);
                round(rect(at.status.origin.x, middle - 14.0, at.status.size.width, 28.0), 14.0, &blue.colorWithAlphaComponent(0.18));
                draw_text(&status, &font, &mix(&blue, &text, 0.75), at.status.origin.x + 10.0, middle, at.status.size.width - 12.0);
            } else {
                draw_text(&status, &font, &muted, at.status.origin.x + 10.0, middle, at.status.size.width - 12.0);
            }
        }
        for (part, r) in &at.buttons {
            let on = match part {
                Part::Case => options.case,
                Part::Word => options.word,
                Part::Regex => options.regex,
                Part::ReplaceToggle => self.ivars().replacing.get(),
                _ => false,
            };
            let (fill, ink) = if on { (accent.clone(), on_accent.clone()) } else { (paper.clone(), text.clone()) };
            round(*r, ROW / 2.0, &fill);
            let label = match part {
                Part::ReplaceOne => Some("Replace"),
                Part::ReplaceAll => Some("Replace all"),
                _ => None,
            };
            if let Some(label) = label {
                let shown = width(label, &pill_font());
                draw_text(label, &pill_font(), &ink, r.origin.x + (r.size.width - shown) / 2.0, r.origin.y + ROW / 2.0, r.size.width);
                continue;
            }
            let name = match part {
                Part::Previous => "FindPrevious",
                Part::Next => "FindNext",
                Part::Case => "MatchCase",
                Part::Word => "WholeWord",
                Part::Regex => "Regex",
                Part::ReplaceToggle => "FindReplace",
                _ => "X",
            };
            if let Some(image) = icon(name, &ink, 20.0, scale) {
                image.drawInRect(rect(r.origin.x + 12.0, r.origin.y + 12.0, 20.0, 20.0));
            }
        }
        let _ = NSBezierPath::new;
    }
}
