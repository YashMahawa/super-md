//! The application, its window and menus.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, AnyThread, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSAutoresizingMaskOptions, NSBackingStoreType, NSMenu, NSMenuItem, NSModalResponseOK,
    NSOpenPanel, NSPopUpButton, NSScrollView, NSTextDelegate,
    NSTextView, NSTextViewDelegate, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSArray, NSDistributedNotificationCenter, NSNotification, NSNumber, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString, NSUserDefaults,
};
use serde_json::{json, Value};

use crate::settings::Settings;
use crate::style;

mod pictures;
mod fill;
mod perf;
mod windows;

/// Room for the traffic lights before the header's first button.
const CHROME_INSET: f64 = 84.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live = 0,
    Source = 1,
    Read = 2,
    /// The source beside the reader (`split`).
    Split = 3,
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
    /// The header, tab pills and mode bar (`crate::chrome`).
    chrome: OnceCell<Retained<crate::chrome::ChromeView>>,
    /// Split's reader pane, and the count of edits it is behind.
    split: OnceCell<crate::split::Pane>,
    /// Live's block widgets (formulas, tables, figures).
    widgets: OnceCell<Retained<crate::live_widgets::Widgets>>,
    /// Spelling and grammar underlines over the text (`crate::spell`).
    spell: OnceCell<Retained<crate::spell::Marks>>,
    split_pending: Cell<u64>,
    /// Set while Split moves a pane, so the move is not echoed back.
    split_busy: Cell<bool>,
    /// "Search across notes", made when first asked for.
    search_panel: OnceCell<Retained<crate::search_panel::Panel>>,
    /// The reading zoom in percent (0 until first set: 100).
    zoom: Cell<f64>,
    /// The centre lock is on unless this is set.
    unlocked: Cell<bool>,
    path: RefCell<Option<PathBuf>>,
    source: RefCell<String>,
    mode: Cell<u8>,
    applying: Cell<bool>,
    dirty: Cell<bool>,
    /// How the open note is stored, so Save keeps Markdown or `.smd`.
    container: RefCell<Option<crate::note::Container>>,
    /// The note's file as last read or written, and whether another app
    /// changed it under unsaved edits.
    disk: Cell<Option<crate::note::Disk>>,
    conflict: Cell<bool>,
    /// While the outside-change question is up.
    asking: Cell<bool>,
    /// A drafts write is waiting for the typing to pause.
    drafts_due: Cell<bool>,
    /// The last PDF options, offered again next time.
    pdf: RefCell<serde_json::Value>,
    exporting: Cell<bool>,
    /// Every open note; the one on screen lives in the fields above.
    tabs: RefCell<crate::tabs::Tabs>,
    recent_menu: OnceCell<Retained<NSMenu>>,
    recent: RefCell<Vec<PathBuf>>,
    sidebar: OnceCell<crate::sidebar::Sidebar>,
    sidebar_hidden: Cell<bool>,
    /// Notes Finder asked to open before the window existed.
    pending: RefCell<Vec<PathBuf>>,
    /// Step decks in Read: their places and the presenter.
    steps: crate::steps::Steps,
    /// Pictures pasted or dropped while Untitled, waiting in the new-note
    /// folder's `assets/`: the first save moves them beside the note.
    untitled_assets: RefCell<Vec<PathBuf>>,
    /// Read's and Split's placeholders waiting for pictures (`fill.rs`),
    /// and whether one needs the view rendered again when all have landed.
    read_slots: RefCell<crate::pictures::Slots>,
    split_slots: RefCell<crate::pictures::Slots>,
    read_again: Cell<bool>,
    split_again: Cell<bool>,
    /// The fill timer runs; the drawing thread's count it last saw.
    watching: Cell<bool>,
    landed_seen: Cell<u64>,
    /// For the probe: when pictures were first asked for.
    pictures_asked: Cell<Option<std::time::Instant>>,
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
            self.watch_disk();
            let mut args = std::env::args_os().skip(1);
            let mut paths = Vec::new();
            let mut settings = false;
            let mut scroll: Option<f64> = None;
            let mut deck = None;
            let mut resize: Option<f64> = None;
            let mut clicks: Vec<String> = Vec::new();
            let mut zoom: Option<f64> = None;
            let mut search: Option<String> = None;
            let mut contents = false;
            let mut filter: Option<String> = None;
            let mut heading: Option<usize> = None;
            let mut caret: Option<String> = None;
            let mut details: Option<usize> = None;
            // For the probe: windows and tabs (`windows.rs`), spelling.
            let mut second: Option<String> = None;
            let mut drag: Option<String> = None;
            let mut detach: Option<usize> = None;
            let mut move_tab: Option<usize> = None;
            let mut spell_menu = false;
            let mut find: Option<String> = None;
            let mut images: Option<String> = None;
            let mut perf = false;
            while let Some(arg) = args.next() {
                if arg == "--perf" {
                    // For the probe: time a scripted session (`app/perf.rs`).
                    perf = true;
                } else if arg == "--settings" {
                    settings = true;
                } else if arg == "--new-window" {
                    second = args.next().and_then(|path| path.into_string().ok());
                } else if arg == "--drag-tab" {
                    drag = args.next().and_then(|how| how.into_string().ok());
                } else if arg == "--detach-tab" {
                    detach = args.next().and_then(|n| n.into_string().ok()).and_then(|n| n.parse().ok());
                } else if arg == "--move-tab" {
                    move_tab = args.next().and_then(|n| n.into_string().ok()).and_then(|n| n.parse().ok());
                } else if arg == "--spell-menu" {
                    spell_menu = true;
                } else if arg == "--scroll-end" {
                    // For the probe: show the end of the note.
                    scroll = Some(1.0);
                } else if arg == "--scroll" {
                    // For the probe: `--scroll 0.5` shows the middle.
                    scroll = args.next().and_then(|f| f.into_string().ok()).and_then(|f| f.parse().ok());
                } else if arg == "--resize" {
                    // For the probe: narrow (or widen) the window to this
                    // width once the note shows, as a person dragging it would.
                    resize = args.next().and_then(|w| w.into_string().ok()).and_then(|w| w.parse().ok());
                } else if arg == "--click" {
                    // For the probe: click a chrome control (`probe_click`).
                    clicks.extend(args.next().and_then(|name| name.into_string().ok()));
                } else if arg == "--search" {
                    // For the probe: search across notes for these words.
                    search = args.next().and_then(|words| words.into_string().ok());
                } else if arg == "--contents" {
                    contents = true;
                } else if arg == "--filter" {
                    filter = args.next().and_then(|words| words.into_string().ok());
                } else if arg == "--details" {
                    // For the probe: flip the N-th <details> section.
                    details = args.next().and_then(|n| n.into_string().ok()).and_then(|n| n.parse().ok());
                } else if arg == "--caret" {
                    // For the probe: the caret at the first match of a text.
                    caret = args.next().and_then(|text| text.into_string().ok());
                } else if arg == "--images" {
                    // For the probe: pictures in an Untitled note (`pictures.rs`).
                    images = args.next().and_then(|spec| spec.into_string().ok());
                } else if arg == "--find" {
                    // For the probe: the find bar (`find_bar::probe`).
                    find = args.next().and_then(|text| text.into_string().ok());
                } else if arg == "--heading" {
                    heading = args.next().and_then(|n| n.into_string().ok()).and_then(|n| n.parse().ok());
                } else if arg == "--zoom" {
                    zoom = args.next().and_then(|z| z.into_string().ok()).and_then(|z| z.parse().ok());
                } else if arg == "--deck" {
                    // For the probe: work the first deck (`steps::probe`).
                    deck = args.next().and_then(|script| script.into_string().ok());
                } else if arg == "--mode" {
                    let mode = match args.next().and_then(|m| m.into_string().ok()).as_deref() {
                        Some("live") => Mode::Live,
                        Some("source") => Mode::Source,
                        Some("split") => Mode::Split,
                        _ => Mode::Read,
                    };
                    self.set_mode(mode as u8);
                } else {
                    paths.push(PathBuf::from(arg));
                }
            }
            let pending = std::mem::take(&mut *self.ivars().pending.borrow_mut());
            if paths.is_empty() && pending.is_empty() {
                self.show_welcome();
            }
            for path in paths.into_iter().chain(pending) {
                self.open_path(path);
            }
            if let (Some(width), Some(window)) = (resize, self.ivars().window.get()) {
                let mut frame = window.frame();
                frame.size.width = width;
                window.setFrame_display(frame, true);
                eprintln!("reze-probe resized to {width} (laid out at {:.0})", self.ivars().laid_width.get());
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
            if let Some(zoom) = zoom {
                self.chrome_command(crate::chrome_layout::Command::Zoom(zoom), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)));
            }
            for name in &clicks {
                self.probe_click(name);
            }
            if let Some(sidebar) = self.ivars().sidebar.get() {
                if let Some(filter) = &filter {
                    sidebar.set_filter(filter);
                }
                if contents {
                    sidebar.show_contents(true);
                }
            }
            if let Some(heading) = heading {
                self.show_heading(heading);
            }
            if let Some(section) = details {
                self.ivars().steps.details.borrow_mut().insert(section);
                self.render(true);
            }
            if let (Some(found), Some(text)) = (caret.as_deref(), self.ivars().text.get()) {
                let source = self.ivars().source.borrow().clone();
                if let Some(at) = source.find(found) {
                    let at = source[..at].encode_utf16().count();
                    text.setSelectedRange(objc2_foundation::NSRange::new(at, 0));
                    text.scrollRangeToVisible(objc2_foundation::NSRange::new(at, 0));
                }
            }
            if let (Some(script), Some(scroll), Some(text)) = (find.as_deref(), self.ivars().scroll.get(), self.ivars().text.get()) {
                crate::find_bar::probe(scroll, text, || self.ink().1, script);
            }
            if let Some(words) = &search {
                self.open_search_for(Some(words));
            }
            if let Some(spec) = &images {
                self.probe_images(spec);
            }
            if let Some(script) = deck {
                crate::steps::probe(self, &script);
            }
            if settings {
                self.open_settings();
            }
            self.restore_drafts();
            self.probe_windows_and_spelling(second, drag, detach, move_tab, spell_menu);
            // For the real-machine probe: how long until the note is on screen.
            if let Some(start) = START.get() {
                eprintln!("reze-probe shown-ms={}", start.elapsed().as_millis());
            }
            if perf {
                self.probe_perf();
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<objc2_foundation::NSURL>) {
            let paths: Vec<PathBuf> = urls.iter().filter_map(|url| url.path()).map(|p| PathBuf::from(p.to_string())).collect();
            if self.ivars().window.get().is_none() {
                self.ivars().pending.borrow_mut().extend(paths);
            } else {
                let front = self.front();
                for path in paths {
                    front.open_path(path);
                }
            }
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> objc2_app_kit::NSApplicationTerminateReply {
            // Every window's unsaved tabs are asked about.
            let all = windows::all();
            if !all.iter().all(|window| window.confirm_unsaved()) {
                return objc2_app_kit::NSApplicationTerminateReply::TerminateCancel;
            }
            // A clean quit: everything was saved or let go; the tabs stay.
            for window in &all {
                window.let_go();
            }
            windows::write_session();
            objc2_app_kit::NSApplicationTerminateReply::TerminateNow
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn terminate_after_last_window(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _window: &NSWindow) -> bool {
            let close = self.confirm_unsaved();
            if close {
                self.let_go();
            }
            close
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            self.window_closed();
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            let _span = crate::perf::span("window-resize");
            let live = self.ivars().window.get().is_some_and(|window| window.inLiveResize());
            self.sync_chrome();
            if self.mode() == Mode::Split {
                // Split needs the room GTK asks for; narrower, Read.
                let wide = self.ivars().window.get().and_then(|window| window.contentView()).is_some_and(|view| view.bounds().size.width >= crate::split::MIN_WIDTH);
                if wide {
                    self.layout_sidebar();
                } else {
                    self.set_mode(Mode::Read as u8);
                }
            }
            self.apply_zoom();
            if !live {
                self.refit();
            }
            self.update_widgets();
        }

        #[unsafe(method(windowDidEndLiveResize:))]
        fn window_did_end_live_resize(&self, _notification: &NSNotification) {
            self.refit();
            // Live's widgets were shown stretched while resizing: drawn anew.
            self.update_widgets();
            if self.mode() == Mode::Split {
                self.render_split();
            }
        }

        #[unsafe(method(youtubeArrived:))]
        fn youtube_arrived(&self, _sender: Option<&AnyObject>) {
            match self.mode() {
                Mode::Read => self.render(true),
                Mode::Split => self.render_split(),
                _ => {}
            }
        }

        #[unsafe(method(splitScrolled:))]
        fn split_scrolled(&self, notification: &NSNotification) {
            if self.mode() == Mode::Live {
                if let Some(widgets) = self.ivars().widgets.get() {
                    widgets.scrolled();
                }
            }
            self.follow_split(notification);
        }

        #[unsafe(method(splitRender:))]
        fn split_render(&self, _sender: Option<&AnyObject>) {
            self.render_split();
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn window_did_enter_full_screen(&self, _notification: &NSNotification) {
            if let Some(chrome) = self.ivars().chrome.get() {
                chrome.set_inset(12.0);
            }
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn window_did_exit_full_screen(&self, _notification: &NSNotification) {
            if let Some(chrome) = self.ivars().chrome.get() {
                chrome.set_inset(CHROME_INSET);
            }
        }
    }
    unsafe impl NSTextDelegate for Delegate {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            let _span = crate::perf::span("text-change");
            if self.ivars().applying.get() {
                return;
            }
            let Some(text) = self.ivars().text.get() else { return };
            let previous = std::mem::replace(&mut *self.ivars().source.borrow_mut(), text.string().to_string());
            self.ivars().dirty.set(true);
            if let Some(spell) = self.ivars().spell.get() {
                spell.edited(&previous, &self.ivars().source.borrow());
            }
            self.update_title();
            self.schedule_drafts();
            if matches!(self.mode(), Mode::Live | Mode::Source | Mode::Split) {
                self.restyle_live(&previous);
            }
            if self.mode() == Mode::Split {
                self.schedule_split();
            }
        }
    }
    unsafe impl NSTextViewDelegate for Delegate {
        /// Live: the block the caret enters shows its Markdown, the one it
        /// leaves its widget; with typewriter scrolling the caret's line
        /// stays in the middle of the page.
        #[unsafe(method(textViewDidChangeSelection:))]
        fn text_view_did_change_selection(&self, _notification: &NSNotification) {
            let _span = crate::perf::span("selection");
            if !self.ivars().applying.get() && self.mode() == Mode::Live {
                self.update_widgets();
            }
            if !self.ivars().applying.get() && typewriter_on() && self.mode() != Mode::Read {
                self.centre_caret();
            }
            // Live's widgets may have moved lines: the underlines follow.
            if let Some(spell) = self.ivars().spell.get() {
                spell.setNeedsDisplay(true);
            }
        }

        /// A right-click on a misspelling offers GTK's suggestions first.
        #[unsafe(method_id(textView:menu:forEvent:atIndex:))]
        fn text_view_menu(&self, _view: &NSTextView, menu: &NSMenu, _event: &objc2_app_kit::NSEvent, index: usize) -> Option<Retained<NSMenu>> {
            if let Some(spell) = self.ivars().spell.get() {
                spell.menu(menu, index, self, sel!(spellReplace:), sel!(spellLearn:));
            }
            Some(menu.retain())
        }

        #[unsafe(method(textView:clickedOnLink:atIndex:))]
        fn clicked_on_link(&self, _view: &NSTextView, link: &AnyObject, _index: usize) -> objc2::runtime::Bool {
            let target = if let Some(text) = link.downcast_ref::<NSString>() {
                text.to_string()
            } else if let Some(url) = link.downcast_ref::<objc2_foundation::NSURL>() {
                url.absoluteString().map(|text| text.to_string()).unwrap_or_default()
            } else {
                return objc2::runtime::Bool::NO;
            };
            self.follow_link(&target);
            objc2::runtime::Bool::YES
        }
    }

    impl Delegate {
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

        #[unsafe(method(spellReplace:))]
        fn spell_replace(&self, sender: &NSMenuItem) {
            let word = sender.representedObject().and_then(|word| word.downcast::<NSString>().ok());
            if let (Some(spell), Some(word)) = (self.ivars().spell.get(), word) {
                spell.replace(&word);
            }
        }

        #[unsafe(method(spellLearn:))]
        fn spell_learn(&self, sender: &NSMenuItem) {
            let word = sender.representedObject().and_then(|word| word.downcast::<NSString>().ok());
            if let (Some(spell), Some(word)) = (self.ivars().spell.get(), word) {
                spell.learn(&word);
            }
        }

        #[unsafe(method(spellToggled:))]
        fn spell_toggled(&self, sender: &objc2_app_kit::NSSwitch) {
            crate::spell::choose("spellcheck", json!(sender.state() == 1));
        }

        #[unsafe(method(grammarToggled:))]
        fn grammar_toggled(&self, sender: &objc2_app_kit::NSSwitch) {
            crate::spell::choose("grammarcheck", json!(sender.state() == 1));
        }

        #[unsafe(method(spellLanguageChosen:))]
        fn spell_language_chosen(&self, sender: &NSPopUpButton) {
            let code = sender.selectedItem().and_then(|item| item.representedObject()).and_then(|code| code.downcast::<NSString>().ok());
            crate::spell::choose("spelllanguage", json!(code.map_or_else(String::new, |code| code.to_string())));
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

        /// Edit › Paste: pictures (a screenshot, a copied image, image files
        /// copied in Finder) go in as images kept with the note, as GTK and
        /// Windows do; anything else is the focused field's own paste.
        #[unsafe(method(pasteSmart:))]
        fn paste_smart(&self, sender: Option<&AnyObject>) {
            if !self.paste_pictures() {
                let app = NSApplication::sharedApplication(self.mtm());
                #[allow(unused_unsafe)]
                unsafe { app.sendAction_to_from(sel!(paste:), None, sender) };
            }
        }

        /// Settings › Load web previews: Read draws its YouTube cards again.
        #[unsafe(method(webPreviewsChosen:))]
        fn web_previews_chosen(&self, sender: &objc2_app_kit::NSButton) {
            match crate::youtube::set_web_previews(sender.state() == objc2_app_kit::NSControlStateValueOn) {
                Ok(saved) => *self.ivars().appearance.borrow_mut() = saved,
                Err(error) => eprintln!("Could not save web previews: {error}"),
            }
            match self.mode() {
                Mode::Read => self.render(true),
                Mode::Split => self.render_split(),
                _ => {}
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

        #[unsafe(method(newDocument:))]
        fn new_document(&self, _sender: Option<&AnyObject>) {
            self.new_tab(None, String::new(), None);
            self.set_mode(Mode::Live as u8);
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, _sender: Option<&AnyObject>) {
            self.close_current();
            self.write_drafts();
        }

        #[unsafe(method(newWindow:))]
        fn new_window_action(&self, _sender: Option<&AnyObject>) {
            self.new_window();
        }

        #[unsafe(method(detachTab:))]
        fn detach_tab_action(&self, _sender: Option<&AnyObject>) {
            let current = self.ivars().tabs.borrow().current;
            self.detach_tab(current, None);
        }

        #[unsafe(method(moveTabLeft:))]
        fn move_tab_left(&self, _sender: Option<&AnyObject>) {
            self.shift_tab(-1);
        }

        #[unsafe(method(moveTabRight:))]
        fn move_tab_right(&self, _sender: Option<&AnyObject>) {
            self.shift_tab(1);
        }

        #[unsafe(method(saveDocumentAs:))]
        fn save_document_as(&self, _sender: Option<&AnyObject>) {
            self.save_as();
        }

        #[unsafe(method(nextTab:))]
        fn next_tab(&self, _sender: Option<&AnyObject>) {
            let tabs = self.ivars().tabs.borrow();
            let (count, current) = (tabs.slots.len().max(1), tabs.current);
            drop(tabs);
            self.switch_to((current + 1) % count);
        }

        #[unsafe(method(previousTab:))]
        fn previous_tab(&self, _sender: Option<&AnyObject>) {
            let tabs = self.ivars().tabs.borrow();
            let (count, current) = (tabs.slots.len().max(1), tabs.current);
            drop(tabs);
            self.switch_to((current + count - 1) % count);
        }

        #[unsafe(method(openSidebarNote:))]
        fn open_sidebar_note(&self, path: &NSString) {
            self.open_path(PathBuf::from(path.to_string()));
        }

        #[unsafe(method(openSidebarHeading:))]
        fn open_sidebar_heading(&self, index: &NSNumber) {
            self.show_heading(index.as_usize());
        }

        #[unsafe(method(findAction:))]
        fn find_action(&self, sender: &NSMenuItem) {
            self.find(crate::find_bar::Action::from_tag(sender.tag()));
        }

        #[unsafe(method(searchNotes:))]
        fn search_notes(&self, _sender: Option<&AnyObject>) {
            self.open_search();
        }

        #[unsafe(method(toggleTypewriter:))]
        fn toggle_typewriter(&self, sender: Option<&NSMenuItem>) {
            let on = !typewriter_on();
            let _ = crate::theme::save("typewriter", serde_json::Value::Bool(on));
            TYPEWRITER.set(Some(on));
            if let Some(item) = sender {
                item.setState(if on { 1 } else { 0 });
            }
            if on {
                self.centre_caret();
            }
        }

        #[unsafe(method(toggleSidebar:))]
        fn toggle_sidebar(&self, sender: Option<&NSMenuItem>) {
            let hidden = !self.ivars().sidebar_hidden.get();
            self.ivars().sidebar_hidden.set(hidden);
            self.layout_sidebar();
            self.sync_chrome();
            if let Some(item) = sender {
                item.setTitle(if hidden { ns_string!("Show Sidebar") } else { ns_string!("Hide Sidebar") });
            }
        }

        #[unsafe(method(openFolder:))]
        fn open_folder(&self, _sender: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setCanChooseDirectories(true);
            panel.setCanChooseFiles(false);
            if panel.runModal() == NSModalResponseOK {
                if let Some(path) = panel.URL().and_then(|url| url.path()) {
                    if self.ivars().sidebar_hidden.get() {
                        self.ivars().sidebar_hidden.set(false);
                        self.layout_sidebar();
                    }
                    if let Some(sidebar) = self.ivars().sidebar.get() {
                        sidebar.show_folder(PathBuf::from(path.to_string()), self.ivars().path.borrow().clone());
                    }
                }
            }
        }

        #[unsafe(method(openRecent:))]
        fn open_recent(&self, sender: &NSMenuItem) {
            // Its full path is its tip (any window may have built the menu).
            let path = sender.toolTip().map(|path| PathBuf::from(path.to_string())).or_else(|| self.ivars().recent.borrow().get(sender.tag().max(0) as usize).cloned());
            if let Some(path) = path {
                self.open_path(path);
            }
        }

        #[unsafe(method(clearRecent:))]
        fn clear_recent(&self, _sender: Option<&AnyObject>) {
            crate::recent::clear();
            self.rebuild_recent();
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
            3 => Mode::Split,
            _ => Mode::Read,
        }
    }

    fn build(&self) {
        let mtm = self.mtm();
        let screen = objc2_app_kit::NSScreen::mainScreen(mtm);
        if let Some(screen) = &screen {
            style::fit_screen(screen.frame().size.height);
        }
        // The first window uses most of the screen, centred, as a document
        // app should; after that macOS restores the size the person chose.
        let frame = screen.map_or(NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(1100.0, 760.0)), |screen| first_frame(screen.visibleFrame()));
        // The chrome draws the title bar's row itself, under the traffic
        // lights, as GTK's header does under its window controls.
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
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
        // Restores the last size and place when there is one. Not with a
        // separate settings folder (probes, tests): those start fresh.
        let first = windows::all().len() <= 1;
        if first && std::env::var_os("REZE_CONFIG_DIR").is_none() {
            window.setFrameAutosaveName(ns_string!("RezeMainWindow"));
        }
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.setMinSize(NSSize::new(640.0, 420.0));
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(objc2_app_kit::NSWindowTitleVisibility::Hidden);
        // An empty unified toolbar makes the title bar tall enough to set
        // the traffic lights in the middle of the header row.
        let toolbar = objc2_app_kit::NSToolbar::initWithIdentifier(objc2_app_kit::NSToolbar::alloc(mtm), ns_string!("RezeHeader"));
        window.setToolbar(Some(&toolbar));
        window.setToolbarStyle(objc2_app_kit::NSWindowToolbarStyle::Unified);
        window.setTitlebarSeparatorStyle(objc2_app_kit::NSTitlebarSeparatorStyle::None);

        let content = window.contentView().expect("content view");
        let bounds = content.bounds();
        let bar = crate::chrome_layout::HEIGHT;

        let this = self.retain();
        let chrome = crate::chrome::ChromeView::new(
            mtm,
            NSRect::new(NSPoint::new(0.0, bounds.size.height - bar), NSSize::new(bounds.size.width, bar)),
            move |command, at| this.chrome_command(command, at),
        );
        chrome.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);
        chrome.set_inset(CHROME_INSET);
        content.addSubview(&chrome);
        let _ = self.ivars().chrome.set(chrome);
        self.ivars().tabs.borrow_mut().slots.push(crate::tabs::Parked::default());

        let side = crate::sidebar::WIDTH;
        let sidebar = crate::sidebar::Sidebar::new(mtm, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, bounds.size.height - bar)));
        content.addSubview(&sidebar.pane);
        let _ = self.ivars().sidebar.set(sidebar);
        let scroll: Retained<NSScrollView> = NSTextView::scrollableTextView(mtm);
        scroll.setFrame(NSRect::new(NSPoint::new(side, 0.0), NSSize::new(bounds.size.width - side, bounds.size.height - bar)));
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        let text: Retained<NSTextView> = scroll
            .documentView()
            .expect("document view")
            .downcast::<NSTextView>()
            .expect("text view");
        // Finder's picture files drop in as GTK's image drop.
        pictures::adopt(&text);
        text.setTextContainerInset(NSSize::new(48.0, 28.0));
        text.setRichText(true);
        text.setAllowsUndo(true);
        text.setUsesFindBar(true);
        text.setIncrementalSearchingEnabled(true);
        text.setDelegate(Some(ProtocolObject::from_ref(self)));
        // Tables and code blocks are TextKit 1 text blocks: asking for the
        // layout manager settles the view on TextKit 1 before any arrive.
        let _ = unsafe { text.layoutManager() };
        let widgets = crate::live_widgets::Widgets::new(mtm);
        widgets.attach(&text);
        let weak = objc2::rc::Weak::from_retained(&self.retain());
        widgets.set_refresh(Box::new(move || {
            if let Some(this) = weak.load() {
                this.update_widgets();
            }
        }));
        let _ = self.ivars().widgets.set(widgets);
        let _ = self.ivars().spell.set(crate::spell::Marks::attach(mtm, &text));
        content.addSubview(&scroll as &NSView);

        let reader = crate::split::Pane::new(mtm, scroll.frame());
        content.addSubview(&reader.scroll as &NSView);
        unsafe {
            let center = objc2_foundation::NSNotificationCenter::defaultCenter();
            for clip in [scroll.contentView(), reader.scroll.contentView()] {
                clip.setPostsBoundsChangedNotifications(true);
                let observer: &AnyObject = self;
                center.addObserver_selector_name_object(observer, sel!(splitScrolled:), Some(objc2_app_kit::NSViewBoundsDidChangeNotification), Some(&clip));
            }
        }
        let _ = self.ivars().split.set(reader);
        let _ = self.ivars().window.set(window.clone());
        let _ = self.ivars().scroll.set(scroll);
        let _ = self.ivars().text.set(text);
        self.ivars().mode.set(Mode::Read as u8);
        *self.ivars().appearance.borrow_mut() = crate::theme::load();
        self.reading_loaded();
        self.apply_colors();
        if first {
            self.build_menu(mtm);
        }
        let observer: &AnyObject = self;
        unsafe {
            NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(
                observer,
                sel!(systemAppearanceChanged:),
                Some(ns_string!("AppleInterfaceThemeChangedNotification")),
                None,
            );
        }
        // The note takes the keys first, not the sidebar's filter.
        if let Some(text) = self.ivars().text.get() {
            window.setInitialFirstResponder(Some(text));
            window.makeFirstResponder(Some(text));
        }
        window.makeKeyAndOrderFront(None);
        crate::steps::watch(self.retain());
        let this = self.retain();
        crate::cells::connect(move |event| this.cell_event(event));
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
        let sidebar_item = item("Hide Sidebar", Some(sel!(toggleSidebar:)), "s");
        sidebar_item.setKeyEquivalentModifierMask(
            objc2_app_kit::NSEventModifierFlags::Command | objc2_app_kit::NSEventModifierFlags::Control,
        );
        let recent = item("Open Recent", None, "");
        let recent_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Open Recent"));
        recent.setSubmenu(Some(&recent_menu));
        let _ = self.ivars().recent_menu.set(recent_menu);
        submenu("Reze", vec![item("Settings…", Some(sel!(showSettings:)), ","), item("Quit Reze", Some(sel!(terminate:)), "q")]);
        submenu(
            "File",
            vec![
                item("New Tab", Some(sel!(newDocument:)), "t"),
                item("New Window", Some(sel!(newWindow:)), "n"),
                item("Open…", Some(sel!(openDocument:)), "o"),
                item("Open Folder…", Some(sel!(openFolder:)), "O"),
                recent,
                NSMenuItem::separatorItem(mtm),
                item("Close Tab", Some(sel!(closeTab:)), "w"),
                item("Close Window", Some(sel!(performClose:)), "W"),
                item("Save", Some(sel!(saveDocument:)), "s"),
                item("Save As…", Some(sel!(saveDocumentAs:)), "S"),
                NSMenuItem::separatorItem(mtm),
                item("Move Tab to New Window", Some(sel!(detachTab:)), ""),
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
                item("Paste", Some(sel!(pasteSmart:)), "v"),
                item("Select All", Some(sel!(selectAll:)), "a"),
                item("Find…", Some(sel!(findAction:)), "f"),
                item("Find and Replace…", Some(sel!(findAction:)), "f"),
                item("Find Next", Some(sel!(findAction:)), "g"),
                item("Find Previous", Some(sel!(findAction:)), "G"),
                item("Match Whole Word", Some(sel!(findAction:)), "w"),
                item("Regular Expression", Some(sel!(findAction:)), "r"),
                item("Search Across Notes…", Some(sel!(searchNotes:)), "F"),
            ],
        );
        submenu(
            "View",
            vec![
                item("Live", Some(sel!(showLive:)), "1"),
                item("Source", Some(sel!(showSource:)), "2"),
                item("Read", Some(sel!(showRead:)), "3"),
                NSMenuItem::separatorItem(mtm),
                sidebar_item,
                {
                    // GTK's and Windows's typewriter scrolling: the line being
                    // written stays in the middle of the page.
                    let typewriter = item("Typewriter Scrolling", Some(sel!(toggleTypewriter:)), "");
                    typewriter.setState(if typewriter_on() { 1 } else { 0 });
                    typewriter
                },
                item("Show Next Tab", Some(sel!(nextTab:)), "}"),
                item("Show Previous Tab", Some(sel!(previousTab:)), "{"),
            ],
        );
        let window_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Window"));
        for entry in [
            item("Minimize", Some(sel!(performMiniaturize:)), "m"),
            item("Zoom", Some(sel!(performZoom:)), ""),
            NSMenuItem::separatorItem(mtm),
            item("Move Tab Left", Some(sel!(moveTabLeft:)), ""),
            item("Move Tab Right", Some(sel!(moveTabRight:)), ""),
            item("Move Tab to New Window", Some(sel!(detachTab:)), ""),
            NSMenuItem::separatorItem(mtm),
            item("Bring All to Front", Some(sel!(arrangeInFront:)), ""),
        ] {
            window_menu.addItem(&entry);
        }
        let holder = item("Window", None, "");
        holder.setSubmenu(Some(&window_menu));
        bar.addItem(&holder);
        // macOS lists the open windows here.
        NSApplication::sharedApplication(mtm).setWindowsMenu(Some(&window_menu));
        if let Some(menu) = bar.itemWithTitle(ns_string!("Edit")).and_then(|edit| edit.submenu()) {
            crate::find_bar::tag_menu(&menu);
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
        self.rebuild_recent();
    }

    fn open_path(&self, path: PathBuf) {
        let found = self.ivars().tabs.borrow().find(&path, self.ivars().path.borrow().as_deref());
        if let Some(index) = found {
            self.switch_to(index);
            return;
        }
        let (text, container) = match crate::note::open(&path) {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("Could not open {}: {error}", path.display());
                alert(self.mtm(), &format!("Could not open {}", path.display()), &error.to_string());
                return;
            }
        };
        crate::recent::add(&path);
        self.rebuild_recent();
        // A blank, untouched page (the welcome note, a new note) gives way.
        let blank = self.ivars().path.borrow().is_none() && !self.ivars().dirty.get();
        let disk = crate::note::Disk::read(&path);
        if blank {
            *self.ivars().container.borrow_mut() = Some(container);
            *self.ivars().source.borrow_mut() = text;
            *self.ivars().path.borrow_mut() = Some(path);
            self.ivars().disk.set(disk);
            self.ivars().conflict.set(false);
            self.update_title();
            self.show();
            self.sync_sidebar();
        } else {
            self.new_tab(Some(path), text, Some(container));
            self.ivars().disk.set(disk);
        }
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
        self.refresh_tabs();
    }

    fn set_mode(&self, mode: u8) {
        if mode == self.ivars().mode.get() {
            return;
        }
        self.ivars().mode.set(mode);
        self.layout_sidebar();
        self.show();
    }

    fn open_settings(&self) {
        // One Settings window, whichever window first asked for it.
        let made = windows::all().into_iter().find(|other| other.ivars().settings.get().is_some());
        if let Some(other) = made.filter(|other| !std::ptr::eq(&**other, self)) {
            return other.open_settings();
        }
        let settings = self.ivars().settings.get_or_init(|| {
            let target: &AnyObject = self;
            let this = self.retain();
            Settings::new(self.mtm(), target, sel!(schemeChosen:), sel!(accentChosen:), move || this.reading_changed())
        });
        crate::python_settings::attach(&settings.window);
        let (scheme, _) = self.ink();
        settings.show(&self.ivars().appearance.borrow(), scheme);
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
        // Every window takes the new look.
        let saved = self.ivars().appearance.borrow().clone();
        for other in windows::all().iter().filter(|other| !std::ptr::eq(&***other, self)) {
            *other.ivars().appearance.borrow_mut() = saved.clone();
            other.apply_appearance();
        }
        if let Some(settings) = self.ivars().settings.get() {
            let (scheme, _) = self.ink();
            settings.refresh(&self.ivars().appearance.borrow(), scheme);
        }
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
        if let Some(sidebar) = self.ivars().sidebar.get() {
            sidebar.set_ink(self.ink().1);
        }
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
        if let Some(pane) = self.ivars().split.get() {
            pane.scroll.setBackgroundColor(&ink.paper);
            pane.text.setBackgroundColor(&ink.paper);
            pane.text.setDrawsBackground(true);
        }
        if let Some(chrome) = self.ivars().chrome.get() {
            chrome.set_ink(self.ink().1);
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

    /// After a resize: pictures, figures and step decks are fitted to the
    /// text width, so Read lays a note with any out again when that width
    /// changed.
    fn refit(&self) {
        let fitted = ["![", "```", "~~~"].iter().any(|mark| self.ivars().source.borrow().contains(mark));
        if self.mode() != Mode::Read || !fitted {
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
    /// Readers find the open note's own pictures (a portable `.smd`).
    fn sync_assets(&self) {
        let container = self.ivars().container.borrow();
        let assets = match container.as_ref() {
            Some(crate::note::Container::Portable { note: smd_portable::Note::Portable { document, .. } }) => Some(&document.assets),
            _ => None,
        };
        crate::pictures::set_assets(assets);
    }

    fn render(&self, keep: bool) {
        let _span = crate::perf::span("render");
        self.sync_assets();
        let Some(text) = self.ivars().text.get() else { return };
        {
            let _span = crate::perf::span("render-margins");
            self.apply_margins();
        }
        if let Some(sidebar) = self.ivars().sidebar.get() {
            let _span = crate::perf::span("render-headings");
            sidebar.set_headings(crate::sidebar::headings(&self.ivars().source.borrow()));
        }
        let source = self.ivars().source.borrow().clone();
        let mode = self.mode();
        let (_, ink) = self.ink();
        let content = match mode {
            Mode::Read => {
                let window = self.ivars().window.get();
                let scale = window.map(|w| w.backingScaleFactor()).unwrap_or(2.0);
                let folder = self.picture_folder();
                let width = self.text_width();
                self.ivars().laid_width.set(width);
                let page = style::Page { scale, ink: &ink, folder: folder.as_deref(), width, steps: Some(&self.ivars().steps) };
                // Text first: formulas, figures and pictures not drawn yet
                // fill in as the drawing thread finishes them.
                let content = {
                    let _span = crate::perf::span("render-style");
                    crate::pictures::deferring(true, || style::read(&source, &page))
                };
                *self.ivars().read_slots.borrow_mut() = crate::pictures::take_slots();
                self.ivars().read_again.set(false);
                content
            }
            Mode::Source | Mode::Split => style::source(&source, &ink),
            Mode::Live => style::live(&source, &ink),
        };
        let scroll = self.ivars().scroll.get();
        let origin = scroll.map(|scroll| scroll.contentView().bounds().origin);
        // Read keeps the block at the top in place (its pictures may have
        // changed size), other modes the point.
        let anchor = match (keep, mode == Mode::Read, scroll) {
            (true, true, Some(scroll)) => fill::source_anchor(scroll, text),
            _ => None,
        };
        let selection = text.selectedRange();
        // The editing modes lay out only what is asked for (the caret's
        // place, Live's widgets near the screen, Split's scroll sync); Read
        // keeps exact places for its anchors.
        if let Some(layout) = unsafe { text.layoutManager() } {
            if layout.allowsNonContiguousLayout() != (mode != Mode::Read) {
                layout.setAllowsNonContiguousLayout(mode != Mode::Read);
            }
        }
        self.ivars().applying.set(true);
        if let Some(storage) = unsafe { text.textStorage() } {
            let _span = crate::perf::span("render-set");
            storage.setAttributedString(&content);
        }
        self.ivars().applying.set(false);
        if mode == Mode::Split {
            self.render_split();
        }
        self.update_widgets();
        // Links keep the colour Read gave them (the accent, a callout's own
        // colour on its fold title), with the pointing hand, not AppKit's blue.
        {
            let _span = crate::perf::span("render-links");
            crate::split::plain_links(&text);
        }
        text.setEditable(mode != Mode::Read);
        if let Some(spell) = self.ivars().spell.get() {
            let _span = crate::perf::span("render-spell");
            spell.refresh(mode != Mode::Read);
        }
        {
            let _span = crate::perf::span("render-find");
            crate::find_bar::refresh(&text);
        }
        let _scroll_span = crate::perf::span("render-scroll");
        match (keep, scroll, origin) {
            (true, Some(scroll), Some(origin)) => {
                if selection.end() <= content.length() {
                    text.setSelectedRange(selection);
                }
                let clip = scroll.contentView();
                clip.scrollToPoint(origin);
                scroll.reflectScrolledClipView(&clip);
                if let Some(anchor) = anchor {
                    fill::restore_source(scroll, text, anchor);
                }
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
        if mode == Mode::Read {
            self.draw_later(scroll.map_or(0.0, |scroll| fraction_down(scroll)));
        }
    }

    /// Live restyles after an edit only the lines it touched (to the end
    /// when a code fence opened or closed), setting attributes in place:
    /// the text, caret and undo stay as they are.
    fn restyle_live(&self, previous: &str) {
        let _span = crate::perf::span("restyle");
        let Some(text) = self.ivars().text.get() else { return };
        let Some(storage) = (unsafe { text.textStorage() }) else { return };
        let source = self.ivars().source.borrow().clone();
        let (start, end) = crate::live_edit::changed_lines(previous, &source);
        let (_, ink) = self.ink();
        let fenced = source[..start].lines().filter(|line| {
            let line = line.trim_start();
            line.starts_with("```") || line.starts_with("~~~")
        }).count() % 2 == 1;
        let styled = if self.mode() == Mode::Live { style::live_from(&source[start..end], fenced, &ink) } else { style::source(&source[start..end], &ink) };
        let offset = source[..start].encode_utf16().count();
        let length = styled.length();
        if offset + length > storage.length() {
            return;
        }
        self.ivars().applying.set(true);
        storage.beginEditing();
        let mut at = 0;
        while at < length {
            let mut span = objc2_foundation::NSRange::new(0, 0);
            let attributes = unsafe { styled.attributesAtIndex_effectiveRange(at, &mut span) };
            unsafe { storage.setAttributes_range(Some(&attributes), objc2_foundation::NSRange::new(offset + span.location, span.length)) };
            at = (span.location + span.length).max(at + 1);
        }
        storage.endEditing();
        self.ivars().applying.set(false);
        self.update_widgets();
    }

    /// Live shows its block widgets for the caret where it is; other modes
    /// none. Returns the widgets still being drawn (pictures are watched
    /// while there are).
    fn update_widgets(&self) -> usize {
        let _span = crate::perf::span("widgets");
        let (Some(text), Some(widgets)) = (self.ivars().text.get(), self.ivars().widgets.get()) else { return 0 };
        if self.mode() != Mode::Live {
            widgets.clear(text);
            return 0;
        }
        self.sync_assets();
        let (scheme, ink) = self.ink();
        let scale = self.ivars().window.get().map(|w| w.backingScaleFactor()).unwrap_or(2.0);
        let folder = self.picture_folder();
        let width = self.text_width();
        let page = style::Page { scale, ink: &ink, folder: folder.as_deref(), width, steps: None };
        let look = format!("{width}:{scheme}:{}:{}", self.ivars().appearance.borrow(), style::body());
        let source = self.ivars().source.borrow().clone();
        let interim = self.ivars().window.get().is_some_and(|window| window.inLiveResize());
        let pending = widgets.update(text, &source, &page, &look, interim);
        if pending > 0 {
            self.watch_pictures();
        }
        pending
    }
}

/// How far down its document `scroll` shows, 0 to 1.
fn fraction_down(scroll: &NSScrollView) -> f64 {
    let height = scroll.documentView().map_or(0.0, |view| view.frame().size.height);
    if height <= 0.0 { 0.0 } else { scroll.contentView().bounds().origin.y / height }
}

static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();


impl Delegate {
    /// Save in the note's own format; returns whether the file is now current.
    fn save(&self) -> bool {
        let Some(path) = self.ivars().path.borrow().clone() else { return self.save_as() };
        let text = self.ivars().source.borrow().clone();
        let mut container = self.ivars().container.borrow_mut();
        // Another app changed the file since Reze read it: ask before
        // writing over it.
        let outside = self.ivars().disk.get().and_then(|known| known.changed(&path));
        if outside.is_some() || self.ivars().conflict.get() {
            drop(container);
            match self.ask_outside_change(true) {
                Outside::KeepMine => {}
                Outside::Reload => {
                    self.reload_from_disk();
                    return false;
                }
                Outside::Cancel => return false,
            }
            container = self.ivars().container.borrow_mut();
        }
        let kept = container.get_or_insert(crate::note::Container::Markdown { bom: false });
        match crate::note::save(&path, kept, &text) {
            Ok(()) => {
                // An Untitled note's pictures follow it on its first save.
                let moved = self.move_untitled_pictures(&path, kept, &text);
                drop(container);
                if let Err(error) = moved {
                    alert(self.mtm(), &format!("Could not move the note’s images. {error}"), "");
                }
                self.ivars().disk.set(crate::note::Disk::read(&path));
                self.ivars().conflict.set(false);
                self.ivars().dirty.set(false);
                self.write_drafts();
                self.update_title();
                true
            }
            Err(error) => {
                drop(container);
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

impl Delegate {
    /// Put the note on screen away into its tab slot.
    fn park(&self) -> crate::tabs::Parked {
        let ivars = self.ivars();
        let scroll = ivars.scroll.get().map_or(0.0, |scroll| scroll.contentView().bounds().origin.y);
        crate::tabs::Parked {
            path: ivars.path.borrow_mut().take(),
            source: std::mem::take(&mut *ivars.source.borrow_mut()),
            container: ivars.container.borrow_mut().take(),
            dirty: ivars.dirty.replace(false),
            mode: ivars.mode.get(),
            scroll,
            decks: ivars.steps.park(),
            disk: ivars.disk.take(),
            conflict: ivars.conflict.replace(false),
            untitled_assets: ivars.untitled_assets.take(),
        }
    }

    fn unpark(&self, tab: crate::tabs::Parked) {
        let ivars = self.ivars();
        *ivars.path.borrow_mut() = tab.path;
        *ivars.source.borrow_mut() = tab.source;
        *ivars.container.borrow_mut() = tab.container;
        ivars.dirty.set(tab.dirty);
        ivars.mode.set(tab.mode);
        ivars.steps.unpark(tab.decks);
        ivars.disk.set(tab.disk);
        ivars.conflict.set(tab.conflict);
        *ivars.untitled_assets.borrow_mut() = tab.untitled_assets;
        style::reset_callouts();
        self.update_title();
        self.show();
        self.sync_sidebar();
        if let Some(scroll) = ivars.scroll.get() {
            let clip = scroll.contentView();
            clip.scrollToPoint(NSPoint::new(0.0, tab.scroll));
            scroll.reflectScrolledClipView(&clip);
        }
    }

    fn new_tab(&self, path: Option<PathBuf>, source: String, container: Option<crate::note::Container>) {
        let parked = self.park();
        let mode = parked.mode;
        {
            let mut tabs = self.ivars().tabs.borrow_mut();
            let current = tabs.current;
            tabs.slots[current] = parked;
            tabs.slots.insert(current + 1, crate::tabs::Parked::default());
            tabs.current = current + 1;
        }
        self.unpark(crate::tabs::Parked { path, source, container, dirty: false, mode, ..Default::default() });
    }

    fn switch_to(&self, index: usize) {
        let current = self.ivars().tabs.borrow().current;
        if index == current || index >= self.ivars().tabs.borrow().slots.len() {
            self.refresh_tabs();
            return;
        }
        let parked = self.park();
        let next = {
            let mut tabs = self.ivars().tabs.borrow_mut();
            tabs.slots[current] = parked;
            tabs.current = index;
            std::mem::take(&mut tabs.slots[index])
        };
        self.unpark(next);
    }

    /// Ask about unsaved changes to the note on screen: false means cancel.
    fn confirm_current(&self) -> bool {
        use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};
        if !self.ivars().dirty.get() {
            return true;
        }
        let name = self.ivars().path.borrow().as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&format!("Save changes to “{name}”?")));
        alert.setInformativeText(ns_string!("Your changes will be lost if you don’t save them."));
        alert.addButtonWithTitle(ns_string!("Save"));
        alert.addButtonWithTitle(ns_string!("Cancel"));
        alert.addButtonWithTitle(ns_string!("Don’t Save"));
        let answer = alert.runModal();
        if answer == NSAlertFirstButtonReturn {
            self.save()
        } else {
            answer != NSAlertSecondButtonReturn
        }
    }

    /// Before quitting or closing the window: every unsaved tab is asked about.
    fn confirm_unsaved(&self) -> bool {
        let count = self.ivars().tabs.borrow().slots.len();
        for index in 0..count {
            let dirty = if index == self.ivars().tabs.borrow().current {
                self.ivars().dirty.get()
            } else {
                self.ivars().tabs.borrow().slots[index].dirty
            };
            if dirty {
                self.switch_to(index);
                if !self.confirm_current() {
                    return false;
                }
            }
        }
        true
    }

    fn close_current(&self) {
        if !self.confirm_current() {
            return;
        }
        let next = {
            let mut tabs = self.ivars().tabs.borrow_mut();
            if tabs.slots.len() <= 1 {
                None
            } else {
                let current = tabs.current;
                tabs.slots.remove(current);
                let index = current.min(tabs.slots.len() - 1);
                tabs.current = index;
                Some(std::mem::take(&mut tabs.slots[index]))
            }
        };
        match next {
            Some(tab) => self.unpark(tab),
            None => {
                let _ = self.park();
                self.show_welcome();
            }
        }
    }

    fn save_as(&self) -> bool {
        use objc2_app_kit::NSSavePanel;
        let mtm = self.mtm();
        let current = self.ivars().path.borrow().clone();
        let path = unsafe {
            let panel = NSSavePanel::savePanel(mtm);
            let name = current.as_ref().and_then(|p| p.file_name()).map_or("Untitled.md".into(), |n| n.to_string_lossy().into_owned());
            panel.setNameFieldStringValue(&NSString::from_str(&name));
            // An Untitled note starts in the new-note folder, as GTK's.
            let folder = current.as_ref().and_then(|p| p.parent()).map_or_else(crate::images::new_note_folder, Path::to_path_buf);
            let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
            panel.setDirectoryURL(Some(&url));
            if panel.runModal() != NSModalResponseOK {
                return false;
            }
            let Some(path) = panel.URL().and_then(|url| url.path()) else { return false };
            PathBuf::from(path.to_string())
        };
        self.save_to(path)
    }

    /// Save the note as `path`, in the format its name asks for.
    fn save_to(&self, path: PathBuf) -> bool {
        // Markdown unless the name asks for Reze's portable note.
        let portable = matches!(path.extension().and_then(|e| e.to_str()), Some("reze" | "smd" | "fmd"));
        let keep = matches!(*self.ivars().container.borrow(), Some(crate::note::Container::Portable { .. }));
        if portable && !keep {
            *self.ivars().container.borrow_mut() = Some(crate::note::Container::portable());
        } else if !portable {
            *self.ivars().container.borrow_mut() = Some(crate::note::Container::Markdown { bom: false });
        }
        *self.ivars().path.borrow_mut() = Some(path.clone());
        let saved = self.save();
        if saved {
            crate::recent::add(&path);
            self.rebuild_recent();
        }
        saved
    }

    /// Show the open note's folder in the sidebar (unless the note is
    /// already under the listed folder) and highlight the note.
    fn sync_sidebar(&self) {
        let Some(sidebar) = self.ivars().sidebar.get() else { return };
        let Some(path) = self.ivars().path.borrow().clone() else { return };
        match sidebar.root() {
            Some(root) if path.starts_with(&root) => sidebar.select(&path),
            _ => {
                if let Some(folder) = path.parent() {
                    sidebar.show_folder(folder.to_path_buf(), Some(path.clone()));
                }
            }
        }
    }

    fn layout_sidebar(&self) {
        let (Some(sidebar), Some(scroll), Some(window)) = (self.ivars().sidebar.get(), self.ivars().scroll.get(), self.ivars().window.get()) else { return };
        let Some(content) = window.contentView() else { return };
        let bounds = content.bounds();
        let height = scroll.frame().size.height;
        let side = if self.ivars().sidebar_hidden.get() { 0.0 } else { crate::sidebar::WIDTH };
        sidebar.pane.setHidden(side == 0.0);
        // Split shares the width evenly between the source and the reader.
        let room = bounds.size.width - side;
        let split = self.mode() == Mode::Split;
        let left = if split { (room / 2.0).floor() } else { room };
        scroll.setFrame(NSRect::new(NSPoint::new(side, 0.0), NSSize::new(left, height)));
        if let Some(pane) = self.ivars().split.get() {
            pane.scroll.setHidden(!split);
            if split {
                pane.scroll.setFrame(NSRect::new(NSPoint::new(side + left + 1.0, 0.0), NSSize::new(room - left - 1.0, height)));
                let margin = crate::chrome_layout::reading_margin(room - left - 1.0, crate::reading::width(&self.ivars().appearance.borrow()));
                let padding = unsafe { pane.text.textContainer() }.map_or(5.0, |container| container.lineFragmentPadding());
                pane.text.setTextContainerInset(NSSize::new((margin - padding).max(0.0), 28.0));
            }
        }
        self.apply_zoom();
        self.refit();
        self.sync_chrome();
    }

    /// The tab pills follow the open notes.
    fn refresh_tabs(&self) {
        self.sync_chrome();
        // The session keeps the tabs a moment later.
        self.schedule_drafts();
    }

    fn rebuild_recent(&self) {
        let mtm = self.mtm();
        let Some(menu) = self.ivars().recent_menu.get().cloned().or_else(|| windows::recent_menu(mtm)) else { return };
        let notes = crate::recent::list();
        menu.removeAllItems();
        for (index, path) in notes.iter().enumerate() {
            let title = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            let entry = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(&title), Some(sel!(openRecent:)), ns_string!(""))
            };
            entry.setTag(index as isize);
            entry.setToolTip(Some(&NSString::from_str(&path.to_string_lossy())));
            menu.addItem(&entry);
        }
        if !notes.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let clear = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), ns_string!("Clear Menu"), Some(sel!(clearRecent:)), ns_string!(""))
        };
        menu.addItem(&clear);
        *self.ivars().recent.borrow_mut() = notes;
    }
}

/// The answer to "this note changed on disk".
enum Outside {
    KeepMine,
    Reload,
    Cancel,
}

impl Delegate {
    /// Every 1.5 s: a note another app changed reloads when it has no
    /// unsaved edits; with edits it is marked, and the one on screen asks.
    fn watch_disk(&self) {
        let this = self.retain();
        let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| this.check_disk());
        unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.5, true, &block);
        }
    }

    fn check_disk(&self) {
        let ivars = self.ivars();
        if ivars.asking.get() {
            return;
        }
        // Background tabs.
        let mut marked = false;
        {
            let mut tabs = ivars.tabs.borrow_mut();
            let current = tabs.current;
            for (index, slot) in tabs.slots.iter_mut().enumerate() {
                if index == current || slot.conflict {
                    continue;
                }
                let (Some(path), Some(known)) = (slot.path.clone(), slot.disk) else { continue };
                let Some(now) = known.changed(&path) else { continue };
                if slot.dirty {
                    slot.conflict = true;
                    marked = true;
                } else if let Ok((text, container)) = crate::note::open(&path) {
                    slot.source = text;
                    slot.container = Some(container);
                    slot.disk = Some(now);
                }
            }
        }
        if marked {
            self.refresh_tabs();
        }
        // The note on screen.
        let Some(path) = ivars.path.borrow().clone() else { return };
        let Some(known) = ivars.disk.get() else { return };
        let Some(now) = known.changed(&path) else { return };
        if !ivars.dirty.get() {
            self.reload_from_disk();
            return;
        }
        if ivars.conflict.get() {
            return;
        }
        ivars.conflict.set(true);
        self.refresh_tabs();
        match self.ask_outside_change(false) {
            Outside::Reload => self.reload_from_disk(),
            // Keep mine: this version on disk is acknowledged, so the next
            // save writes over it without asking again.
            Outside::KeepMine => {
                ivars.disk.set(Some(now));
                ivars.conflict.set(false);
                self.refresh_tabs();
            }
            Outside::Cancel => {}
        }
    }

    /// Ask what to do about a note another app changed under unsaved edits.
    fn ask_outside_change(&self, saving: bool) -> Outside {
        use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};
        let name = self.ivars().path.borrow().as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&format!("“{name}” changed on disk")));
        alert.setInformativeText(ns_string!(
            "Another app changed this note while it has unsaved edits here. Keep yours to write them over the other version when you save, or reload to take the version on disk (your edits here are lost)."
        ));
        alert.addButtonWithTitle(if saving { ns_string!("Save Mine") } else { ns_string!("Keep Mine") });
        alert.addButtonWithTitle(ns_string!("Reload from Disk"));
        alert.addButtonWithTitle(if saving { ns_string!("Cancel") } else { ns_string!("Decide Later") });
        self.ivars().asking.set(true);
        let answer = alert.runModal();
        self.ivars().asking.set(false);
        if answer == NSAlertFirstButtonReturn {
            Outside::KeepMine
        } else if answer == NSAlertSecondButtonReturn {
            Outside::Reload
        } else {
            Outside::Cancel
        }
    }

    /// Take the note's version on disk, keeping the place on the page.
    fn reload_from_disk(&self) {
        let ivars = self.ivars();
        let Some(path) = ivars.path.borrow().clone() else { return };
        let Ok((text, container)) = crate::note::open(&path) else { return };
        let place = ivars.scroll.get().map_or(0.0, |scroll| scroll.contentView().bounds().origin.y);
        *ivars.source.borrow_mut() = text;
        *ivars.container.borrow_mut() = Some(container);
        ivars.disk.set(crate::note::Disk::read(&path));
        ivars.conflict.set(false);
        ivars.dirty.set(false);
        self.update_title();
        self.show();
        if let Some(scroll) = ivars.scroll.get() {
            let clip = scroll.contentView();
            clip.scrollToPoint(NSPoint::new(0.0, place));
            scroll.reflectScrolledClipView(&clip);
        }
    }
}

