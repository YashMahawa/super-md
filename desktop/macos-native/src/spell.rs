//! Spell and grammar checking in the editor, as the GTK app's (off by
//! default; Settings › Writing assistance turns each on). Misspellings get
//! GTK's red wavy underline with suggestions and "Add to dictionary" on
//! right-click; grammar (repeated words, a/an in English) GTK's blue one.
//! Code, maths, links and front matter are never checked (`proofread`).
//!
//! macOS's own dictionaries judge the words (NSSpellChecker), so the words
//! a person taught any Mac app are known here too. The underlines are drawn
//! by a transparent view over the text, not by AppKit's spelling markers,
//! so they look as GTK's do.

use std::cell::{Cell, RefCell};
use std::ops::Range;

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSBezierPath, NSColor, NSMenu, NSMenuItem, NSResponder, NSSpellChecker, NSTextView, NSView};
use objc2_foundation::{NSObject, NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::proofread;

/// GTK's underline colours (`spell.rs` there), the same in every theme.
const SPELLING: (f64, f64, f64) = (0.93, 0.36, 0.36);
const GRAMMAR: (f64, f64, f64) = (0.42, 0.66, 0.98);

/// The saved choices: spelling, grammar (both off until turned on, as GTK).
pub fn settings() -> (bool, bool) {
    let saved = crate::theme::load();
    (saved["spellcheck"].as_bool().unwrap_or(false), saved["grammarcheck"].as_bool().unwrap_or(false))
}

/// The dictionary chosen in Settings; `None` lets macOS tell the language.
pub fn chosen_language() -> Option<String> {
    crate::theme::load()["spelllanguage"].as_str().filter(|tag| !tag.is_empty()).map(str::to_owned)
}

/// Save one choice (`spellcheck`, `grammarcheck`, `spelllanguage`) and
/// check every editor again.
pub fn choose(key: &str, value: serde_json::Value) {
    if let Err(error) = crate::theme::save(key, value) {
        eprintln!("Could not save {key}: {error}");
    }
    settings_changed();
}

/// The languages macOS can check, as (code, name in the person's language).
pub fn languages() -> Vec<(String, String)> {
    let locale = objc2_foundation::NSLocale::currentLocale();
    let mut out: Vec<(String, String)> = NSSpellChecker::sharedSpellChecker()
        .availableLanguages()
        .iter()
        .map(|code| {
            let name = locale.localizedStringForLocaleIdentifier(&code).to_string();
            (code.to_string(), name)
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The installed dictionary for a tag such as `de-DE`, `de_DE` or `de`.
fn resolve(tag: &str, available: &[String]) -> Option<String> {
    let exact = tag.replace('-', "_");
    let primary = exact.split('_').next().unwrap_or("").to_ascii_lowercase();
    [exact.clone(), primary.clone()]
        .into_iter()
        .find(|candidate| available.iter().any(|code| code == candidate))
        .or_else(|| available.iter().find(|code| code.starts_with(&format!("{primary}_"))).cloned())
}

thread_local! {
    static ALL: RefCell<Vec<Weak<Marks>>> = const { RefCell::new(Vec::new()) };
}

/// Check every editor again (a setting changed, a word was learned).
pub fn settings_changed() {
    let all: Vec<Retained<Marks>> = ALL.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|marks| marks.load().is_some());
        all.iter().filter_map(Weak::load).collect()
    });
    for marks in all {
        marks.check();
    }
}

#[derive(Default)]
pub struct State {
    text: RefCell<Option<Weak<NSTextView>>>,
    spelling: RefCell<Vec<Range<usize>>>,
    grammar: RefCell<Vec<Range<usize>>>,
    active: Cell<bool>,
    /// Bumped by each edit: only the last pause in typing checks.
    generation: Cell<u64>,
    tag: Cell<isize>,
    /// The misspelling the context menu was opened on.
    clicked: RefCell<Option<NSRange>>,
}

define_class!(
    /// The underlines, drawn over the text view (and scrolled with it).
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSpellMarks"]
    #[ivars = State]
    pub struct Marks;

    impl Marks {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// Clicks go to the text underneath.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut AnyObject {
            std::ptr::null_mut()
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            self.paint(dirty);
        }
    }
);

