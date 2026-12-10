//! The application, its window and menus.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSAutoresizingMaskOptions, NSBackingStoreType, NSMenu, NSMenuItem, NSModalResponseOK,
    NSOpenPanel, NSPopUpButton, NSScrollView, NSSegmentSwitchTracking, NSSegmentedControl, NSTextDelegate,
    NSTextView, NSTextViewDelegate, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSArray, NSDistributedNotificationCenter, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString, NSUserDefaults,
};
use serde_json::{json, Value};

use crate::settings::Settings;
use crate::style;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live = 0,
    Source = 1,
    Read = 2,
}

#[derive(Default)]
pub struct State {
    window: OnceCell<Retained<NSWindow>>,
    scroll: OnceCell<Retained<NSScrollView>>,
    text: OnceCell<Retained<NSTextView>>,
    settings: OnceCell<Settings>,
    /// The saved appearance (`crate::theme`).
    appearance: RefCell<Value>,
    /// The text width Read last laid pictures out for.
    laid_width: Cell<f64>,
    modes: OnceCell<Retained<NSSegmentedControl>>,
    path: RefCell<Option<PathBuf>>,
    source: RefCell<String>,
    mode: Cell<u8>,
    applying: Cell<bool>,
    dirty: Cell<bool>,
    /// How the open note is stored, so Save keeps Markdown or `.smd`.
    container: RefCell<Option<crate::note::Container>>,
    /// The last PDF options, offered again next time.
    pdf: RefCell<serde_json::Value>,
    exporting: Cell<bool>,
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
            let mut settings = false;
            let mut scroll: Option<f64> = None;
            while let Some(arg) = args.next() {
                if arg == "--settings" {
                    settings = true;
                } else if arg == "--scroll-end" {
                    // For the probe: show the end of the note.
                    scroll = Some(1.0);
                } else if arg == "--scroll" {
                    // For the probe: `--scroll 0.5` shows the middle.
                    scroll = args.next().and_then(|f| f.into_string().ok()).and_then(|f| f.parse().ok());
                } else if arg == "--mode" {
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
            if let (Some(fraction), Some(text), Some(view)) = (scroll, self.ivars().text.get(), self.ivars().scroll.get()) {
                // Showing the end lays the whole note out; then the fraction.
                let length = unsafe { text.textStorage() }.map_or(0, |storage| storage.length());
                text.scrollRangeToVisible(objc2_foundation::NSRange::new(length, 0));
                let clip = view.contentView();
                let room = (text.frame().size.height - clip.bounds().size.height).max(0.0);
                clip.scrollToPoint(NSPoint::new(0.0, (fraction.clamp(0.0, 1.0) * room).round()));
                view.reflectScrolledClipView(&clip);
            }
            if settings {
                self.open_settings();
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

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            let live = self.ivars().window.get().is_some_and(|window| window.inLiveResize());
            if !live {
                self.refit();
            }
        }

        #[unsafe(method(windowDidEndLiveResize:))]
        fn window_did_end_live_resize(&self, _notification: &NSNotification) {
            self.refit();
        }
    }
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

        #[unsafe(method(showSettings:))]
        fn show_settings(&self, _sender: Option<&AnyObject>) {
            self.open_settings();
        }

        #[unsafe(method(schemeChosen:))]
        fn scheme_chosen(&self, sender: &NSPopUpButton) {
            let index = sender.indexOfSelectedItem();
            if let Some((id, _)) = usize::try_from(index).ok().and_then(|index| crate::theme::SCHEMES.get(index)) {
                self.choose("scheme", json!(id));
            }
        }

        #[unsafe(method(accentChosen:))]
        fn accent_chosen(&self, sender: &NSPopUpButton) {
            let index = sender.indexOfSelectedItem();
            if let Some((id, _)) = usize::try_from(index).ok().and_then(|index| crate::theme::ACCENTS.get(index)) {
                self.choose("accent", json!(id));
            }
        }

        /// macOS switched between light and dark.
        #[unsafe(method(systemAppearanceChanged:))]
        fn system_appearance_changed(&self, _notification: &NSNotification) {
            if crate::theme::chosen_scheme(&self.ivars().appearance.borrow()) == "system" {
                self.apply_appearance();
            }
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
            self.save();
        }

        #[unsafe(method(exportPDF:))]
        fn export_pdf(&self, _sender: Option<&AnyObject>) {
            let Some(options) = self.ask_pdf_options() else { return };
            self.export(crate::export::Format::Pdf { options });
        }

        #[unsafe(method(exportObsidian:))]
        fn export_obsidian(&self, _sender: Option<&AnyObject>) {
            self.export(crate::export::Format::Obsidian);
        }

        #[unsafe(method(exportPortable:))]
        fn export_portable(&self, _sender: Option<&AnyObject>) {
            self.export(crate::export::Format::Portable);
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
        // Tables and code blocks are TextKit 1 text blocks: asking for the
        // layout manager settles the view on TextKit 1 before any arrive.
        let _ = unsafe { text.layoutManager() };
        content.addSubview(&scroll as &NSView);

        let _ = self.ivars().window.set(window.clone());
        let _ = self.ivars().scroll.set(scroll);
        let _ = self.ivars().text.set(text);
        let _ = self.ivars().modes.set(modes);
        self.ivars().mode.set(Mode::Read as u8);
        *self.ivars().appearance.borrow_mut() = crate::theme::load();
        self.apply_colors();
        self.build_menu(mtm);
        let observer: &AnyObject = self;
        unsafe {
            NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(
                observer,
                sel!(systemAppearanceChanged:),
                Some(ns_string!("AppleInterfaceThemeChangedNotification")),
                None,
            );
        }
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
        submenu("Reze", vec![item("Settings…", Some(sel!(showSettings:)), ","), item("Quit Reze", Some(sel!(terminate:)), "q")]);
        submenu(
            "File",
            vec![
                item("Open…", Some(sel!(openDocument:)), "o"),
                item("Save", Some(sel!(saveDocument:)), "s"),
                NSMenuItem::separatorItem(mtm),
                item("Export PDF…", Some(sel!(exportPDF:)), "e"),
                item("Export Obsidian ZIP…", Some(sel!(exportObsidian:)), ""),
                item("Export Reze…", Some(sel!(exportPortable:)), ""),
            ],
        );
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
        let (text, container) = match crate::note::open(&path) {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("Could not open {}: {error}", path.display());
                alert(self.mtm(), &format!("Could not open {}", path.display()), &error.to_string());
                return;
            }
        };
        *self.ivars().container.borrow_mut() = Some(container);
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

    fn open_settings(&self) {
        let settings = self.ivars().settings.get_or_init(|| {
            let target: &AnyObject = self;
            Settings::new(self.mtm(), target, sel!(schemeChosen:), sel!(accentChosen:))
        });
        settings.show(&self.ivars().appearance.borrow());
    }

    /// Save one appearance choice and repaint with it.
    fn choose(&self, key: &str, value: Value) {
        match crate::theme::save(key, value.clone()) {
            Ok(saved) => *self.ivars().appearance.borrow_mut() = saved,
            Err(error) => {
                eprintln!("Could not save appearance: {error}");
                self.ivars().appearance.borrow_mut()[key] = value;
            }
        }
        self.apply_appearance();
    }

    /// Whether macOS itself is dark.
    fn system_dark() -> bool {
        NSUserDefaults::standardUserDefaults()
            .stringForKey(ns_string!("AppleInterfaceStyle"))
            .is_some_and(|style| style.to_string().eq_ignore_ascii_case("dark"))
    }

    /// The scheme to paint (light, dark or black) and its colours.
    fn ink(&self) -> (&'static str, style::Ink) {
        let value = self.ivars().appearance.borrow();
        let scheme = crate::theme::scheme(&value, Self::system_dark());
        (scheme, style::Ink::new(&value, scheme))
    }

    /// Window chrome in the scheme: AppKit's own light or dark look (or the
    /// system's), and the page and its frame in the palette's colours.
    fn apply_colors(&self) {
        let (scheme, ink) = self.ink();
        let chosen = crate::theme::chosen_scheme(&self.ivars().appearance.borrow()).to_owned();
        let app = NSApplication::sharedApplication(self.mtm());
        let appearance = match (chosen.as_str(), scheme) {
            ("system", _) => None,
            (_, "light") => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }),
            _ => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }),
        };
        app.setAppearance(appearance.as_deref());
        if let Some(window) = self.ivars().window.get() {
            window.setBackgroundColor(Some(&ink.frame));
        }
        if let Some(scroll) = self.ivars().scroll.get() {
            scroll.setBackgroundColor(&ink.paper);
        }
        if let Some(text) = self.ivars().text.get() {
            text.setBackgroundColor(&ink.paper);
            text.setDrawsBackground(true);
            text.setInsertionPointColor(Some(&ink.text));
        }
    }

    fn apply_appearance(&self) {
        self.apply_colors();
        self.render(true);
    }

    /// The width text takes in the view.
    fn text_width(&self) -> f64 {
        let Some(text) = self.ivars().text.get() else { return 600.0 };
        match unsafe { text.textContainer() } {
            Some(container) => container.size().width - 2.0 * container.lineFragmentPadding(),
            None => text.bounds().size.width - 2.0 * text.textContainerInset().width,
        }
    }

    /// After a resize: pictures are fitted to the text width, so Read lays
    /// a note with pictures out again when that width changed.
    fn refit(&self) {
        if self.mode() != Mode::Read || !self.ivars().source.borrow().contains("![") {
            return;
        }
        if (self.text_width() - self.ivars().laid_width.get()).abs() >= 1.0 {
            self.render(true);
        }
    }

    /// Fill the text view for the current mode, from the top.
    fn show(&self) {
        self.render(false);
    }

    /// Fill the text view for the current mode; `keep` holds the scroll
    /// position (a repaint), else the note shows from the top.
    fn render(&self, keep: bool) {
        let Some(text) = self.ivars().text.get() else { return };
        let source = self.ivars().source.borrow().clone();
        let mode = self.mode();
        let (_, ink) = self.ink();
        let content = match mode {
            Mode::Read => {
                let window = self.ivars().window.get();
                let scale = window.map(|w| w.backingScaleFactor()).unwrap_or(2.0);
                let path = self.ivars().path.borrow().clone();
                let width = self.text_width();
                self.ivars().laid_width.set(width);
                let page = style::Page { scale, ink: &ink, folder: path.as_deref().and_then(|path| path.parent()), width };
                style::read(&source, &page)
            }
            Mode::Source => style::source(&source, &ink),
            Mode::Live => style::live(&source, &ink),
        };
        let scroll = self.ivars().scroll.get();
        let origin = scroll.map(|scroll| scroll.contentView().bounds().origin);
        let selection = text.selectedRange();
        self.ivars().applying.set(true);
        if let Some(storage) = unsafe { text.textStorage() } {
            storage.setAttributedString(&content);
        }
        self.ivars().applying.set(false);
        text.setEditable(mode != Mode::Read);
        text.setContinuousSpellCheckingEnabled(mode != Mode::Read);
        match (keep, scroll, origin) {
            (true, Some(scroll), Some(origin)) => {
                if selection.end() <= content.length() {
                    text.setSelectedRange(selection);
                }
                let clip = scroll.contentView();
                clip.scrollToPoint(origin);
                scroll.reflectScrolledClipView(&clip);
            }
            (false, Some(scroll), _) => {
                // The very top, inset included (showing character 0 alone
                // can leave the top inset scrolled away).
                let clip = scroll.contentView();
                clip.scrollToPoint(NSPoint::new(0.0, 0.0));
                scroll.reflectScrolledClipView(&clip);
            }
            _ => text.scrollRangeToVisible(objc2_foundation::NSRange::new(0, 0)),
        }
    }

    /// Live restyles in place after an edit, keeping the caret.
    fn restyle_live(&self) {
        let Some(text) = self.ivars().text.get() else { return };
        let selection = text.selectedRange();
        let (_, ink) = self.ink();
        let styled = style::live(&self.ivars().source.borrow(), &ink);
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

impl Delegate {
    /// Save in the note's own format; returns whether the file is now current.
    fn save(&self) -> bool {
        let Some(path) = self.ivars().path.borrow().clone() else { return false };
        let text = self.ivars().source.borrow().clone();
        let mut container = self.ivars().container.borrow_mut();
        let container = container.get_or_insert(crate::note::Container::Markdown { bom: false });
        match crate::note::save(&path, container, &text) {
            Ok(()) => {
                self.ivars().dirty.set(false);
                self.update_title();
                true
            }
            Err(error) => {
                alert(self.mtm(), &format!("Could not save {}", path.display()), &error.to_string());
                false
            }
        }
    }

    /// Paper, margins, text size, line spacing and page numbers, as GTK's sheet.
    fn ask_pdf_options(&self) -> Option<String> {
        use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSButton, NSPopUpButton, NSTextField};
        let mtm = self.mtm();
        let saved = self.ivars().pdf.borrow().clone();
        let number = |key: &str, default: f64| saved[key].as_f64().unwrap_or(default);
        unsafe {
            let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 170.0)));
            let row = |index: f64, label: &str| {
                let text = NSTextField::labelWithString(&NSString::from_str(label), mtm);
                text.setFrame(NSRect::new(NSPoint::new(0.0, 142.0 - index * 34.0), NSSize::new(130.0, 22.0)));
                view.addSubview(&text);
                NSRect::new(NSPoint::new(140.0, 140.0 - index * 34.0), NSSize::new(170.0, 26.0))
            };
            let paper = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), row(0.0, "Paper"), false);
            let current = saved["pageSize"].as_str().unwrap_or("a4");
            for (index, (code, name)) in crate::export::SIZES.iter().enumerate() {
                paper.addItemWithTitle(&NSString::from_str(name));
                if *code == current {
                    paper.selectItemAtIndex(index as isize);
                }
            }
            view.addSubview(&paper);
            let field = |index: f64, label: &str, value: f64| {
                let field = NSTextField::textFieldWithString(&NSString::from_str(&format!("{value}")), mtm);
                let mut frame = row(index, label);
                frame.size.width = 80.0;
                field.setFrame(frame);
                view.addSubview(&field);
                field
            };
            let margin = field(1.0, "Margins (mm)", number("margin", 14.0));
            let size = field(2.0, "Text size (pt)", number("fontSize", 10.5));
            let spacing = field(3.0, "Line spacing", number("lineHeight", 1.5));
            let numbers = NSButton::checkboxWithTitle_target_action(&NSString::from_str("Page numbers"), None, None, mtm);
            numbers.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 22.0)));
            numbers.setState(if saved["pageNumbers"].as_bool().unwrap_or(true) { 1 } else { 0 });
            view.addSubview(&numbers);

            let alert = NSAlert::new(mtm);
            alert.setMessageText(&NSString::from_str("PDF options"));
            alert.addButtonWithTitle(&NSString::from_str("Export PDF…"));
            alert.addButtonWithTitle(&NSString::from_str("Cancel"));
            alert.setAccessoryView(Some(&view));
            if alert.runModal() != NSAlertFirstButtonReturn {
                return None;
            }
            let read = |field: &NSTextField, low: f64, high: f64, default: f64| {
                field.stringValue().to_string().trim().replace(',', ".").parse::<f64>().ok()
                    .filter(|value| value.is_finite()).map_or(default, |value| value.clamp(low, high))
            };
            let index = paper.indexOfSelectedItem().clamp(0, crate::export::SIZES.len() as isize - 1) as usize;
            let options = serde_json::json!({
                "pageSize": crate::export::SIZES[index].0,
                "margin": read(&margin, 4.0, 60.0, 14.0),
                "fontSize": (read(&size, 5.0, 24.0, 10.5) * 2.0).round() / 2.0,
                "lineHeight": read(&spacing, 0.9, 2.2, 1.5),
                "pageNumbers": numbers.state() == 1,
            });
            *self.ivars().pdf.borrow_mut() = options.clone();
            Some(options.to_string())
        }
    }

    /// Save first, ask where, then run the engine off the main thread.
    fn export(&self, format: crate::export::Format) {
        use objc2_app_kit::NSSavePanel;
        use objc2_foundation::NSURL;
        let mtm = self.mtm();
        if self.ivars().exporting.get() {
            alert(mtm, "An export is already in progress.", "");
            return;
        }
        let Some(source) = self.ivars().path.borrow().clone() else {
            alert(mtm, "Save the note before exporting.", "Open or save a note file first.");
            return;
        };
        if self.ivars().dirty.get() && !self.save() {
            return;
        }
        let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Note".into());
        let output = unsafe {
            let panel = NSSavePanel::savePanel(mtm);
            panel.setNameFieldStringValue(&NSString::from_str(&format!("{stem}.{}", format.extension())));
            if let Some(folder) = source.parent() {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
                panel.setDirectoryURL(Some(&url));
            }
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let Some(path) = panel.URL().and_then(|url| url.path()) else { return };
            PathBuf::from(path.to_string())
        };
        self.ivars().exporting.set(true);
        let this = self.retain();
        let finished = std::sync::Arc::new(std::sync::Mutex::new(None::<Result<(), String>>));
        let slot = finished.clone();
        std::thread::spawn(move || {
            let result = crate::export::run(&source, &output, &format).map_err(|error| format!("{error:#}"));
            *slot.lock().unwrap() = Some(result);
        });
        // Poll from the main run loop; the export reports once it ends.
        let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            let Some(result) = finished.lock().unwrap().take() else { return };
            unsafe { timer.as_ref().invalidate() };
            this.ivars().exporting.set(false);
            match result {
                Ok(()) => alert(this.mtm(), "Export saved.", ""),
                Err(error) => alert(this.mtm(), "The export failed.", &error),
            }
        });
        unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.1, true, &block);
        }
    }
}

fn alert(mtm: MainThreadMarker, message: &str, detail: &str) {
    let alert = objc2_app_kit::NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.runModal();
}

pub fn run() {
    START.get_or_init(std::time::Instant::now);
    let mtm = MainThreadMarker::new().expect("Reze must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