impl Delegate {
    /// Keep the unsaved notes a second after the typing stops.
    fn schedule_drafts(&self) {
        if self.ivars().drafts_due.replace(true) {
            return;
        }
        let this = self.retain();
        let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            this.ivars().drafts_due.set(false);
            this.write_drafts();
        });
        unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &block);
        }
    }

    /// Every window's tabs and unsaved words, kept for the next launch.
    fn write_drafts(&self) {
        windows::write_session();
    }

    /// Bring back the last session's unsaved notes as unsaved tabs.
    fn restore_drafts(&self) {
        self.restore_session();
    }
}

thread_local! {
    static TYPEWRITER: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether typewriter scrolling is on (saved as `typewriter`).
fn typewriter_on() -> bool {
    TYPEWRITER.with(|cell| {
        cell.get().unwrap_or_else(|| {
            let on = crate::theme::load()["typewriter"].as_bool().unwrap_or(false);
            cell.set(Some(on));
            on
        })
    })
}

impl Delegate {
    /// Keep the caret's line in the middle of the page while writing.
    fn centre_caret(&self) {
        let (Some(text), Some(scroll)) = (self.ivars().text.get(), self.ivars().scroll.get()) else { return };
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let caret = text.selectedRange();
        let length = unsafe { text.textStorage() }.map_or(0, |storage| storage.length());
        let at = caret.location.min(length.saturating_sub(1));
        let line = if length == 0 {
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))
        } else {
            let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(objc2_foundation::NSRange::new(at, 1), std::ptr::null_mut()) };
            layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container)
        };
        let clip = scroll.contentView();
        let visible = clip.bounds();
        let middle = line.origin.y + text.textContainerInset().height + line.size.height / 2.0;
        let room = (text.frame().size.height - visible.size.height).max(0.0);
        let top = (middle - visible.size.height / 2.0).clamp(0.0, room);
        if (top - visible.origin.y).abs() > 1.0 {
            clip.scrollToPoint(NSPoint::new(visible.origin.x, top));
            scroll.reflectScrolledClipView(&clip);
        }
    }
}

