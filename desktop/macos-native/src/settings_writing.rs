//! Settings › Writing assistance: spell check, grammar check and the
//! spelling dictionary, as GTK's Writing page and Language page offer them.
//! Added under whatever the Settings window already shows.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSAccessibility as _;
use objc2_app_kit::{NSColor, NSFont, NSPopUpButton, NSSwitch, NSTextField, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

/// The section's height.
const HEIGHT: f64 = 250.0;

/// Grow `window` at the bottom and lay the section there; `target`
/// answers `spellToggled:`, `grammarToggled:` and `spellLanguageChosen:`.
pub fn append(window: &NSWindow, mtm: MainThreadMarker, target: &AnyObject) {
    let Some(content) = window.contentView() else { return };
    let mut frame = window.frame();
    frame.size.height += HEIGHT;
    frame.origin.y -= HEIGHT;
    // What is there keeps its place from the top.
    for view in content.subviews().iter() {
        let mut place = view.frame();
        place.origin.y += HEIGHT;
        view.setFrame(place);
    }
    window.setFrame_display(frame, false);
    let width = content.bounds().size.width;
    let label = |text: &str, x: f64, y: f64, w: f64, font: Retained<NSFont>, secondary: bool| {
        let field = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
        field.setFont(Some(&font));
        if secondary {
            field.setTextColor(Some(&NSColor::secondaryLabelColor()));
        }
        field.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(w, if secondary { 34.0 } else { 20.0 })));
        content.addSubview(&field as &NSView);
    };
    label("Writing assistance", 24.0, HEIGHT - 44.0, 300.0, NSFont::boldSystemFontOfSize(15.0), false);
    let (spell, grammar) = crate::spell::settings();
    let rows = [
        ("Spell check", "Offline spelling with macOS’s dictionaries. A note’s lang property (for example lang: de) overrides the dictionary below.", spell, sel!(spellToggled:), HEIGHT - 92.0),
        ("Grammar check", "Repeated words and a/an checks in English.", grammar, sel!(grammarToggled:), HEIGHT - 152.0),
    ];
    for (title, detail, on, action, y) in rows {
        label(title, 24.0, y + 18.0, width - 120.0, NSFont::systemFontOfSize(13.0), false);
        label(detail, 24.0, y - 18.0, width - 120.0, NSFont::systemFontOfSize(11.0), true);
        let switch = NSSwitch::initWithFrame(NSSwitch::alloc(mtm), NSRect::new(NSPoint::new(width - 70.0, y + 12.0), NSSize::new(42.0, 24.0)));
        switch.setState(if on { 1 } else { 0 });
        // VoiceOver names the switch by its row, with the detail as help.
        switch.setAccessibilityLabel(Some(&NSString::from_str(title)));
        switch.setAccessibilityHelp(Some(&NSString::from_str(detail)));
        unsafe {
            switch.setTarget(Some(target));
            switch.setAction(Some(action));
        }
        content.addSubview(&switch as &NSView);
    }
    label("Spell-check dictionary", 24.0, HEIGHT - 205.0, 170.0, NSFont::systemFontOfSize(13.0), false);
    let popup = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::new(NSPoint::new(196.0, HEIGHT - 209.0), NSSize::new(width - 220.0, 26.0)), false);
    popup.setAccessibilityLabel(Some(&NSString::from_str("Spell-check dictionary")));
    popup.addItemWithTitle(&NSString::from_str("Automatic (by language)"));
    let chosen = crate::spell::chosen_language();
    for (index, (code, name)) in crate::spell::languages().into_iter().enumerate() {
        popup.addItemWithTitle(&NSString::from_str(&name));
        if let Some(item) = popup.itemAtIndex(index as isize + 1) {
            unsafe { item.setRepresentedObject(Some(&NSString::from_str(&code))) };
        }
        if chosen.as_deref() == Some(code.as_str()) {
            popup.selectItemAtIndex(index as isize + 1);
        }
    }
    unsafe {
        popup.setTarget(Some(target));
        popup.setAction(Some(sel!(spellLanguageChosen:)));
    }
    content.addSubview(&popup as &NSView);
}
