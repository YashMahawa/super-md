//! Settings › Python, as GTK's page (`python_cell::settings_page`): which
//! Python runs cells (every one found, picked from a list, or any other
//! chosen in a file panel), Reze's own Python installed only when asked,
//! and the chosen Python's packages. The canonical copy is
//! handoff/python-optional-design.md §5.
//!
//! The Settings window gains tabs: its own controls under "General", this
//! page under "Python" (`attach`).

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::NSAccessibility as _;
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSButton, NSColor, NSControlStateValueOn, NSFont, NSModalResponseOK, NSOpenPanel, NSProgressIndicator,
    NSScrollView, NSStandardKeyBindingResponding, NSTabView, NSTabViewItem, NSTextField, NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use crate::python::{self, Interpreter, Progress};

const MARGIN: f64 = 24.0;
/// The Python page's height (the General tab keeps its own layout).
const PAGE_HEIGHT: f64 = 600.0;

define_class!(
    /// The page's content, laid out from the top.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezePythonDocument"]
    struct Document;

    impl Document {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

#[derive(Default)]
pub struct State {
    document: OnceCell<Retained<Document>>,
    /// Every Python found; `None` while looking.
    found: RefCell<Option<Vec<Interpreter>>>,
    /// Set to stop the running install.
    busy: RefCell<Option<Arc<AtomicBool>>>,
    progress: Cell<f64>,
    install_error: RefCell<Option<String>>,
    /// A result shown once the list is drawn again ("Python 3.13 is ready.").
    notice: RefCell<Option<String>>,
    /// The packages of `packages_for`; `None` while listing.
    packages: RefCell<Option<Vec<(String, String)>>>,
    packages_for: RefCell<Option<PathBuf>>,
    pip_busy: Cell<bool>,
    status: RefCell<Option<String>>,
    log: RefCell<String>,
    log_open: Cell<bool>,
    log_view: RefCell<Option<Retained<NSTextView>>>,
    field: RefCell<Option<Retained<NSTextField>>>,
    spec: RefCell<String>,
}

define_class!(
    /// The page: it draws itself and answers its controls.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezePythonPage"]
    #[ivars = State]
    pub struct Page;

    unsafe impl NSObjectProtocol for Page {}

    impl Page {
        #[unsafe(method(choose:))]
        fn choose(&self, sender: &NSButton) {
            let path = self.ivars().found.borrow().as_ref().and_then(|found| found.get(sender.tag() as usize).map(|python| python.path.clone()));
            if let Some(path) = path {
                python::set_chosen(Some(&path));
                self.load_packages();
                self.draw();
            }
        }

        #[unsafe(method(browse:))]
        fn browse(&self, _sender: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setTitle(Some(&NSString::from_str("Choose another Python…")));
            panel.setTreatsFilePackagesAsDirectories(true);
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let Some(path) = panel.URL().and_then(|url| url.path()).map(|path| PathBuf::from(path.to_string())) else { return };
            let page = self.retain();
            crate::cells::spawn(
                move |_| python::probe(&path),
                |_| {},
                move |found| {
                    match found {
                        Some(python) => {
                            python::set_chosen(Some(&python.path));
                            let mut list = page.ivars().found.borrow_mut();
                            let list = list.get_or_insert_with(Vec::new);
                            if !list.iter().any(|known| known.path == python.path) {
                                list.push(python);
                            }
                        }
                        None => *page.ivars().notice.borrow_mut() = Some("That file isn't a working Python.".to_owned()),
                    }
                    page.load_packages();
                    page.draw();
                },
            );
        }

        #[unsafe(method(install:))]
        fn install(&self, _sender: Option<&AnyObject>) {
            let cancel = Arc::new(AtomicBool::new(false));
            *self.ivars().busy.borrow_mut() = Some(cancel.clone());
            *self.ivars().install_error.borrow_mut() = None;
            self.ivars().progress.set(0.0);
            self.draw();
            let (page, done) = (self.retain(), self.retain());
            crate::cells::spawn(
                move |report| python::install_python(&cancel, report),
                move |step| {
                    if let Progress::Download(fraction) = step {
                        page.ivars().progress.set(fraction);
                        page.draw();
                    }
                },
                move |result| {
                    *done.ivars().busy.borrow_mut() = None;
                    match result {
                        Ok(python) => {
                            python::set_chosen(Some(&python));
                            *done.ivars().notice.borrow_mut() = Some("Python 3.13 is ready.".to_owned());
                            done.discover();
                        }
                        Err(reason) => {
                            *done.ivars().install_error.borrow_mut() = Some(format!("Couldn't install Python: {reason}"));
                            done.draw();
                        }
                    }
                },
            );
        }

        #[unsafe(method(cancelInstall:))]
        fn cancel_install(&self, _sender: Option<&AnyObject>) {
            if let Some(cancel) = self.ivars().busy.borrow().as_ref() {
                cancel.store(true, Ordering::Relaxed);
            }
        }

        #[unsafe(method(removeOwn:))]
        fn remove_own(&self, _sender: Option<&AnyObject>) {
            if python::remove_own().is_ok() && python::chosen().is_some_and(|path| python::is_own(&path)) {
                python::set_chosen(None);
            }
            self.discover();
        }

        #[unsafe(method(makeEnvironment:))]
        fn make_environment(&self, sender: &NSButton) {
            let Some(base) = self.current().map(|python| python.path) else { return };
            sender.setEnabled(false);
            let page = self.retain();
            crate::cells::spawn(
                move |_| python::private_env(&base),
                |_| {},
                move |result| match result {
                    Ok(python) => {
                        python::set_chosen(Some(&python));
                        page.discover();
                    }
                    Err(reason) => {
                        *page.ivars().status.borrow_mut() = Some(reason);
                        page.draw();
                    }
                },
            );
        }

        #[unsafe(method(addPip:))]
        fn add_pip(&self, sender: &NSButton) {
            let Some(path) = self.current().map(|python| python.path) else { return };
            sender.setEnabled(false);
            let page = self.retain();
            crate::cells::spawn(move |_| python::ensure_pip(&path), |_| {}, move |_| page.discover());
        }

        #[unsafe(method(installSpec:))]
        fn install_spec(&self, _sender: Option<&AnyObject>) {
            let spec = self.ivars().field.borrow().as_ref().map(|field| field.stringValue().to_string()).unwrap_or_default();
            *self.ivars().spec.borrow_mut() = spec.clone();
            if python::valid_spec(&spec) {
                self.pip("install", spec.trim().to_owned());
            }
        }

        #[unsafe(method(chip:))]
        fn chip(&self, sender: &NSButton) {
            if let Some(name) = python::POPULAR.get(sender.tag() as usize) {
                self.pip("install", (*name).to_owned());
            }
        }

        #[unsafe(method(update:))]
        fn update(&self, sender: &NSButton) {
            if let Some(name) = self.package(sender.tag()) {
                self.pip("update", name);
            }
        }

        #[unsafe(method(uninstall:))]
        fn uninstall(&self, sender: &NSButton) {
            if let Some(name) = self.package(sender.tag()) {
                self.pip("remove", name);
            }
        }

        #[unsafe(method(toggleLog:))]
        fn toggle_log(&self, _sender: Option<&AnyObject>) {
            self.ivars().log_open.set(!self.ivars().log_open.get());
            self.draw();
        }
    }
);

thread_local! {
    static PAGE: RefCell<Option<(Retained<Page>, Retained<NSTabView>)>> = const { RefCell::new(None) };
}

/// Give the Settings window its tabs: what it holds under "General", the
/// Python page under "Python". Once per window.
pub fn attach(window: &NSWindow) {
    if PAGE.with(|page| page.borrow().is_some()) {
        return;
    }
    let mtm = MainThreadMarker::from(window);
    let Some(content) = window.contentView() else { return };
    let old = content.bounds().size;
    let tabs = NSTabView::initWithFrame(NSTabView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), old));
    let general = NSTabViewItem::new();
    general.setLabel(&NSString::from_str("General"));
    let python = NSTabViewItem::new();
    python.setLabel(&NSString::from_str("Python"));
    tabs.addTabViewItem(&general);
    tabs.addTabViewItem(&python);
    // Grow the window so each tab's content gets the room the window had,
    // and the Python page at least its own height.
    let inner = tabs.contentRect();
    let page_height = old.height.max(PAGE_HEIGHT);
    let size = NSSize::new(old.width + (old.width - inner.size.width), page_height + (old.height - inner.size.height));
    window.setContentSize(size);
    tabs.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), size));
    tabs.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    let holder = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(old.width, page_height)));
    for view in content.subviews().iter() {
        view.removeFromSuperview();
        let mut frame = view.frame();
        frame.origin.y += page_height - old.height;
        view.setFrame(frame);
        holder.addSubview(&view);
    }
    general.setView(Some(&holder));
    content.addSubview(&tabs);
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(old.width, page_height)));
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(false);
    scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    let document: Retained<Document> = unsafe { msg_send![Document::alloc(mtm), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(old.width, page_height))] };
    scroll.setDocumentView(Some(&document));
    python.setView(Some(&scroll));
    let page: Retained<Page> = {
        let made = Page::alloc(mtm).set_ivars(State::default());
        unsafe { msg_send![super(made), init] }
    };
    let _ = page.ivars().document.set(document);
    page.discover();
    PAGE.with(|slot| *slot.borrow_mut() = Some((page, tabs.clone())));
    // For the probe: Settings opens on the Python page.
    if std::env::var_os("REZE_PROBE_SETTINGS").is_some_and(|page| page == "python") {
        show();
    }
}