/// `%20` and friends in a link, as the other apps decode them.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(byte) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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
    windows::register(&delegate);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}

impl Delegate {
    /// For the probe: a second window, a tab dragged or moved between
    /// windows, the spelling menu on the first misspelling.
    fn probe_windows_and_spelling(&self, second: Option<String>, drag: Option<String>, detach: Option<usize>, move_tab: Option<usize>, spell_menu: bool) {
        let other = second.map(|path| {
            let next = self.new_window();
            if path != "-" {
                next.open_path(PathBuf::from(path));
            }
            next
        });
        if let Some(index) = detach {
            self.detach_tab(index, None);
        }
        if let Some(index) = move_tab {
            let target = other.clone().or_else(|| windows::all().into_iter().find(|window| !std::ptr::eq(&**window, self)));
            if let Some(target) = target {
                let before = target.ivars().tabs.borrow().slots.len();
                self.move_tab(index, &target, before);
            }
        }
        if let Some(how) = drag {
            // `N:dx,dy`: tab N, dragged right and up by points.
            let parsed = how.split_once(':').and_then(|(tab, by)| {
                let (dx, dy) = by.split_once(',')?;
                Some((tab.parse().ok()?, dx.parse().ok()?, dy.parse().ok()?))
            });
            match parsed {
                Some((tab, dx, dy)) => self.front().probe_drag_tab(tab, dx, dy),
                None => eprintln!("reze-probe drag {how}: not understood"),
            }
        }
        if spell_menu {
            let front = self.front();
            if let (Some(spell), Some(window)) = (front.ivars().spell.get(), front.ivars().window.get()) {
                spell.probe_menu(window);
            }
        }
        for window in windows::all() {
            if let Some(spell) = window.ivars().spell.get() {
                let (spelling, grammar) = spell.counts();
                eprintln!("reze-probe spelling marks={spelling} grammar marks={grammar}");
            }
        }
        // What each window shows once the queued clicks and drags are done.
        let this = self.retain();
        let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| this.probe_windows());
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(2.0, false, &block) };
    }
}

