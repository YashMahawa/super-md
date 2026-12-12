//! The Settings window: the theme (System, Light, Dark, Pure black) and the
//! theme colour (the accents, palettes and Lazy Sunday), as the GTK app's
//! Appearance section offers them, and GTK's Reading choices: the reading
//! font and the reading width. Choices are saved with `crate::theme`.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSAccessibility as _;
use objc2_app_kit::{NSBackingStoreType, NSButton, NSControlStateValueOff, NSControlStateValueOn, NSPopUpButton, NSSlider, NSTextField, NSView, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use serde_json::Value;

pub struct Settings {
    pub window: Retained<NSWindow>,
    pub scheme: Retained<NSPopUpButton>,
    /// The chosen theme colour; hidden, the swatches choose through it.
    pub accent: Retained<NSPopUpButton>,
    pub swatches: Retained<crate::swatches::Swatches>,
    /// Reading: the font, the width and its percentage.
    pub font: Retained<NSPopUpButton>,
    pub width: Retained<NSSlider>,
    pub width_label: Retained<NSTextField>,
    reading: Retained<Reading>,
    /// Reading › Load web previews (YouTube thumbnails).
    pub web_previews: Retained<NSButton>,
}

pub struct ReadingState {
    changed: Box<dyn Fn()>,
    font: std::cell::OnceCell<Retained<NSPopUpButton>>,
    width: std::cell::OnceCell<Retained<NSSlider>>,
    label: std::cell::OnceCell<Retained<NSTextField>>,
}

define_class!(
    /// Saves the Reading choices as they are made.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeReadingSettings"]
    #[ivars = ReadingState]
    pub struct Reading;

    unsafe impl NSObjectProtocol for Reading {}

    impl Reading {
        #[unsafe(method(fontChosen:))]
        fn font_chosen(&self, sender: &NSPopUpButton) {
            // The first item is the default (Manrope).
            let name = if sender.indexOfSelectedItem() <= 0 { String::new() } else { sender.titleOfSelectedItem().map(|t| t.to_string()).unwrap_or_default() };
            let _ = crate::theme::save("readingFont", Value::String(name));
            (self.ivars().changed)();
        }

        #[unsafe(method(widthChanged:))]
        fn width_changed(&self, sender: &NSSlider) {
            let percent = sender.doubleValue().round();
            if let Some(label) = self.ivars().label.get() {
                label.setStringValue(&NSString::from_str(&format!("{percent:.0}%")));
            }
            sender.setAccessibilityValueDescription(Some(&NSString::from_str(&format!("{percent:.0} percent"))));
            let _ = crate::theme::save("readingWidth", serde_json::json!(percent));
            (self.ivars().changed)();
        }
    }
);

/// The families offered: the default first, then the Mac's own, sorted.
fn families() -> Vec<String> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let mut names: Vec<String> =
        objc2_app_kit::NSFontManager::sharedFontManager(mtm).availableFontFamilies().iter().map(|name| name.to_string()).filter(|name| !name.starts_with('.')).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

fn popup(
    mtm: MainThreadMarker,
    frame: NSRect,
    titles: &[&str],
    target: &AnyObject,
    action: Sel,
) -> Retained<NSPopUpButton> {
    let button = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
    for title in titles {
        button.addItemWithTitle(&NSString::from_str(title));
    }
    unsafe {
        button.setTarget(Some(target));
        button.setAction(Some(action));
    }
    button
}

impl Settings {
    pub fn new(mtm: MainThreadMarker, target: &AnyObject, scheme_action: Sel, accent_action: Sel, reading_changed: impl Fn() + 'static) -> Self {
        let (width, height) = (crate::swatches::Swatches::width() + 48.0, 236.0 + 168.0 + 70.0);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(260.0, 360.0), NSSize::new(width, height)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("Settings"));
        let content = window.contentView().expect("content view");

        let heading = NSTextField::labelWithString(&NSString::from_str("Appearance"), mtm);
        heading.setFont(Some(&objc2_app_kit::NSFont::boldSystemFontOfSize(15.0)));
        heading.setFrame(NSRect::new(NSPoint::new(24.0, height - 44.0), NSSize::new(300.0, 22.0)));
        content.addSubview(&heading as &NSView);

        let rows: [(&str, f64); 2] = [("Theme", height - 86.0), ("Theme colour", height - 128.0)];
        for (title, y) in rows {
            let label = NSTextField::labelWithString(&NSString::from_str(title), mtm);
            label.setFrame(NSRect::new(NSPoint::new(24.0, y + 3.0), NSSize::new(140.0, 20.0)));
            content.addSubview(&label as &NSView);
        }
        let names = |list: &[(&str, &'static str)]| list.iter().map(|(_, name)| *name).collect::<Vec<_>>();
        let scheme = popup(
            mtm,
            NSRect::new(NSPoint::new(176.0, height - 88.0), NSSize::new(240.0, 26.0)),
            &names(&crate::theme::SCHEMES),
            target,
            scheme_action,
        );
        let accent = popup(
            mtm,
            NSRect::new(NSPoint::new(176.0, height - 128.0), NSSize::new(240.0, 26.0)),
            &names(&crate::theme::ACCENTS),
            target,
            accent_action,
        );
        accent.setHidden(true);
        scheme.setAccessibilityLabel(Some(&NSString::from_str("Theme")));
        content.addSubview(&scheme as &NSView);
        content.addSubview(&accent as &NSView);
        // GTK's row of swatches, with its caption under it.
        let caption = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        caption.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        caption.setFrame(NSRect::new(NSPoint::new(24.0, height - 214.0), NSSize::new(width - 48.0, 20.0)));
        let swatches = crate::swatches::Swatches::new(mtm, NSPoint::new(23.0, height - 186.0), &accent, target, &caption);
        content.addSubview(&swatches as &NSView);
        content.addSubview(&caption as &NSView);

        // Reading, as GTK's: the font and the width (its note under it).
        let reading: Retained<Reading> = {
            let made = Reading::alloc(mtm).set_ivars(ReadingState { changed: Box::new(reading_changed), font: Default::default(), width: Default::default(), label: Default::default() });
            unsafe { msg_send![super(made), init] }
        };
        let heading = NSTextField::labelWithString(&NSString::from_str("Reading"), mtm);
        heading.setFont(Some(&objc2_app_kit::NSFont::boldSystemFontOfSize(15.0)));
        heading.setFrame(NSRect::new(NSPoint::new(24.0, 206.0), NSSize::new(300.0, 22.0)));
        content.addSubview(&heading as &NSView);
        for (title, y) in [("Reading font", 168.0), ("Reading width", 128.0)] {
            let label = NSTextField::labelWithString(&NSString::from_str(title), mtm);
            label.setFrame(NSRect::new(NSPoint::new(24.0, y + 3.0), NSSize::new(140.0, 20.0)));
            content.addSubview(&label as &NSView);
        }
        let mut titles = vec!["Manrope (default)".to_owned()];
        titles.extend(families().into_iter().filter(|name| name != "Manrope"));
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let reading_target: &AnyObject = &reading;
        let font = popup(mtm, NSRect::new(NSPoint::new(176.0, 166.0), NSSize::new(240.0, 26.0)), &titles, reading_target, sel!(fontChosen:));
        font.setAccessibilityLabel(Some(&NSString::from_str("Reading font")));
        content.addSubview(&font as &NSView);
        let range = crate::reading::WIDTH_RANGE;
        let slider = unsafe { NSSlider::sliderWithValue_minValue_maxValue_target_action(crate::reading::DEFAULT_WIDTH, range.0, range.1, Some(reading_target), Some(sel!(widthChanged:)), mtm) };
        slider.setFrame(NSRect::new(NSPoint::new(176.0, 128.0), NSSize::new(180.0, 24.0)));
        slider.setContinuous(true);
        slider.setAccessibilityLabel(Some(&NSString::from_str("Reading width")));
        slider.setAccessibilityHelp(Some(&NSString::from_str("The page's share of the window, 50 to 150 percent.")));
        content.addSubview(&slider as &NSView);
        let width_label = NSTextField::labelWithString(&NSString::from_str("90%"), mtm);
        width_label.setFrame(NSRect::new(NSPoint::new(366.0, 131.0), NSSize::new(60.0, 20.0)));
        content.addSubview(&width_label as &NSView);
        let note = NSTextField::labelWithString(&NSString::from_str("Adapts to this window and fullscreen, without a fixed pixel limit."), mtm);
        note.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        note.setFrame(NSRect::new(NSPoint::new(24.0, 94.0), NSSize::new(width - 48.0, 20.0)));
        content.addSubview(&note as &NSView);
        // The one remote request a note can make; the delegate saves it.
        let web_previews = unsafe {
            NSButton::checkboxWithTitle_target_action(&NSString::from_str("Load web previews (YouTube thumbnails)"), Some(target), Some(sel!(webPreviewsChosen:)), mtm)
        };
        web_previews.setFrame(NSRect::new(NSPoint::new(22.0, 56.0), NSSize::new(width - 44.0, 22.0)));
        web_previews.setAccessibilityHelp(Some(&NSString::from_str("YouTube cards download their thumbnails from YouTube when shown.")));
        content.addSubview(&web_previews as &NSView);
        let previews_note = NSTextField::wrappingLabelWithString(
            &NSString::from_str("YouTube cards download their thumbnails from YouTube when shown. Off, they show a placeholder and nothing is fetched."),
            mtm,
        );
        previews_note.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        previews_note.setFont(Some(&objc2_app_kit::NSFont::systemFontOfSize(11.0)));
        previews_note.setFrame(NSRect::new(NSPoint::new(42.0, 18.0), NSSize::new(width - 66.0, 34.0)));
        content.addSubview(&previews_note as &NSView);
        let _ = reading.ivars().font.set(font.clone());
        let _ = reading.ivars().width.set(slider.clone());
        let _ = reading.ivars().label.set(width_label.clone());
        crate::settings_writing::append(&window, mtm, target);
        // Tab and Shift+Tab walk every control, the swatches included.
        window.setAutorecalculatesKeyViewLoop(true);
        Self { window, scheme, accent, swatches, font, width: slider, width_label, reading, web_previews }
    }

    /// Show the saved choices.
    pub fn show(&self, value: &Value, scheme_shown: &str) {
        let chosen = crate::theme::chosen_scheme(value);
        let scheme = crate::theme::SCHEMES.iter().position(|(id, _)| *id == chosen).unwrap_or(0);
        self.scheme.selectItemAtIndex(scheme as isize);
        self.refresh(value, scheme_shown);
        let family = crate::reading::family(value);
        let index = family.and_then(|name| self.font.indexOfItemWithTitle(&NSString::from_str(&name)).try_into().ok().filter(|i: &isize| *i > 0)).unwrap_or(0);
        self.font.selectItemAtIndex(index);
        let percent = crate::reading::width(value);
        self.width.setDoubleValue(percent);
        self.width_label.setStringValue(&NSString::from_str(&format!("{percent:.0}%")));
        self.width.setAccessibilityValueDescription(Some(&NSString::from_str(&format!("{percent:.0} percent"))));
        let _ = &self.reading;
        let previews = if crate::youtube::web_previews() { NSControlStateValueOn } else { NSControlStateValueOff };
        self.web_previews.setState(previews);
        self.window.makeKeyAndOrderFront(None);
    }

    /// Mark the saved theme colour and draw the swatches for `scheme`.
    pub fn refresh(&self, value: &Value, scheme: &str) {
        let accent = crate::theme::accent(value);
        let index = crate::theme::ACCENTS.iter().position(|(id, _)| *id == accent);
        // A custom seed or theme from another Reze: nothing listed is chosen.
        self.accent.selectItemAtIndex(index.map_or(-1, |index| index as isize));
        self.swatches.set_scheme(scheme);
        self.swatches.set_chosen(index);
    }
}