/// Show the Python tab (Settings › Python from a cell's "Set up Python").
pub fn show() {
    PAGE.with(|slot| {
        if let Some((page, tabs)) = slot.borrow().as_ref() {
            tabs.selectTabViewItemAtIndex(1);
            if page.ivars().found.borrow().is_some() {
                page.discover();
            }
        }
    });
}

/// A label `width` wide at (`x`, `y`), wrapping; returns its height.
fn label(document: &NSView, text: &str, font: &NSFont, color: &NSColor, x: f64, y: f64, width: f64) -> f64 {
    let mtm = MainThreadMarker::from(document);
    let field = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    field.setFont(Some(font));
    field.setTextColor(Some(color));
    field.setSelectable(false);
    field.setPreferredMaxLayoutWidth(width);
    let height = field.fittingSize().height.ceil();
    field.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)));
    document.addSubview(&field);
    height
}

fn button(document: &NSView, title: &str, target: &AnyObject, action: Sel, tag: isize, x: f64, y: f64) -> Retained<NSButton> {
    let mtm = MainThreadMarker::from(document);
    let button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm) };
    button.setTag(tag);
    button.sizeToFit();
    button.setFrameOrigin(NSPoint::new(x, y));
    document.addSubview(&button);
    button
}

impl Page {
    /// Look for every Python (off the main thread) and draw again.
    fn discover(&self) {
        *self.ivars().found.borrow_mut() = None;
        self.draw();
        let folder = crate::cells::folder();
        let page = objc2::Message::retain(self);
        crate::cells::spawn(
            move |_| python::discover(folder.as_deref()),
            |_| {},
            move |found| {
                *page.ivars().found.borrow_mut() = Some(found);
                page.load_packages();
                page.draw();
            },
        );
    }