impl crate::steps::Host for Delegate {
    fn steps(&self) -> &crate::steps::Steps {
        &self.ivars().steps
    }

    fn follow(&self, target: &str) {
        self.follow_link(target);
    }

    fn reader(&self) -> Option<(Retained<NSWindow>, Retained<NSTextView>)> {
        if self.mode() != Mode::Read {
            return None;
        }
        Some((self.ivars().window.get()?.clone(), self.ivars().text.get()?.clone()))
    }

    fn repaint(&self) {
        if self.mode() == Mode::Read {
            self.render(true);
        }
    }

    fn ink(&self) -> style::Ink {
        Delegate::ink(self).1
    }

    fn switch_tab(&self, index: usize) {
        self.switch_to(index);
    }

    fn folder(&self) -> Option<PathBuf> {
        self.ivars().path.borrow().as_deref().and_then(|path| path.parent()).map(PathBuf::from)
    }
}

/// The chrome: what it shows, and what its controls do.
impl Delegate {
    fn sync_chrome(&self) {
        let Some(chrome) = self.ivars().chrome.get() else { return };
        let ivars = self.ivars();
        let tabs = ivars.tabs.borrow();
        let title = |path: Option<&std::path::Path>, dirty: bool| {
            let name = path.and_then(|path| path.file_name()).map_or_else(|| "Untitled".to_owned(), |name| name.to_string_lossy().into_owned());
            if dirty { format!("{name} \u{2022}") } else { name }
        };
        // A tab whose file another app changed under unsaved edits.
        let title = |path: Option<&std::path::Path>, dirty: bool, conflict: bool| {
            let name = title(path, dirty);
            if conflict { format!("\u{26A0}\u{FE0E} {name}") } else { name }
        };
        let titles = tabs
            .slots
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                if index == tabs.current {
                    title(ivars.path.borrow().as_deref(), ivars.dirty.get(), ivars.conflict.get())
                } else {
                    title(slot.path.as_deref(), slot.dirty, slot.conflict)
                }
            })
            .collect();
        chrome.set_strip(crate::chrome_layout::Strip {
            tabs: titles,
            current: tabs.current,
            mode: ivars.mode.get(),
            split: self.ivars().window.get().and_then(|window| window.contentView()).is_some_and(|view| view.bounds().size.width >= crate::split::MIN_WIDTH),
            zoom: self.zoom(),
            locked: !ivars.unlocked.get(),
            sidebar: !ivars.sidebar_hidden.get(),
        });
    }

    fn zoom(&self) -> f64 {
        let zoom = self.ivars().zoom.get();
        if zoom <= 0.0 { 100.0 } else { zoom }
    }

    /// Lay the reader out in Split's right pane, in step with the source.
    fn render_split(&self) {
        let _span = crate::perf::span("split-render");
        let Some(pane) = self.ivars().split.get() else { return };
        self.sync_assets();
        let source = self.ivars().source.borrow().clone();
        let (_, ink) = self.ink();
        let scale = self.ivars().window.get().map(|w| w.backingScaleFactor()).unwrap_or(2.0);
        let folder = self.picture_folder();
        let width = match unsafe { pane.text.textContainer() } {
            Some(container) => container.size().width - 2.0 * container.lineFragmentPadding(),
            None => 400.0,
        };
        let page = style::Page { scale, ink: &ink, folder: folder.as_deref(), width, steps: None };
        let content = {
            let _span = crate::perf::span("split-style");
            crate::pictures::deferring(true, || style::read(&source, &page))
        };
        *self.ivars().split_slots.borrow_mut() = crate::pictures::take_slots();
        self.ivars().split_again.set(false);
        self.ivars().split_busy.set(true);
        {
            let _span = crate::perf::span("split-fill");
            pane.fill(&content);
        }
        self.ivars().split_busy.set(false);
        {
            let _span = crate::perf::span("split-sync");
            self.sync_split(false);
        }
        self.draw_later(fraction_down(&pane.scroll));
    }

    /// Re-render the reader a moment after typing stops.
    fn schedule_split(&self) {
        let generation = self.ivars().split_pending.get() + 1;
        self.ivars().split_pending.set(generation);
        let this = self.retain();
        let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            if this.ivars().split_pending.get() == generation && this.mode() == Mode::Split {
                this.render_split();
            }
        });
        unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.3, false, &block);
        }
    }

    /// One pane scrolled: the other follows (the reader leads only while
    /// the pointer is over it).
    fn follow_split(&self, notification: &NSNotification) {
        if self.mode() != Mode::Split || self.ivars().split_busy.get() {
            return;
        }
        let Some(pane) = self.ivars().split.get() else { return };
        let from_reader = notification.object().is_some_and(|object| std::ptr::eq(Retained::as_ptr(&pane.scroll.contentView()) as *const AnyObject, &*object as *const AnyObject));
        let pointer_on_reader = self.ivars().window.get().is_some_and(|window| {
            let point = window.mouseLocationOutsideOfEventStream();
            let local = pane.scroll.convertPoint_fromView(point, None);
            let bounds = pane.scroll.bounds();
            !pane.scroll.isHidden() && local.x >= 0.0 && local.y >= 0.0 && local.x < bounds.size.width && local.y < bounds.size.height
        });
        if from_reader != pointer_on_reader {
            return;
        }
        self.sync_split(from_reader);
    }

    fn sync_split(&self, from_reader: bool) {
        let (Some(pane), Some(scroll), Some(text)) = (self.ivars().split.get(), self.ivars().scroll.get(), self.ivars().text.get()) else { return };
        let anchors = crate::split::anchors(&pane.text);
        self.ivars().split_busy.set(true);
        if from_reader {
            crate::split::follow((&pane.scroll, &pane.text), (scroll, text), &anchors, true);
        } else {
            crate::split::follow((scroll, text), (&pane.scroll, &pane.text), &anchors, false);
        }
        self.ivars().split_busy.set(false);
    }

    /// A link in Read: a callout's fold, a place in the note, another note,
    /// a file or a web page.
    fn follow_link(&self, target: &str) {
        if crate::cells::follow(target) {
            return;
        }
        if let Some(number) = target.strip_prefix(style::CALLOUT_LINK).and_then(|n| n.parse().ok()) {
            style::toggle_callout(number);
            self.render(true);
            return;
        }
        if let Some(fragment) = target.strip_prefix('#') {
            self.show_anchor(&percent_decode(fragment));
            return;
        }
        let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
        // The shared allowlist: web and mail links go to their apps; local
        // files open only as notes or pictures inside the note's folder or
        // workspace; every other scheme and network path is ignored.
        use smd_document::links::{classify, resolve_local, Link, LocalKind};
        let (decoded, fragment) = match classify(target) {
            Link::Web(url) | Link::Mail(url) => {
                if let Some(url) = objc2_foundation::NSURL::URLWithString(&NSString::from_str(&url)) {
                    workspace.openURL(&url);
                }
                return;
            }
            Link::Anchor(fragment) => {
                self.show_anchor(&fragment);
                return;
            }
            Link::Local { path, fragment } => (path, fragment),
            Link::Blocked => return,
        };
        let Some(folder) = self.ivars().path.borrow().as_ref().and_then(|path| path.parent().map(PathBuf::from)) else { return };
        let root = self.ivars().sidebar.get().and_then(|sidebar| sidebar.root());
        let mut roots = vec![folder.as_path()];
        roots.extend(root.as_deref());
        let mut found = resolve_local(&folder, &decoded, &roots);
        if found.is_none() && std::path::Path::new(&decoded).extension().is_none() {
            found = resolve_local(&folder, &format!("{decoded}.md"), &roots);
        }
        match found {
            Some((path, LocalKind::Note)) => {
                self.open_path(path);
                if !fragment.is_empty() {
                    self.show_anchor(&fragment);
                }
            }
            // A picture opens in its viewer (chosen by its type, never run).
            Some((path, LocalKind::Picture)) => {
                workspace.openURL(&objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())));
            }
            None => alert(
                self.mtm(),
                &format!("“{decoded}” was not opened"),
                "Links open notes and pictures in this note's folder or workspace only.",
            ),
        }
    }

    /// Scroll to the heading or equation an in-note link names.
    fn show_anchor(&self, fragment: &str) {
        let Some(text) = self.ivars().text.get() else { return };
        let Some(storage) = (unsafe { text.textStorage() }) else { return };
        let wanted = if fragment.starts_with("eq-") { fragment.to_owned() } else { style::slug(fragment) };
        let key = NSString::from_str(style::ANCHOR);
        let length = storage.length();
        let mut at = 0;
        while at < length {
            let mut span = objc2_foundation::NSRange::new(0, 0);
            let value = unsafe { storage.attribute_atIndex_effectiveRange(&key, at, &mut span) };
            if let Some(names) = value.and_then(|value| value.downcast::<NSString>().ok()) {
                if names.to_string().lines().any(|name| name == wanted) {
                    self.scroll_to(objc2_foundation::NSRange::new(span.location, 0));
                    return;
                }
            }
            at = (span.location + span.length).max(at + 1);
        }
    }

    /// Scroll the `index`th heading (as Contents lists them) to the top.
    fn show_heading(&self, index: usize) {
        let (Some(text), Some(scroll)) = (self.ivars().text.get(), self.ivars().scroll.get()) else { return };
        let Some(storage) = (unsafe { text.textStorage() }) else { return };
        let range = match self.mode() {
            Mode::Read => {
                let key = NSString::from_str(style::HEADING);
                let length = storage.length();
                let mut at = 0;
                let mut found = None;
                while at < length {
                    let mut span = objc2_foundation::NSRange::new(0, 0);
                    let value = unsafe { storage.attribute_atIndex_effectiveRange(&key, at, &mut span) };
                    if let Some(number) = value.and_then(|value| value.downcast::<objc2_foundation::NSNumber>().ok()) {
                        if number.as_usize() == index {
                            found = Some(span);
                            break;
                        }
                    }
                    at = (span.location + span.length).max(at + 1);
                }
                found
            }
            _ => {
                let source = self.ivars().source.borrow();
                heading_line(&source, index).map(|offset| objc2_foundation::NSRange::new(source[..offset].encode_utf16().count(), 0))
            }
        };
        let Some(range) = range else { return };
        self.scroll_to(range);
    }

    /// Put `range`'s line at the top of the page.
    fn scroll_to(&self, range: objc2_foundation::NSRange) {
        let (Some(text), Some(scroll)) = (self.ivars().text.get(), self.ivars().scroll.get()) else { return };
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut()) };
        let line = layout.boundingRectForGlyphRange_inTextContainer(objc2_foundation::NSRange::new(glyphs.location, 1), &container);
        let clip = scroll.contentView();
        let top = (line.origin.y + text.textContainerInset().height - 12.0).max(0.0);
        let room = (text.frame().size.height - clip.bounds().size.height).max(0.0);
        clip.scrollToPoint(NSPoint::new(clip.bounds().origin.x, top.min(room)));
        scroll.reflectScrolledClipView(&clip);
        text.setSelectedRange(objc2_foundation::NSRange::new(range.location, 0));
    }

    fn open_search(&self) {
        self.open_search_for(None);
    }

    /// Show "Search across notes" over the window, for the sidebar's folder
    /// (or the open note's).
    fn open_search_for(&self, words: Option<&str>) {
        let Some(window) = self.ivars().window.get() else { return };
        let Some(content) = window.contentView() else { return };
        let panel = self.ivars().search_panel.get_or_init(|| {
            let this = self.retain();
            crate::search_panel::Panel::new(self.mtm(), content.bounds(), move |ask| this.search_answer(ask))
        });
        if unsafe { panel.superview() }.is_none() {
            panel.setFrame(content.bounds());
            content.addSubview(panel);
        }
        let root = self
            .ivars()
            .sidebar
            .get()
            .and_then(|sidebar| sidebar.root())
            .or_else(|| self.ivars().path.borrow().as_deref().and_then(|path| path.parent()).map(Path::to_path_buf));
        panel.show(root, self.ink().1, words);
    }

    fn search_answer(&self, ask: crate::search_panel::Ask) {
        if let Some(panel) = self.ivars().search_panel.get() {
            panel.removeFromSuperview();
        }
        let hit = match ask {
            crate::search_panel::Ask::Close => None,
            crate::search_panel::Ask::Open(hit) => Some(hit),
        };
        let Some(text) = self.ivars().text.get() else { return };
        if let Some(window) = self.ivars().window.get() {
            window.makeFirstResponder(Some(text));
        }
        let Some(hit) = hit else { return };
        self.open_path(hit.path.clone());
        if hit.line == 0 {
            return;
        }
        let shown = text.string().to_string();
        if let Some((start, length)) = crate::search::locate(&shown, &hit.matched, hit.nth) {
            let range = objc2_foundation::NSRange::new(start, length);
            text.setSelectedRange(range);
            text.scrollRangeToVisible(range);
            text.showFindIndicatorForRange(range);
        }
    }

    /// GTK's reading column: 90% of the pane less its gutters, centred.
    fn apply_margins(&self) {
        let (Some(scroll), Some(text)) = (self.ivars().scroll.get(), self.ivars().text.get()) else { return };
        // Source runs the pane's width, as GTK's code editor.
        let margin = match self.mode() {
            Mode::Source | Mode::Split => 24.0,
            _ => crate::chrome_layout::reading_margin(scroll.contentSize().width, crate::reading::width(&self.ivars().appearance.borrow())),
        };
        let padding = unsafe { text.textContainer() }.map_or(5.0, |container| container.lineFragmentPadding());
        let inset = text.textContainerInset();
        if (inset.width - (margin - padding)).abs() >= 0.5 {
            text.setTextContainerInset(NSSize::new((margin - padding).max(0.0), inset.height));
        }
    }

    /// The zoom magnifies the page as a whole (GTK's, like a PDF viewer's):
    /// the text keeps its width and scrolls sideways when larger.
    fn apply_zoom(&self) {
        let (Some(scroll), Some(text)) = (self.ivars().scroll.get(), self.ivars().text.get()) else { return };
        let zoom = self.zoom() / 100.0;
        let shown = scroll.contentSize().width;
        self.apply_margins();
        if (zoom - 1.0).abs() < 1e-6 && (scroll.magnification() - 1.0).abs() < 1e-6 {
            return;
        }
        scroll.setAllowsMagnification(true);
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        let width = if zoom >= 1.0 { shown } else { shown / zoom };
        let height = text.frame().size.height;
        text.setFrameSize(NSSize::new(width, height));
        scroll.setHasHorizontalScroller(zoom > 1.0);
        let clip = scroll.contentView();
        let mut origin = clip.bounds().origin;
        scroll.setMagnification(zoom);
        if !self.ivars().unlocked.get() {
            // Locked to the centre: the page's middle stays in the middle.
            origin.x = ((width - clip.bounds().size.width) / 2.0).max(0.0);
            clip.scrollToPoint(origin);
            scroll.reflectScrolledClipView(&clip);
        }
    }

    fn chrome_command(&self, command: crate::chrome_layout::Command, at: NSRect) {
        use crate::chrome_layout::Command;
        match command {
            Command::Sidebar => {
                let hidden = !self.ivars().sidebar_hidden.get();
                self.ivars().sidebar_hidden.set(hidden);
                self.layout_sidebar();
            }
            Command::OpenFolder => unsafe { msg_send![self, openFolder: None::<&AnyObject>] },
            Command::OpenNote => unsafe { msg_send![self, openDocument: None::<&AnyObject>] },
            Command::Save => unsafe { msg_send![self, saveDocument: None::<&AnyObject>] },
            Command::Undo | Command::Redo => {
                if let Some(manager) = self.ivars().text.get().and_then(|text| text.undoManager()) {
                    if command == Command::Undo {
                        manager.undo();
                    } else {
                        manager.redo();
                    }
                }
            }
            Command::Find => self.find(crate::find_bar::Action::Open),
            Command::Share => self.share(at),
            Command::More => self.more_menu(at),
            Command::Export => self.export_menu(at),
            Command::Settings => self.open_settings(),
            Command::Tab(index) => self.switch_to(index),
            Command::CloseTab(index) => {
                self.switch_to(index);
                self.close_current();
            }
            Command::DragTab(index) => self.drag_tab(index, at),
            Command::NewTab => unsafe { msg_send![self, newDocument: None::<&AnyObject>] },
            Command::Mode(mode) => self.set_mode(mode),
            Command::Zoom(zoom) => {
                self.ivars().zoom.set(zoom.clamp(crate::chrome_layout::ZOOM_MIN, crate::chrome_layout::ZOOM_MAX));
                self.apply_zoom();
                self.sync_chrome();
            }
            Command::ZoomReset => {
                self.ivars().zoom.set(100.0);
                self.apply_zoom();
                self.sync_chrome();
            }
            Command::Fullscreen => {
                if let Some(window) = self.ivars().window.get() {
                    window.toggleFullScreen(None);
                }
            }
            Command::Lock => {
                self.ivars().unlocked.set(!self.ivars().unlocked.get());
                let _ = crate::theme::save("centerLock", json!(!self.ivars().unlocked.get()));
                self.apply_zoom();
                self.sync_chrome();
            }
        }
    }

    /// A menu under a chrome control.
    fn chrome_menu(&self, at: NSRect, items: &[(&str, Option<Sel>)]) {
        let Some(chrome) = self.ivars().chrome.get() else { return };
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        for (title, action) in items {
            if title.is_empty() {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                continue;
            }
            let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), *action, ns_string!("")) };
            let target: &AnyObject = self;
            match action {
                Some(_) => unsafe { item.setTarget(Some(target)) },
                None => item.setEnabled(false),
            }
            menu.addItem(&item);
        }
        let view: &NSView = chrome;
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(at.origin.x, at.origin.y + at.size.height + 4.0), Some(view));
    }

    fn export_menu(&self, at: NSRect) {
        self.chrome_menu(at, &[
            ("PDF…", Some(sel!(exportPDF:))),
            ("Obsidian (ZIP)…", Some(sel!(exportObsidian:))),
            ("Reze note (.smd)…", Some(sel!(exportPortable:))),
        ]);
    }

    /// Less frequent note actions, and the note's counts (GTK's ⋮ menu).
    fn more_menu(&self, at: NSRect) {
        let source = self.ivars().source.borrow().clone();
        let words = source.split_whitespace().count();
        let characters = source.chars().filter(|c| !c.is_whitespace()).count();
        let minutes = words.div_ceil(200).max(1);
        let stats = format!("{words} words · {characters} characters · {minutes} min read");
        self.chrome_menu(at, &[
            ("New note", Some(sel!(newDocument:))),
            ("Save as…", Some(sel!(saveDocumentAs:))),
            ("", None),
            (stats.as_str(), None),
        ]);
    }

    /// Share the note through macOS (Mail, Messages, AirDrop…).
    fn share(&self, at: NSRect) {
        let Some(chrome) = self.ivars().chrome.get() else { return };
        let item: Retained<AnyObject> = match self.ivars().path.borrow().as_ref() {
            Some(path) => Retained::into_super(Retained::into_super(objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())))),
            None => Retained::into_super(Retained::into_super(NSString::from_str(&self.ivars().source.borrow()))),
        };
        let items = NSArray::from_retained_slice(&[item]);
        let picker = unsafe { objc2_app_kit::NSSharingServicePicker::initWithItems(objc2_app_kit::NSSharingServicePicker::alloc(), &items) };
        picker.showRelativeToRect_ofView_preferredEdge(at, chrome, objc2_foundation::NSRectEdge::MaxY);
    }

    /// For the probe: click a chrome control, through the window as a
    /// person's click arrives.
    fn probe_click(&self, name: &str) {
        use crate::chrome_layout::Command;
        if let Some(target) = name.strip_prefix("link:") {
            return self.probe_click_link(target);
        }
        let command = match name {
            "settings" => Command::Settings,
            "export" => Command::Export,
            "more" => Command::More,
            "sidebar" => Command::Sidebar,
            "lock" => Command::Lock,
            "new" => Command::NewTab,
            "zoom" => Command::Zoom(self.zoom()),
            _ => match name.strip_prefix("mode:").and_then(|m| m.parse().ok()) {
                Some(mode) => Command::Mode(mode),
                None => match name.strip_prefix("tab:").and_then(|m| m.parse().ok()) {
                    Some(tab) => Command::Tab(tab),
                    None => return eprintln!("reze-probe click {name}: unknown"),
                },
            },
        };
        let (Some(chrome), Some(window)) = (self.ivars().chrome.get(), self.ivars().window.get()) else { return };
        let Some(point) = chrome.locate(command) else { return eprintln!("reze-probe click {name}: not shown") };
        let app = NSApplication::sharedApplication(self.mtm());
        for kind in [objc2_app_kit::NSEventType::LeftMouseDown, objc2_app_kit::NSEventType::LeftMouseUp] {
            if let Some(event) = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                point,
                objc2_app_kit::NSEventModifierFlags::empty(),
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            ) {
                app.postEvent_atStart(&event, false);
            }
        }
        eprintln!("reze-probe click {name} at {:.0},{:.0}", point.x, point.y);
    }
}

