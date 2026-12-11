//! The Settings window: the theme (System, Light, Dark, Pure black) and the
//! theme colour (the accents, palettes and Lazy Sunday), as the GTK app's
//! Appearance section offers them. Choices are saved with `crate::theme`.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBackingStoreType, NSPopUpButton, NSTextField, NSView, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use serde_json::Value;

pub struct Settings {
    pub window: Retained<NSWindow>,
    pub scheme: Retained<NSPopUpButton>,
    /// The chosen theme colour; hidden, the swatches choose through it.
    pub accent: Retained<NSPopUpButton>,
    pub swatches: Retained<crate::swatches::Swatches>,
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
    pub fn new(mtm: MainThreadMarker, target: &AnyObject, scheme_action: Sel, accent_action: Sel) -> Self {
        let (width, height) = (crate::swatches::Swatches::width() + 48.0, 236.0);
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
        content.addSubview(&scheme as &NSView);
        content.addSubview(&accent as &NSView);
        // GTK's row of swatches, with its caption under it.
        let caption = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        caption.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        caption.setFrame(NSRect::new(NSPoint::new(24.0, height - 214.0), NSSize::new(width - 48.0, 20.0)));
        let swatches = crate::swatches::Swatches::new(mtm, NSPoint::new(23.0, height - 186.0), &accent, target, &caption);
        content.addSubview(&swatches as &NSView);
        content.addSubview(&caption as &NSView);
        crate::settings_writing::append(&window, mtm, target);
        Self { window, scheme, accent, swatches }
    }

    /// Show the saved choices.
    pub fn show(&self, value: &Value, scheme_shown: &str) {
        let chosen = crate::theme::chosen_scheme(value);
        let scheme = crate::theme::SCHEMES.iter().position(|(id, _)| *id == chosen).unwrap_or(0);
        self.scheme.selectItemAtIndex(scheme as isize);
        self.refresh(value, scheme_shown);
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