    /// The interpreter in use: the saved choice, else Reze's own or the
    /// first `python3` found, as cells pick it.
    fn current(&self) -> Option<Interpreter> {
        let found = self.ivars().found.borrow();
        let found = found.as_ref()?;
        let want = python::interpreter()?;
        let resolved = python::resolve(&want).unwrap_or(want);
        let real = std::fs::canonicalize(&resolved).ok();
        found
            .iter()
            .find(|python| python.path == resolved)
            .or_else(|| found.iter().find(|python| real.is_some() && std::fs::canonicalize(&python.path).ok() == real))
            .cloned()
    }

    fn package(&self, tag: isize) -> Option<String> {
        self.ivars().packages.borrow().as_ref()?.get(usize::try_from(tag).ok()?).map(|(name, _)| name.clone())
    }

    /// List the packages of the Python in use.
    fn load_packages(&self) {
        let Some(python) = self.current().filter(|python| !python.managed && python.pip) else {
            *self.ivars().packages_for.borrow_mut() = None;
            return;
        };
        if self.ivars().packages_for.borrow().as_deref() != Some(python.path.as_path()) {
            *self.ivars().packages.borrow_mut() = None;
            *self.ivars().status.borrow_mut() = None;
        }
        *self.ivars().packages_for.borrow_mut() = Some(python.path.clone());
        let page = objc2::Message::retain(self);
        let path = python.path.clone();
        crate::cells::spawn(
            move |_| python::packages(&path),
            |_| {},
            move |list| {
                if page.ivars().packages_for.borrow().as_deref() == Some(python.path.as_path()) {
                    *page.ivars().packages.borrow_mut() = Some(list);
                    page.draw();
                }
            },
        );
    }

