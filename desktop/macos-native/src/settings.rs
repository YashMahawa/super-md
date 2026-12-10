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
    pub accent: Retained<NSPopUpButton>,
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
        let (width, height) = (440.0, 170.0);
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

        let rows: [(&str, f64); 2] = [("Theme", height - 86.0), ("Theme colour", height - 126.0)];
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
        content.addSubview(&scheme as &NSView);
        content.addSubview(&accent as &NSView);
        Self { window, scheme, accent }
    }

    /// Show the saved choices.
    pub fn show(&self, value: &Value) {
        let chosen = crate::theme::chosen_scheme(value);
        let scheme = crate::theme::SCHEMES.iter().position(|(id, _)| *id == chosen).unwrap_or(0);
        self.scheme.selectItemAtIndex(scheme as isize);
        let accent = crate::theme::accent(value);
        match crate::theme::ACCENTS.iter().position(|(id, _)| *id == accent) {
            Some(index) => self.accent.selectItemAtIndex(index as isize),
            // A custom seed or theme from another Reze: nothing listed is chosen.
            None => self.accent.selectItemAtIndex(-1),
        }
        self.window.makeKeyAndOrderFront(None);
    }
}