impl Delegate {
    /// For the probe: a real click on the first text in Read linking to
    /// `target`, through the page's click monitor.
    fn probe_click_link(&self, target: &str) {
        let (Some(text), Some(window)) = (self.ivars().text.get(), self.ivars().window.get()) else { return };
        let (Some(storage), Some(layout), Some(container)) = (unsafe { text.textStorage() }, unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let length = storage.length();
        let mut at = 0;
        let mut found = None;
        while at < length {
            let mut span = objc2_foundation::NSRange::new(0, 0);
            let value = unsafe { storage.attribute_atIndex_effectiveRange(objc2_app_kit::NSLinkAttributeName, at, &mut span) };
            if value.and_then(|value| value.downcast::<NSString>().ok()).is_some_and(|link| link.to_string() == target) {
                found = Some(span);
                break;
            }
            at = (span.location + span.length).max(at + 1);
        }
        let Some(span) = found else { return eprintln!("reze-probe click link:{target}: not found") };
        layout.ensureLayoutForTextContainer(&container);
        let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(objc2_foundation::NSRange::new(span.location, 1), std::ptr::null_mut()) };
        let rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
        let origin = text.textContainerOrigin();
        let inside = NSPoint::new(rect.origin.x + origin.x + rect.size.width / 2.0, rect.origin.y + origin.y + rect.size.height / 2.0);
        text.scrollRangeToVisible(span);
        let point = text.convertPoint_toView(inside, None);
        let app = NSApplication::sharedApplication(self.mtm());
        for kind in [objc2_app_kit::NSEventType::LeftMouseDown, objc2_app_kit::NSEventType::LeftMouseUp] {
            if let Some(event) = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                point,
                objc2_app_kit::NSEventModifierFlags::empty(),
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            ) {
                app.postEvent_atStart(&event, false);
            }
        }
        eprintln!("reze-probe click link:{target} at {:.0},{:.0}", point.x, point.y);
    }
}