    /// Run pip for `spec`, its output under "Show details".
    fn pip(&self, action: &'static str, spec: String) {
        let Some(python) = self.ivars().packages_for.borrow().clone() else { return };
        if self.ivars().pip_busy.replace(true) {
            return;
        }
        let name = python::spec_name(&spec).to_owned();
        *self.ivars().status.borrow_mut() = Some(if action == "remove" { format!("Removing {name}…") } else { format!("Installing {name}…") });
        self.ivars().log.borrow_mut().clear();
        self.draw();
        let (page, done) = (objc2::Message::retain(self), objc2::Message::retain(self));
        crate::cells::spawn(
            move |report| {
                let cancel = AtomicBool::new(false);
                let args: Vec<&str> = match action {
                    "remove" if python::has_uv() => vec!["uninstall", &spec],
                    "remove" => vec!["uninstall", "--yes", &spec],
                    "update" => vec!["install", "--upgrade", &spec],
                    _ => vec!["install", &spec],
                };
                let result = python::pip(&python, &args, &cancel, report);
                let version = python::packages(&python)
                    .into_iter()
                    .find(|(installed, _)| installed.eq_ignore_ascii_case(python::spec_name(&spec)))
                    .map(|(_, version)| version);
                result.map(|()| version)
            },
            move |step| {
                if let Progress::Line(line) = step {
                    let mut log = page.ivars().log.borrow_mut();
                    log.push_str(&line);
                    log.push('\n');
                    if let Some(view) = page.ivars().log_view.borrow().as_ref() {
                        view.setString(&NSString::from_str(&log));
                        unsafe { view.scrollToEndOfDocument(None) };
                    }
                }
            },
            move |result| {
                done.ivars().pip_busy.set(false);
                let message = match (&result, action) {
                    (Ok(_), "remove") => format!("{name} removed."),
                    (Ok(version), _) => format!("{name} {} installed.", version.clone().unwrap_or_default()),
                    (Err(_), "remove") => format!("Couldn't remove {name}."),
                    (Err(_), _) => format!("Couldn't install {name}."),
                };
                *done.ivars().status.borrow_mut() = Some(message);
                done.ivars().log_open.set(result.is_err());
                if result.is_ok() {
                    done.ivars().spec.borrow_mut().clear();
                }
                done.load_packages();
                done.draw();
            },
        );
    }