impl Marks {
    /// Lay the underlines over `text`.
    pub fn attach(mtm: MainThreadMarker, text: &NSTextView) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(State::default());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: text.bounds()] };
        this.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        *this.ivars().text.borrow_mut() = Some(Weak::from(text));
        this.ivars().tag.set(NSSpellChecker::uniqueSpellDocumentTag());
        text.addSubview(&this);
        // AppKit's own markers stay off: these take their place.
        text.setContinuousSpellCheckingEnabled(false);
        text.setGrammarCheckingEnabled(false);
        ALL.with(|all| all.borrow_mut().push(Weak::from(&*this)));
        this
    }

    fn text(&self) -> Option<Retained<NSTextView>> {
        self.ivars().text.borrow().as_ref().and_then(Weak::load)
    }

    /// The note was filled anew (another tab, another mode): proofread it
    /// now when it is edited here (Source, Live, Split), else clear.
    pub fn refresh(&self, active: bool) {
        self.ivars().active.set(active);
        self.ivars().generation.set(self.ivars().generation.get() + 1);
        self.check();
    }

    /// After an edit: the underlines move with the text, and the note is
    /// checked again once the typing pauses.
    pub fn edited(&self, before: &str, after: &str) {
        if self.ivars().spelling.borrow().is_empty() && self.ivars().grammar.borrow().is_empty() && !self.wanted() {
            return;
        }
        proofread::shift(&mut self.ivars().spelling.borrow_mut(), before, after);
        proofread::shift(&mut self.ivars().grammar.borrow_mut(), before, after);
        self.setNeedsDisplay(true);
        let generation = self.ivars().generation.get() + 1;
        self.ivars().generation.set(generation);
        let this = self.retain();
        let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            if this.ivars().generation.get() == generation {
                this.check();
            }
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.35, false, &block) };
    }

    fn wanted(&self) -> bool {
        let (spell, grammar) = settings();
        self.ivars().active.get() && (spell || grammar)
    }

    fn clear(&self) {
        let had = !self.ivars().spelling.borrow().is_empty() || !self.ivars().grammar.borrow().is_empty();
        self.ivars().spelling.borrow_mut().clear();
        self.ivars().grammar.borrow_mut().clear();
        if had {
            self.setNeedsDisplay(true);
        }
    }

    /// The note's dictionaries: its `lang:` property, else Settings' choice,
    /// else none (macOS tells the language itself).
    fn dictionaries(&self, source: &str) -> (Vec<String>, bool) {
        let checker = NSSpellChecker::sharedSpellChecker();
        let available: Vec<String> = checker.availableLanguages().iter().map(|code| code.to_string()).collect();
        let mut wanted = proofread::note_languages(source);
        if wanted.is_empty() {
            wanted.extend(chosen_language());
        }
        let english = if wanted.is_empty() { checker.language().to_string().starts_with("en") } else { proofread::is_english(&wanted) };
        let mut found: Vec<String> = wanted.iter().filter_map(|tag| resolve(tag, &available)).collect();
        found.dedup();
        (found, english)
    }

    /// Proofread the whole note now.
    pub fn check(&self) {
        let Some(text) = self.text() else { return };
        let (spell, grammar) = settings();
        if !self.ivars().active.get() || !(spell || grammar) {
            return self.clear();
        }
        let string = text.string();
        let source = string.to_string();
        if source.len() > 2_000_000 {
            return self.clear();
        }
        let (languages, english) = self.dictionaries(&source);
        let spelling = if spell {
            let masked = NSString::from_str(&proofread::masked(&source));
            let tag = self.ivars().tag.get();
            let lists: Vec<Vec<Range<usize>>> = if languages.is_empty() {
                vec![misspelled(&masked, None, tag)]
            } else {
                languages.iter().map(|code| misspelled(&masked, Some(&NSString::from_str(code)), tag)).collect()
            };
            proofread::keep_misspellings(&source, &proofread::flagged_by_all(&lists))
        } else {
            Vec::new()
        };
        let grammar = if grammar && english { proofread::grammar(&source) } else { Vec::new() };
        *self.ivars().spelling.borrow_mut() = spelling;
        *self.ivars().grammar.borrow_mut() = grammar;
        self.setNeedsDisplay(true);
    }

    /// How many words are underlined (spelling, grammar), for the probe.
    pub fn counts(&self) -> (usize, usize) {
        (self.ivars().spelling.borrow().len(), self.ivars().grammar.borrow().len())
    }

    /// The first misspelling, for the probe.
    pub fn first_misspelling(&self) -> Option<Range<usize>> {
        self.ivars().spelling.borrow().first().cloned()
    }

    /// For the probe: a right-click on the first misspelling, through the
    /// window as a person's arrives (the menu then stays open).
    pub fn probe_menu(&self, window: &objc2_app_kit::NSWindow) {
        let (Some(text), Some(range)) = (self.text(), self.first_misspelling()) else { return eprintln!("reze-probe spell menu: no misspelling") };
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        layout.ensureLayoutForTextContainer(&container);
        let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(NSRange::new(range.start, range.end - range.start), std::ptr::null_mut()) };
        let rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
        text.scrollRangeToVisible(NSRange::new(range.start, range.end - range.start));
        let origin = text.textContainerOrigin();
        let point = text.convertPoint_toView(NSPoint::new(rect.origin.x + origin.x + rect.size.width / 2.0, rect.origin.y + origin.y + rect.size.height / 2.0), None);
        if let Some(event) = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            objc2_app_kit::NSEventType::RightMouseDown,
            point,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        ) {
            objc2_app_kit::NSApplication::sharedApplication(self.mtm()).postEvent_atStart(&event, false);
        }
        eprintln!("reze-probe spell menu at {:.0},{:.0}", point.x, point.y);
    }

    fn paint(&self, dirty: NSRect) {
        let Some(text) = self.text() else { return };
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let length = text.string().length();
        let origin = text.textContainerOrigin();
        let area = NSRect::new(NSPoint::new(dirty.origin.x - origin.x, dirty.origin.y - origin.y - 4.0), NSSize::new(dirty.size.width, dirty.size.height + 8.0));
        let glyphs = layout.glyphRangeForBoundingRect_inTextContainer(area, &container);
        let shown = unsafe { layout.characterRangeForGlyphRange_actualGlyphRange(glyphs, std::ptr::null_mut()) };
        let (first, last) = (shown.location, shown.location + shown.length);
        for (marks, (r, g, b)) in [(&self.ivars().spelling, SPELLING), (&self.ivars().grammar, GRAMMAR)] {
            let colour = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0);
            colour.setStroke();
            for range in marks.borrow().iter().filter(|range| range.end > first && range.start < last && range.end <= length) {
                let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(NSRange::new(range.start, range.end - range.start), std::ptr::null_mut()) };
                let mut at = glyphs.location;
                let end = glyphs.location + glyphs.length;
                // One wave per line the word lies on.
                while at < end {
                    let mut line = NSRange::new(0, 0);
                    let fragment = unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(at, &mut line) };
                    let part_end = end.min(line.location + line.length);
                    if part_end <= at {
                        break;
                    }
                    let part = NSRange::new(at, part_end - at);
                    let rect = layout.boundingRectForGlyphRange_inTextContainer(part, &container);
                    if rect.size.width >= 1.0 {
                        let baseline = fragment.origin.y + layout.locationForGlyphAtIndex(at).y + origin.y;
                        wave(rect.origin.x + origin.x, rect.origin.x + rect.size.width + origin.x, baseline + 2.5);
                    }
                    at = part_end;
                }
            }
        }
    }

    /// Put suggestions and "Add to dictionary" at the top of the text
    /// view's menu when it opens on a misspelling (as GTK's), and take out
    /// AppKit's own spelling items, which would turn its markers back on.
    pub fn menu(&self, menu: &NSMenu, index: usize, target: &AnyObject, replace: Sel, learn: Sel) {
        for item in menu.itemArray().iter() {
            let spelling = item.submenu().is_some_and(|sub| {
                sub.itemArray().iter().any(|inner| inner.action().is_some_and(|action| action == objc2::sel!(toggleContinuousSpellChecking:) || action == objc2::sel!(showGuessPanel:)))
            });
            // AppKit's own guesses, Ignore and Learn for the word under
            // the pointer: ours take their place.
            let own = item.action().is_some_and(|action| action.name().to_str().is_ok_and(|name| name.contains("pelling") || name.contains("Guess")));
            if spelling || own {
                menu.removeItem(&item);
            }
        }
        // No separator left first or twice in a row.
        let mut previous_separator = true;
        for item in menu.itemArray().iter() {
            if item.isSeparatorItem() {
                if previous_separator {
                    menu.removeItem(&item);
                }
                previous_separator = true;
            } else {
                previous_separator = false;
            }
        }
        let Some(text) = self.text() else { return };
        let found = self.ivars().spelling.borrow().iter().find(|range| range.start <= index && index < range.end).cloned();
        let Some(found) = found else { return };
        let range = NSRange::new(found.start, found.end - found.start);
        let string = text.string();
        let word = string.substringWithRange(range).to_string();
        *self.ivars().clicked.borrow_mut() = Some(range);
        let (languages, _) = self.dictionaries(&string.to_string());
        let checker = NSSpellChecker::sharedSpellChecker();
        let mut offered: Vec<String> = Vec::new();
        let tag = self.ivars().tag.get();
        let asks: Vec<Option<Retained<NSString>>> = if languages.is_empty() { vec![None] } else { languages.iter().map(|code| Some(NSString::from_str(code))).collect() };
        for language in asks {
            let guesses = checker.guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &string, language.as_deref(), tag);
            for guess in guesses.iter().flat_map(|list| list.iter()) {
                let guess = guess.to_string();
                if offered.len() < 8 && !offered.contains(&guess) {
                    offered.push(guess);
                }
            }
        }
        let mtm = self.mtm();
        let item = |title: &str, action: Option<Sel>| {
            let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, objc2_foundation::ns_string!("")) };
            if action.is_some() {
                unsafe { item.setTarget(Some(target)) };
            }
            item
        };
        let mut at = 0;
        let mut insert = |entry: &NSMenuItem| {
            menu.insertItem_atIndex(entry, at);
            at += 1;
        };
        if offered.is_empty() {
            let none = item("No suggestions", None);
            none.setEnabled(false);
            insert(&none);
        }
        for guess in &offered {
            let entry = item(guess, Some(replace));
            unsafe { entry.setRepresentedObject(Some(&NSString::from_str(guess))) };
            insert(&entry);
        }
        insert(&NSMenuItem::separatorItem(mtm));
        let add = item(&format!("Add “{word}” to dictionary"), Some(learn));
        unsafe { add.setRepresentedObject(Some(&NSString::from_str(&word))) };
        insert(&add);
        insert(&NSMenuItem::separatorItem(mtm));
    }

    /// The chosen suggestion replaces the misspelling (one undo step).
    pub fn replace(&self, word: &NSString) {
        let (Some(text), Some(range)) = (self.text(), self.ivars().clicked.borrow_mut().take()) else { return };
        if range.location + range.length > text.string().length() {
            return;
        }
        let _: () = unsafe { msg_send![&*text, insertText: word, replacementRange: range] };
    }

    /// Teach macOS the word (every app that checks spelling knows it then).
    pub fn learn(&self, word: &NSString) {
        NSSpellChecker::sharedSpellChecker().learnWord(word);
        settings_changed();
    }
}