/// Where the `index`th heading's line starts in `source` (ATX headings
/// outside fences, as the Contents list counts them).
fn heading_line(source: &str, index: usize) -> Option<usize> {
    let mut fence: Option<char> = None;
    let mut count = 0;
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let mark = trimmed.chars().next();
        if let Some(open) = fence {
            if trimmed.starts_with(&open.to_string().repeat(3)) {
                fence = None;
            }
        } else if matches!(mark, Some('`' | '~')) && trimmed.starts_with(&mark.unwrap().to_string().repeat(3)) {
            fence = mark;
        } else {
            let hashes = trimmed.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t']) {
                if count == index {
                    return Some(offset);
                }
                count += 1;
            }
        }
        offset += line.len();
    }
    None
}

/// The first window's frame inside the screen's visible area (menu bar and
/// Dock excluded): 88% wide up to 1680 points, 90% tall, centred.
fn first_frame(visible: NSRect) -> NSRect {
    let width = (visible.size.width * 0.88).min(1680.0).max(640.0_f64.min(visible.size.width));
    let height = (visible.size.height * 0.90).max(420.0_f64.min(visible.size.height));
    NSRect::new(
        NSPoint::new(
            visible.origin.x + (visible.size.width - width) / 2.0,
            visible.origin.y + (visible.size.height - height) / 2.0,
        ),
        NSSize::new(width, height),
    )
}