    /// Lay the page out again from its state.
    fn draw(&self) {
        let Some(document) = self.ivars().document.get() else { return };
        let mtm = MainThreadMarker::from(self);
        // Keep what is typed in the package field.
        if let Some(field) = self.ivars().field.borrow_mut().take() {
            *self.ivars().spec.borrow_mut() = field.stringValue().to_string();
        }
        *self.ivars().log_view.borrow_mut() = None;
        for view in document.subviews().iter() {
            view.removeFromSuperview();
        }
        let target: &AnyObject = self;
        let width = document.frame().size.width - 2.0 * MARGIN - 16.0;
        let (x, mut y) = (MARGIN, 20.0);
        let title = NSFont::boldSystemFontOfSize(15.0);
        let heading = NSFont::boldSystemFontOfSize(13.0);
        let body = NSFont::systemFontOfSize(13.0);
        let small = NSFont::systemFontOfSize(11.5);
        let (text, muted) = (NSColor::labelColor(), NSColor::secondaryLabelColor());
        y += label(document, "Python", &title, &text, x, y, width) + 6.0;
        y += label(document, "Run Python code blocks in your notes. Reze uses a Python you already have, or installs one only if you ask.", &body, &muted, x, y, width) + 18.0;
        y += label(document, "Python to use", &heading, &text, x, y, width) + 10.0;
        let current = self.current();
        let found = self.ivars().found.borrow().clone();
        match &found {
            None => y += label(document, "Looking for Python…", &body, &muted, x, y, width) + 12.0,
            Some(list) if list.is_empty() => {
                y += label(document, "No Python found", &heading, &text, x, y, width) + 4.0;
                y += label(
                    document,
                    "Install Python to run code blocks. It's a one-time 25 MB download, and nothing changes elsewhere on your computer.",
                    &body,
                    &muted,
                    x,
                    y,
                    width,
                ) + 10.0;
                if self.ivars().busy.borrow().is_some() {
                    let percent = (self.ivars().progress.get() * 100.0).round();
                    y += label(document, &format!("Installing Python… {percent:.0}%"), &body, &text, x, y, width) + 6.0;
                    let bar = NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), NSRect::new(NSPoint::new(x, y), NSSize::new(width.min(360.0), 14.0)));
                    bar.setIndeterminate(false);
                    bar.setMaxValue(1.0);
                    bar.setDoubleValue(self.ivars().progress.get());
                    document.addSubview(&bar);
                    y += 22.0;
                    y += button(document, "Cancel", target, sel!(cancelInstall:), 0, x - 6.0, y).frame().size.height + 10.0;
                } else if let Some(error) = self.ivars().install_error.borrow().clone() {
                    y += label(document, &error, &body, &NSColor::systemRedColor(), x, y, width) + 6.0;
                    y += button(document, "Try again", target, sel!(install:), 0, x - 6.0, y).frame().size.height + 10.0;
                } else {
                    let install = button(document, "Install Python", target, sel!(install:), 0, x - 6.0, y);
                    install.setKeyEquivalent(&NSString::from_str("\r"));
                    y += install.frame().size.height + 10.0;
                }
            }
            Some(list) => {
                for (index, python) in list.iter().enumerate() {
                    let (name, detail) = python.label();
                    let radio = unsafe { NSButton::radioButtonWithTitle_target_action(&NSString::from_str(&name), Some(target), Some(sel!(choose:)), mtm) };
                    radio.setTag(index as isize);
                    radio.sizeToFit();
                    radio.setFrameOrigin(NSPoint::new(x, y));
                    if current.as_ref().is_some_and(|current| current.path == python.path) {
                        radio.setState(NSControlStateValueOn);
                    }
                    document.addSubview(&radio);
                    y += radio.frame().size.height + 1.0;
                    y += label(document, &detail, &small, &muted, x + 20.0, y, width - 20.0) + 10.0;
                }
            }
        }
        let browse = button(document, "Choose another Python…", target, sel!(browse:), 0, x - 6.0, y);
        let mut height = browse.frame().size.height;
        if python::own_installed() {
            let at = browse.frame().origin.x + browse.frame().size.width + 4.0;
            height = height.max(button(document, "Remove Reze's Python", target, sel!(removeOwn:), 0, at, y).frame().size.height);
        }
        y += height + 6.0;
        if let Some(notice) = self.ivars().notice.borrow().as_deref() {
            y += label(document, notice, &body, &muted, x, y, width) + 6.0;
        }
        y += 16.0;
        y += label(document, "Packages", &heading, &text, x, y, width) + 10.0;
        y = self.draw_packages(document, current.as_ref(), x, y, width);
        y += 14.0;
        y += label(document, "Local Python is not sandboxed. Only run cells from notes you trust.", &small, &muted, x, y, width) + 20.0;
        let mut frame = document.frame();
        let visible = unsafe { document.superview() }.map_or(0.0, |clip| clip.frame().size.height);
        frame.size.height = y.max(visible);
        document.setFrame(frame);
    }

    /// The Packages part for the Python in use; returns the next `y`.
    fn draw_packages(&self, document: &NSView, current: Option<&Interpreter>, x: f64, mut y: f64, width: f64) -> f64 {
        let mtm = MainThreadMarker::from(self);
        let target: &AnyObject = self;
        let body = NSFont::systemFontOfSize(13.0);
        let heading = NSFont::boldSystemFontOfSize(13.0);
        let small = NSFont::systemFontOfSize(11.5);
        let (text, muted) = (NSColor::labelColor(), NSColor::secondaryLabelColor());
        let Some(python) = current else {
            let found = self.ivars().found.borrow().is_some();
            return y + if found { label(document, python::NOT_SET_UP, &body, &muted, x, y, width) } else { 0.0 };
        };
        if python.managed {
            y += label(document, "Your system manages this Python, so packages can't be added to it here.", &body, &muted, x, y, width) + 6.0;
            let make = button(document, "Make a private environment", target, sel!(makeEnvironment:), 0, x - 6.0, y);
            y += make.frame().size.height;
            if let Some(status) = self.ivars().status.borrow().as_deref() {
                y += 6.0 + label(document, status, &body, &NSColor::systemRedColor(), x, y + 6.0, width);
            }
            return y;
        }
        if !python.pip {
            y += label(document, "This Python has no pip.", &body, &muted, x, y, width) + 6.0;
            return y + button(document, "Add pip", target, sel!(addPip:), 0, x - 6.0, y).frame().size.height;
        }
        // The field and Install.
        let install = button(document, "Install", target, sel!(installSpec:), 0, 0.0, y);
        let install_width = install.frame().size.width;
        install.setFrameOrigin(NSPoint::new(x + width - install_width + 6.0, y));
        let field = NSTextField::textFieldWithString(&NSString::from_str(&self.ivars().spec.borrow()), mtm);
        field.setPlaceholderString(Some(&NSString::from_str("Package name, e.g. pandas")));
        field.setAccessibilityLabel(Some(&NSString::from_str("Package to install")));
        field.setFrame(NSRect::new(NSPoint::new(x, y + 1.0), NSSize::new(width - install_width - 8.0, 24.0)));
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(installSpec:)));
        }
        document.addSubview(&field);
        *self.ivars().field.borrow_mut() = Some(field);
        y += install.frame().size.height.max(26.0) + 12.0;
        y += label(document, "Popular", &small, &muted, x, y, width) + 6.0;
        let packages = self.ivars().packages.borrow().clone();
        let has = |name: &str| packages.as_ref().is_some_and(|list| list.iter().any(|(installed, _)| installed.eq_ignore_ascii_case(name)));
        let mut at = x - 6.0;
        let mut row = 0.0f64;
        for (index, name) in python::POPULAR.iter().enumerate() {
            let installed = has(name);
            let chip = button(document, &if installed { format!("✓ {name}") } else { (*name).to_owned() }, target, sel!(chip:), index as isize, at, y);
            chip.setEnabled(!installed && !self.ivars().pip_busy.get());
            let spoken = if installed { format!("{name}, installed") } else { format!("Install {name}") };
            chip.setAccessibilityLabel(Some(&NSString::from_str(&spoken)));
            at += chip.frame().size.width + 2.0;
            row = row.max(chip.frame().size.height);
        }
        y += row + 8.0;
        if let Some(status) = self.ivars().status.borrow().as_deref() {
            let failed = status.starts_with("Couldn't");
            y += label(document, status, &body, &*if failed { NSColor::systemRedColor() } else { text.clone() }, x, y, width) + 4.0;
            let toggle = button(document, if self.ivars().log_open.get() { "Hide details" } else { "Show details" }, target, sel!(toggleLog:), 0, x - 6.0, y);
            y += toggle.frame().size.height + 4.0;
            if self.ivars().log_open.get() {
                let scroll = NSTextView::scrollableTextView(mtm);
                scroll.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, 130.0)));
                if let Some(view) = scroll.documentView().and_then(|view| view.downcast::<NSTextView>().ok()) {
                    view.setEditable(false);
                    view.setFont(Some(&crate::chrome::mono(11.0, 400.0)));
                    view.setString(&NSString::from_str(&self.ivars().log.borrow()));
                    unsafe { view.scrollToEndOfDocument(None) };
                    *self.ivars().log_view.borrow_mut() = Some(view);
                }
                document.addSubview(&scroll);
                y += 138.0;
            }
        }
        match packages {
            None => y += label(document, "Listing packages…", &body, &muted, x, y, width) + 4.0,
            Some(list) => {
                y += 4.0 + label(document, &format!("Installed ({})", list.len()), &heading, &text, x, y + 4.0, width) + 6.0;
                for (index, (name, version)) in list.iter().enumerate() {
                    let remove = button(document, "Remove", target, sel!(uninstall:), index as isize, 0.0, y);
                    let update = button(document, "Update", target, sel!(update:), index as isize, 0.0, y);
                    let right = x + width + 6.0;
                    remove.setFrameOrigin(NSPoint::new(right - remove.frame().size.width, y));
                    update.setFrameOrigin(NSPoint::new(right - remove.frame().size.width - update.frame().size.width, y));
                    remove.setAccessibilityLabel(Some(&NSString::from_str(&format!("Remove {name}"))));
                    update.setAccessibilityLabel(Some(&NSString::from_str(&format!("Update {name}"))));
                    for control in [&remove, &update] {
                        control.setEnabled(!self.ivars().pip_busy.get());
                    }
                    let words = label(document, name, &heading, &text, x, y + 5.0, (width * 0.45).max(120.0));
                    label(document, version, &body, &muted, x + (width * 0.45).max(120.0) + 8.0, y + 5.0, 120.0);
                    y += remove.frame().size.height.max(words + 8.0) + 2.0;
                }
            }
        }
        y
    }
}