/// Every misspelling macOS finds in `string`, as UTF-16 ranges.
fn misspelled(string: &NSString, language: Option<&NSString>, tag: isize) -> Vec<Range<usize>> {
    let checker = NSSpellChecker::sharedSpellChecker();
    let length = string.length();
    let mut out = Vec::new();
    let mut at = 0;
    while at < length && out.len() < 20_000 {
        let found = unsafe {
            checker.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(string, at as isize, language, false, tag, std::ptr::null_mut())
        };
        if found.location == objc2_foundation::NSNotFound as usize || found.length == 0 || found.location < at {
            break;
        }
        out.push(found.location..found.location + found.length);
        at = found.location + found.length;
    }
    out
}

/// GTK's error underline: a small wave under the word.
fn wave(from: f64, to: f64, y: f64) {
    let path = NSBezierPath::bezierPath();
    path.setLineWidth(1.1);
    let (amplitude, half) = (1.2, 2.0);
    path.moveToPoint(NSPoint::new(from, y));
    let mut x = from;
    let mut up = true;
    while x < to {
        let next = (x + half).min(to);
        let peak = if up { y - amplitude } else { y + amplitude };
        path.curveToPoint_controlPoint1_controlPoint2(NSPoint::new(next, y), NSPoint::new(x + (next - x) / 2.0, peak), NSPoint::new(x + (next - x) / 2.0, peak));
        x = next;
        up = !up;
    }
    path.stroke();
}
