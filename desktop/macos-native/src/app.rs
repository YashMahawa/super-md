//! The application, its window and menus.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSMenu, NSMenuItem, NSModalResponseOK, NSOpenPanel, NSScrollView,
    NSSegmentSwitchTracking, NSSegmentedControl, NSTextDelegate, NSTextView, NSTextViewDelegate,
    NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use crate::style;
use objc2_app_kit::NSAppearanceCustomization;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live = 0,
    Source = 1,
    Read = 2,
}

#[derive(Default)]
pub struct State {
    window: OnceCell<Retained<NSWindow>>,
    text: OnceCell<Retained<NSTextView>>,
    modes: OnceCell<Retained<NSSegmentedControl>>,
    path: RefCell<Option<PathBuf>>,
    source: RefCell<String>,
    mode: Cell<u8>,
    applying: Cell<bool>,
    dirty: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeAppDelegate"]
    #[ivars = State]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            self.build();
            let mut args = std::env::args_os().skip(1);
            let mut path = None;
            while let Some(arg) = args.next() {
                if arg == "--mode" {
                    let mode = match args.next().and_then(|m| m.into_string().ok()).as_deref() {
                        Some("live") => Mode::Live,
                        Some("source") => Mode::Source,
                        _ => Mode::Read,
                    };
                    self.set_mode(mode as u8);
                } else if path.is_none() {
                    path = Some(PathBuf::from(arg));
                }
            }
            match path {
                Some(path) => self.open_path(path),
                None => self.show_welcome(),
            }
            // For the real-machine probe: how long until the note is on screen.
            if let Some(start) = START.get() {
                eprintln!("reze-probe shown-ms={}", start.elapsed().as_millis());
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn terminate_after_last_window(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Delegate {}
    unsafe impl NSTextDelegate for Delegate {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            if self.ivars().applying.get() {
                return;
            }
            let Some(text) = self.ivars().text.get() else { return };
            *self.ivars().source.borrow_mut() = text.string().to_string();
            self.ivars().dirty.set(true);
            self.update_title();
            if self.mode() == Mode::Live {
                self.restyle_live();
            }
        }
    }
    unsafe impl NSTextViewDelegate for Delegate {}

    impl Delegate {
        #[unsafe(method(modeChanged:))]
        fn mode_changed(&self, sender: &NSSegmentedControl) {
            self.set_mode(sender.selectedSegment() as u8);
        }

        #[unsafe(method(showLive:))]
        fn show_live(&self, _sender: Option<&AnyObject>) {
            self.set_mode(Mode::Live as u8);
        }

        #[unsafe(method(showSource:))]
        fn show_source(&self, _sender: Option<&AnyObject>) {
            self.set_mode(Mode::Source as u8);
        }

        #[unsafe(method(showRead:))]
        fn show_read(&self, _sender: Option<&AnyObject>) {
            self.set_mode(Mode::Read as u8);
        }

        #[unsafe(method(openDocument:))]
        fn open_document(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            let panel = NSOpenPanel::openPanel(mtm);
            if panel.runModal() == NSModalResponseOK {
                if let Some(url) = panel.URL() {
                    if let Some(path) = url.path() {
                        self.open_path(PathBuf::from(path.to_string()));
                    }
                }
            }
        }

        #[unsafe(method(saveDocument:))]
        fn save_document(&self, _sender: Option<&AnyObject>) {
            let Some(path) = self.ivars().path.borrow().clone() else { return };
            let text = self.ivars().source.borrow().clone();
            match std::fs::write(&path, text) {
                Ok(()) => {
                    self.ivars().dirty.set(false);
                    self.update_title();
                }
                Err(error) => eprintln!("Could not save {}: {error}", path.display()),
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(State::default());
        unsafe { msg_send![super(this), init] }
    }

    fn mode(&self) -> Mode {
        match self.ivars().mode.get() {
            0 => Mode::Live,
            1 => Mode::Source,
            _ => Mode::Read,
        }
    }

    fn build(&self) {
        let mtm = self.mtm();
        let frame = NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(1100.0, 760.0));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.setMinSize(NSSize::new(480.0, 320.0));

        let content = window.contentView().expect("content view");
        let bounds = content.bounds();
        let bar = 44.0;

        let labels = NSArray::from_retained_slice(&[
            NSString::from_str("Live"),
            NSString::from_str("Source"),
            NSString::from_str("Read"),
        ]);
        let modes = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &labels,
                NSSegmentSwitchTracking::SelectOne,
                Some(self),
                Some(sel!(modeChanged:)),
                mtm,
            )
        };
        modes.setFrame(NSRect::new(NSPoint::new(16.0, bounds.size.height - bar + 8.0), NSSize::new(240.0, 28.0)));
        modes.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        modes.setSelectedSegment(Mode::Read as isize);
        content.addSubview(&modes);

        let scroll: Retained<NSScrollView> = NSTextView::scrollableTextView(mtm);
        scroll.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(bounds.size.width, bounds.size.height - bar)));
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        let text: Retained<NSTextView> = scroll
            .documentView()
            .expect("document view")
            .downcast::<NSTextView>()
            .expect("text view");
        text.setTextContainerInset(NSSize::new(48.0, 28.0));
        text.setRichText(true);
        text.setAllowsUndo(true);
        text.setUsesFindBar(true);
        text.setIncrementalSearchingEnabled(true);
        text.setDelegate(Some(ProtocolObject::from_ref(self)));
        content.addSubview(&scroll as &NSView);

        let _ = self.ivars().window.set(window.clone());
        let _ = self.ivars().text.set(text);
        let _ = self.ivars().modes.set(modes);
        self.ivars().mode.set(Mode::Read as u8);
        self.build_menu(mtm);
        window.makeKeyAndOrderFront(None);
        let app = NSApplication::sharedApplication(mtm);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }

    fn build_menu(&self, mtm: MainThreadMarker) {
        let bar = NSMenu::new(mtm);
        let item = |title: &str, action: Option<Sel>, key: &str| unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                action,
                &NSString::from_str(key),
            )
        };
        let submenu = |title: &str, items: Vec<Retained<NSMenuItem>>| {
            let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
            for entry in items {
                menu.addItem(&entry);
            }
            let holder = item(title, None, "");
            holder.setSubmenu(Some(&menu));
            bar.addItem(&holder);
        };
        submenu("Reze", vec![item("Quit Reze", Some(sel!(terminate:)), "q")]);
        submenu("File", vec![item("Open…", Some(sel!(openDocument:)), "o"), item("Save", Some(sel!(saveDocument:)), "s")]);
        submenu(
            "Edit",
            vec![
                item("Undo", Some(sel!(undo:)), "z"),
                item("Redo", Some(sel!(redo:)), "Z"),
                item("Cut", Some(sel!(cut:)), "x"),
                item("Copy", Some(sel!(copy:)), "c"),
                item("Paste", Some(sel!(paste:)), "v"),
                item("Select All", Some(sel!(selectAll:)), "a"),
                item("Find…", Some(sel!(performTextFinderAction:)), "f"),
            ],
        );
        submenu(
            "View",
            vec![
                item("Live", Some(sel!(showLive:)), "1"),
                item("Source", Some(sel!(showSource:)), "2"),
                item("Read", Some(sel!(showRead:)), "3"),
            ],
        );
        if let Some(find) = bar.itemWithTitle(ns_string!("Edit")).and_then(|edit| edit.submenu()).and_then(|menu| menu.itemWithTitle(ns_string!("Find…"))) {
            find.setTag(1); // NSTextFinderActionShowFindInterface
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
    }

    fn open_path(&self, path: PathBuf) {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("Could not open {}: {error}", path.display());
                return;
            }
        };
        *self.ivars().source.borrow_mut() = text;
        *self.ivars().path.borrow_mut() = Some(path);
        self.ivars().dirty.set(false);
        self.update_title();
        self.show();
    }

    fn show_welcome(&self) {
        *self.ivars().source.borrow_mut() =
            "# Welcome to Reze\n\nOpen a note with **File → Open** (⌘O).\n\nSwitch between *Live*, *Source* and *Read* with ⌘1, ⌘2 and ⌘3.\n".to_owned();
        self.update_title();
        self.show();
    }

    fn update_title(&self) {
        let Some(window) = self.ivars().window.get() else { return };
        let name = self
            .ivars()
            .path
            .borrow()
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Reze".to_owned());
        let edited = if self.ivars().dirty.get() { " — Edited" } else { "" };
        window.setTitle(&NSString::from_str(&format!("{name}{edited}")));
        window.setDocumentEdited(self.ivars().dirty.get());
    }

    fn set_mode(&self, mode: u8) {
        if mode == self.ivars().mode.get() {
            return;
        }
        self.ivars().mode.set(mode);
        if let Some(modes) = self.ivars().modes.get() {
            modes.setSelectedSegment(mode as isize);
        }
        self.show();
    }

    /// Fill the text view for the current mode.
    fn show(&self) {
        let Some(text) = self.ivars().text.get() else { return };
        let source = self.ivars().source.borrow().clone();
        let mode = self.mode();
        let content = match mode {
            Mode::Read => {
                let window = self.ivars().window.get();
                let scale = window.map(|w| w.backingScaleFactor()).unwrap_or(2.0);
                let dark = window
                    .map(|w| w.effectiveAppearance().name().to_string().contains("Dark"))
                    .unwrap_or(false);
                style::read(&source, scale, dark)
            }
            Mode::Source => style::source(&source),
            Mode::Live => style::live(&source),
        };
        self.ivars().applying.set(true);
        if let Some(storage) = unsafe { text.textStorage() } {
            storage.setAttributedString(&content);
        }
        self.ivars().applying.set(false);
        text.setEditable(mode != Mode::Read);
        text.setContinuousSpellCheckingEnabled(mode != Mode::Read);
        text.scrollRangeToVisible(objc2_foundation::NSRange::new(0, 0));
    }

    /// Live restyles in place after an edit, keeping the caret.
    fn restyle_live(&self) {
        let Some(text) = self.ivars().text.get() else { return };
        let selection = text.selectedRange();
        let styled = style::live(&self.ivars().source.borrow());
        self.ivars().applying.set(true);
        if let Some(storage) = unsafe { text.textStorage() } {
            storage.beginEditing();
            storage.setAttributedString(&styled);
            storage.endEditing();
        }
        text.setSelectedRange(selection);
        self.ivars().applying.set(false);
    }
}

static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub fn run() {
    START.get_or_init(std::time::Instant::now);
    let mtm = MainThreadMarker::new().expect("Reze must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
