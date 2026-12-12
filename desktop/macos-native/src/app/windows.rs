//! Several windows in one Reze, as GTK's: New window (⌘N), tabs that drag
//! to another place in the strip, into another window or out into a new
//! window of their own, "Move tab to new window", and every window's tabs
//! and unsaved words kept for the next launch (`crate::session`).
//!
//! Each window has its own `Delegate`. The first one is also the
//! application's delegate; when its window closes, another window's
//! delegate takes that role, so the menus always reach a live window.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSEventType, NSImage, NSImageView, NSWindow};
use objc2_foundation::{NSPoint, NSRect};

use super::{Delegate, Mode};
use crate::session;

thread_local! {
    /// Every open window's delegate, oldest first.
    static WINDOWS: RefCell<Vec<Retained<Delegate>>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn register(delegate: &Delegate) {
    WINDOWS.with(|all| all.borrow_mut().push(delegate.retain()));
}

/// Every open window's delegate, oldest first.
pub(super) fn all() -> Vec<Retained<Delegate>> {
    WINDOWS.with(|all| all.borrow().clone())
}

fn same(a: &Delegate, b: &Delegate) -> bool {
    std::ptr::eq(a, b)
}

/// The "Open Recent" menu, wherever the menu bar keeps it.
pub(super) fn recent_menu(mtm: objc2::MainThreadMarker) -> Option<Retained<objc2_app_kit::NSMenu>> {
    let bar = NSApplication::sharedApplication(mtm).mainMenu()?;
    let file = bar.itemWithTitle(objc2_foundation::ns_string!("File"))?.submenu()?;
    file.itemWithTitle(objc2_foundation::ns_string!("Open Recent"))?.submenu()
}

/// Keep every window's tabs and unsaved words (a moment after a change).
pub(super) fn write_session() {
    let windows: Vec<session::Window> = all().iter().map(|delegate| delegate.session_window()).collect();
    session::write(&windows);
}

impl Delegate {
    /// The window in front: the key one, else the main one, else the newest.
    pub(super) fn front(&self) -> Retained<Delegate> {
        let windows = all();
        let shown = |pick: fn(&NSWindow) -> bool| {
            windows.iter().find(|delegate| delegate.ivars().window.get().is_some_and(|window| pick(window))).cloned()
        };
        shown(|window| window.isKeyWindow())
            .or_else(|| shown(|window| window.isMainWindow()))
            .or_else(|| windows.last().cloned())
            .unwrap_or_else(|| self.retain())
    }

    /// A new window beside this one, empty, in front.
    pub(super) fn open_window(&self) -> Retained<Delegate> {
        let next = Delegate::new(self.mtm());
        register(&next);
        next.build();
        next.watch_disk();
        if let (Some(from), Some(to)) = (self.ivars().window.get(), next.ivars().window.get()) {
            // Cascaded from this one, its size.
            let frame = from.frame();
            to.setFrame_display(NSRect::new(frame.origin, frame.size), false);
            to.setFrameTopLeftPoint(NSPoint::new(frame.origin.x + 28.0, frame.origin.y + frame.size.height - 28.0));
            next.sync_chrome();
        }
        next
    }

    /// File › New Window: a window holding one Untitled note, as GTK's.
    pub(super) fn new_window(&self) -> Retained<Delegate> {
        let next = self.open_window();
        next.set_mode(Mode::Live as u8);
        if let (Some(window), Some(text)) = (next.ivars().window.get(), next.ivars().text.get()) {
            window.makeFirstResponder(Some(text));
        }
        write_session();
        next
    }

    /// The window's tabs as the session keeps them.
    fn session_window(&self) -> session::Window {
        let ivars = self.ivars();
        let tabs = ivars.tabs.borrow();
        let entries = tabs
            .slots
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                if index == tabs.current {
                    session::Tab { path: ivars.path.borrow().clone(), draft: ivars.dirty.get().then(|| ivars.source.borrow().clone()) }
                } else {
                    session::Tab { path: slot.path.clone(), draft: slot.dirty.then(|| slot.source.clone()) }
                }
            })
            .collect();
        session::Window { tabs: entries, active: tabs.current }
    }

    /// The person has decided about every unsaved tab (saved or let go):
    /// nothing is left to ask about or keep as a draft.
    pub(super) fn let_go(&self) {
        self.ivars().dirty.set(false);
        for slot in self.ivars().tabs.borrow_mut().slots.iter_mut() {
            slot.dirty = false;
        }
    }

    /// The window closed (its tabs were asked about). The last window's tabs
    /// stay for the next launch; another window takes over the menus.
    pub(super) fn window_closed(&self) {
        let others: Vec<Retained<Delegate>> = all().into_iter().filter(|other| !same(other, self)).collect();
        if others.is_empty() {
            return;
        }
        WINDOWS.with(|list| list.borrow_mut().retain(|other| !same(other, self)));
        // Its notes were asked about; nothing of them stays behind.
        let _ = self.park();
        *self.ivars().tabs.borrow_mut() = crate::tabs::Tabs::default();
        let app = NSApplication::sharedApplication(self.mtm());
        let delegating = app.delegate().is_some_and(|delegate| std::ptr::eq(Retained::as_ptr(&delegate).cast::<u8>(), (self as *const Delegate).cast()));
        if delegating {
            if let Some(next) = others.last() {
                app.setDelegate(Some(ProtocolObject::from_ref(&**next)));
            }
        }
        write_session();
    }

    /// Bring back the last session's windows, tabs and unsaved words (or,
    /// from an older Reze, its drafts).
    pub(super) fn restore_session(&self) {
        let mut windows = session::read();
        if windows.is_empty() {
            windows = session::from_drafts(crate::drafts::read());
        }
        crate::drafts::write(&[]);
        let mut target = self.retain();
        for (number, saved) in windows.into_iter().enumerate() {
            if number > 0 {
                target = target.open_window();
            }
            let mut places = Vec::new();
            for tab in saved.tabs {
                if target.restore_tab(tab) {
                    places.push(target.ivars().tabs.borrow().current);
                }
            }
            if let Some(&place) = places.get(saved.active).or(places.last()) {
                target.switch_to(place);
            }
            if let Some(window) = target.ivars().window.get() {
                window.makeKeyAndOrderFront(None);
            }
        }
        write_session();
    }

    /// One saved tab back; false when there is nothing left of it.
    fn restore_tab(&self, tab: session::Tab) -> bool {
        let ivars = self.ivars();
        let untitled = tab.path.is_none();
        match (tab.path, tab.draft) {
            (Some(path), draft) if path.is_file() => {
                self.open_path(path);
                let Some(text) = draft else { return true };
                if *ivars.source.borrow() == text {
                    return true;
                }
                *ivars.source.borrow_mut() = text;
            }
            // Its file is gone: the words are kept as an Untitled note.
            (_, Some(text)) => {
                let blank = ivars.path.borrow().is_none() && !ivars.dirty.get() && ivars.tabs.borrow().slots.len() == 1;
                if blank {
                    *ivars.source.borrow_mut() = text;
                } else {
                    self.new_tab(None, text, None);
                }
            }
            (_, None) => return false,
        }
        if untitled {
            // Its pictures still wait in the new-note folder for its first
            // save, as before the restart.
            self.hold_restored_pictures();
        }
        ivars.dirty.set(true);
        self.update_title();
        self.show();
        true
    }

    /// Take tab `index` out of this window (the next one shows instead).
    fn take_tab(&self, index: usize) -> Option<crate::tabs::Parked> {
        let (count, current) = {
            let tabs = self.ivars().tabs.borrow();
            (tabs.slots.len(), tabs.current)
        };
        if index >= count {
            return None;
        }
        if index != current {
            let mut tabs = self.ivars().tabs.borrow_mut();
            let parked = tabs.slots.remove(index);
            if index < current {
                tabs.current -= 1;
            }
            drop(tabs);
            self.refresh_tabs();
            return Some(parked);
        }
        let parked = self.park();
        if count == 1 {
            return Some(parked);
        }
        let next = {
            let mut tabs = self.ivars().tabs.borrow_mut();
            tabs.slots.remove(index);
            let next = index.min(tabs.slots.len() - 1);
            tabs.current = next;
            std::mem::take(&mut tabs.slots[next])
        };
        self.unpark(next);
        Some(parked)
    }

    /// Show `tab` here, before tab `before`. A blank, untouched page gives way.
    fn adopt_tab(&self, tab: crate::tabs::Parked, before: usize) {
        let blank = self.ivars().path.borrow().is_none() && !self.ivars().dirty.get() && self.ivars().tabs.borrow().slots.len() == 1;
        if !blank {
            let parked = self.park();
            let mut tabs = self.ivars().tabs.borrow_mut();
            let current = tabs.current;
            tabs.slots[current] = parked;
            let at = before.min(tabs.slots.len());
            tabs.slots.insert(at, crate::tabs::Parked::default());
            tabs.current = at;
        }
        self.unpark(tab);
        self.sync_sidebar();
    }

    /// The path tab `index` shows.
    fn tab_path(&self, index: usize) -> Option<std::path::PathBuf> {
        let tabs = self.ivars().tabs.borrow();
        if index == tabs.current {
            self.ivars().path.borrow().clone()
        } else {
            tabs.slots.get(index).and_then(|slot| slot.path.clone())
        }
    }

    /// Move tab `from` to before tab `before` in this window's strip.
    pub(super) fn reorder_tab(&self, from: usize, before: usize) {
        let mut tabs = self.ivars().tabs.borrow_mut();
        let count = tabs.slots.len();
        if from >= count {
            return;
        }
        let to = before.min(count) - usize::from(from < before.min(count));
        if to == from {
            return;
        }
        let slot = tabs.slots.remove(from);
        tabs.slots.insert(to, slot);
        let current = tabs.current;
        tabs.current = if current == from {
            to
        } else if from < current && to >= current {
            current - 1
        } else if from > current && to <= current {
            current + 1
        } else {
            current
        };
        drop(tabs);
        self.refresh_tabs();
    }

    /// Window › Move Tab Left / Right.
    pub(super) fn shift_tab(&self, step: isize) {
        let (count, current) = {
            let tabs = self.ivars().tabs.borrow();
            (tabs.slots.len() as isize, tabs.current as isize)
        };
        let to = current + step;
        if (0..count).contains(&to) {
            let before = if step > 0 { to + 1 } else { to };
            self.reorder_tab(current as usize, before as usize);
        }
    }

    /// Move tab `index` into `destination` before its tab `before`; this
    /// window closes when that was its last tab.
    pub(super) fn move_tab(&self, index: usize, destination: &Delegate, before: usize) -> bool {
        if same(self, destination) {
            self.reorder_tab(index, before);
            return true;
        }
        if let Some(path) = self.tab_path(index) {
            let open = destination.ivars().tabs.borrow().find(&path, destination.ivars().path.borrow().as_deref()).is_some();
            if open {
                super::alert(self.mtm(), "This note is already open in the destination window.", "Switch to that window to see it.");
                return false;
            }
        }
        let emptied = self.ivars().tabs.borrow().slots.len() == 1;
        let Some(tab) = self.take_tab(index) else { return false };
        destination.adopt_tab(tab, before);
        if let Some(window) = destination.ivars().window.get() {
            window.makeKeyAndOrderFront(None);
        }
        if emptied {
            if let Some(window) = self.ivars().window.get() {
                window.close();
            }
        }
        write_session();
        true
    }

    /// Tab `index` into a window of its own, its top-left corner at `at`
    /// (on screen) when given. A window's only tab stays where it is.
    pub(super) fn detach_tab(&self, index: usize, at: Option<NSPoint>) -> Option<Retained<Delegate>> {
        if self.ivars().tabs.borrow().slots.len() < 2 {
            return None;
        }
        let tab = self.take_tab(index)?;
        let next = self.open_window();
        next.unpark(tab);
        next.sync_sidebar();
        if let (Some(window), Some(at)) = (next.ivars().window.get(), at) {
            window.setFrameTopLeftPoint(at);
        }
        if let Some(window) = next.ivars().window.get() {
            window.makeKeyAndOrderFront(None);
        }
        write_session();
        Some(next)
    }

    /// A tab pulled out of the strip: it follows the pointer until let go,
    /// then lands in a strip (this window's or another's), in another
    /// window, or out in a new window of its own, as GTK's tabs do.
    pub(super) fn drag_tab(&self, index: usize, pill: NSRect) {
        let (Some(window), Some(chrome)) = (self.ivars().window.get(), self.ivars().chrome.get()) else { return };
        let mtm = self.mtm();
        // The pill's picture, under the pointer while it moves.
        let ghost = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), pill.size),
                objc2_app_kit::NSWindowStyleMask::Borderless,
                objc2_app_kit::NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { ghost.setReleasedWhenClosed(false) };
        if let Some(rep) = chrome.bitmapImageRepForCachingDisplayInRect(pill) {
            chrome.cacheDisplayInRect_toBitmapImageRep(pill, &rep);
            let image = NSImage::initWithSize(NSImage::alloc(), pill.size);
            image.addRepresentation(&rep);
            ghost.setContentView(Some(&NSImageView::imageViewWithImage(&image, mtm)));
        }
        ghost.setOpaque(false);
        ghost.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
        ghost.setHasShadow(true);
        ghost.setAlphaValue(0.9);
        ghost.setIgnoresMouseEvents(true);
        ghost.setLevel(objc2_app_kit::NSPopUpMenuWindowLevel);
        let pill_on_screen = window.convertRectToScreen(chrome.convertRect_toView(pill, None));
        let start = NSEvent::mouseLocation();
        let grab = if pill_on_screen.size.width > 0.0 && start.x >= pill_on_screen.origin.x && start.x <= pill_on_screen.origin.x + pill_on_screen.size.width {
            NSPoint::new(start.x - pill_on_screen.origin.x, start.y - pill_on_screen.origin.y)
        } else {
            NSPoint::new(pill.size.width / 2.0, pill.size.height / 2.0)
        };
        let place = |point: NSPoint| ghost.setFrameOrigin(NSPoint::new(point.x - grab.x, point.y - grab.y));
        let app = NSApplication::sharedApplication(mtm);
        let mut point = start;
        let mut shown = false;
        loop {
            let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp,
                Some(&objc2_foundation::NSDate::distantFuture()),
                unsafe { objc2_app_kit::NSEventTrackingRunLoopMode },
                true,
            ) else {
                break;
            };
            point = match event.window(mtm) {
                Some(from) => from.convertPointToScreen(event.locationInWindow()),
                None => event.locationInWindow(),
            };
            if event.r#type() == NSEventType::LeftMouseUp {
                break;
            }
            place(point);
            if !shown {
                ghost.orderFront(None);
                shown = true;
            }
        }
        ghost.orderOut(None);
        self.drop_tab(index, point, ghost.windowNumber());
    }

    /// Where a dragged tab lands, `point` on screen.
    fn drop_tab(&self, index: usize, point: NSPoint, ghost: isize) {
        let number = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(point, ghost.max(0), self.mtm());
        let under = all().into_iter().find(|delegate| delegate.ivars().window.get().is_some_and(|window| window.windowNumber() == number && window.isVisible()));
        match under {
            Some(destination) => {
                let (Some(window), Some(chrome)) = (destination.ivars().window.get(), destination.ivars().chrome.get()) else { return };
                let strip = chrome.drop_index(window.convertPointFromScreen(point));
                if same(&destination, self) {
                    if let Some(before) = strip {
                        self.reorder_tab(index, before);
                        eprintln!("reze-probe tab {index} moved before {before}");
                    }
                } else {
                    let before = strip.unwrap_or_else(|| destination.ivars().tabs.borrow().slots.len());
                    if self.move_tab(index, &destination, before) {
                        eprintln!("reze-probe tab {index} moved to another window before {before}");
                    }
                }
            }
            None => {
                // Off every Reze window: a window of its own, where it fell.
                let at = NSPoint::new(point.x - 40.0, point.y + 20.0);
                if self.detach_tab(index, Some(at)).is_some() {
                    eprintln!("reze-probe tab {index} detached to a new window");
                }
            }
        }
    }

    /// For the probe: drag tab `index` by (`dx`, `dy`) points (right, up)
    /// with real mouse events through the window, as a person would.
    pub(super) fn probe_drag_tab(&self, index: usize, dx: f64, dy: f64) {
        let (Some(chrome), Some(window)) = (self.ivars().chrome.get(), self.ivars().window.get()) else { return };
        let Some(from) = chrome.locate(crate::chrome_layout::Command::Tab(index)) else { return eprintln!("reze-probe drag tab {index}: not shown") };
        let from = NSPoint::new(from.x - 20.0, from.y);
        let app = NSApplication::sharedApplication(self.mtm());
        let post = |kind: NSEventType, at: NSPoint| {
            if let Some(event) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                at,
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
        };
        post(NSEventType::LeftMouseDown, from);
        for step in 1..=8 {
            let t = f64::from(step) / 8.0;
            post(NSEventType::LeftMouseDragged, NSPoint::new(from.x + dx * t, from.y + dy * t));
        }
        post(NSEventType::LeftMouseUp, NSPoint::new(from.x + dx, from.y + dy));
        eprintln!("reze-probe drag tab {index} by {dx},{dy}");
    }

    /// For the probe: what each window shows.
    pub(super) fn probe_windows(&self) {
        for (number, delegate) in all().iter().enumerate() {
            let titles: Vec<String> = delegate.session_window().tabs.iter().map(|tab| tab.path.as_ref().and_then(|path| path.file_name()).map_or("Untitled".into(), |name| name.to_string_lossy().into_owned())).collect();
            eprintln!("reze-probe window {number}: {titles:?}");
        }
    }
}