/// Python cells (`crate::cells`): Read paints again when one starts or
/// ends; "Set up Python" opens Settings › Python.
impl Delegate {
    fn cell_event(&self, event: crate::cells::Event) {
        match event {
            crate::cells::Event::Repaint => match self.mode() {
                Mode::Read => self.render(true),
                Mode::Split => self.render_split(),
                _ => {}
            },
            crate::cells::Event::Settings => {
                self.open_settings();
                crate::python_settings::show();
            }
        }
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;

    #[test]
    fn the_first_window_fills_most_of_the_screen_centred() {
        let visible = NSRect::new(NSPoint::new(0.0, 70.0), NSSize::new(1920.0, 985.0));
        let frame = first_frame(visible);
        assert!((frame.size.width - 1680.0).abs() < 0.5);
        assert!((frame.size.height - 886.5).abs() < 0.5);
        assert!((frame.origin.x - 120.0).abs() < 0.5);
        assert!((frame.origin.y - (70.0 + 49.25)).abs() < 0.5);
        let laptop = first_frame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 870.0)));
        assert!((laptop.size.width - 1267.2).abs() < 0.5);
        let tiny = first_frame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(600.0, 400.0)));
        assert!(tiny.size.width <= 600.0 && tiny.size.height <= 400.0);
    }
}

impl Delegate {
    /// The find bar over the note (`crate::find_bar`).
    fn find(&self, action: crate::find_bar::Action) {
        let (Some(scroll), Some(text)) = (self.ivars().scroll.get(), self.ivars().text.get()) else { return };
        crate::find_bar::act(scroll, text, self.ink().1, action);
    }

    /// The reading font and centre lock as saved.
    fn reading_loaded(&self) {
        let value = self.ivars().appearance.borrow().clone();
        crate::reading::apply(&value);
        self.ivars().unlocked.set(!crate::reading::center_lock(&value));
    }

    /// Settings changed the reading font or width.
    /// Settings (one window for all) changed the reading font or width:
    /// every window lays its note out again.
    fn reading_changed(&self) {
        let saved = crate::theme::load();
        crate::reading::apply(&saved);
        for window in windows::all() {
            *window.ivars().appearance.borrow_mut() = saved.clone();
            window.apply_zoom();
            window.render(true);
            if window.mode() == Mode::Split {
                window.layout_sidebar();
            }
        }
    }
}
