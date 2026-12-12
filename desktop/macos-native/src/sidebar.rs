//! The sidebar, drawn as the GTK app's drawer: "Your files" over a
//! Folder / Contents switch; in Folder, the folder's name with a step up,
//! a filter, "Search across notes" and the notes as pill rows; in Contents,
//! the open note's headings. "New window" sits at the foot.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBezierPath, NSColor, NSControlTextEditingDelegate, NSEvent, NSFont, NSOutlineView,
    NSOutlineViewDataSource, NSOutlineViewDelegate, NSResponder, NSScrollView, NSTableColumn, NSTableRowView,
    NSTableViewDataSource, NSTableViewDelegate, NSTableViewSelectionHighlightStyle, NSTableViewStyle, NSTextField,
    NSTextFieldDelegate, NSView,
};
use objc2_foundation::{
    ns_string, NSIndexSet, NSInteger, NSNotification, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString,
};

use crate::chrome::{draw_text, icon, manrope, mix, outline, round, width};
use crate::style::Ink;
use crate::workspace::Entry;

/// The drawer's width, its right border included (GTK's).
pub const WIDTH: f64 = 264.0;

/// Rows: GTK's 40-point pills, a point apart.
const ROW: f64 = 42.0;

thread_local! {
    /// The palette the sidebar paints in.
    static INK: RefCell<Option<Ink>> = const { RefCell::new(None) };
}

fn with_ink<R>(paint: impl FnOnce(&Ink) -> R) -> Option<R> {
    INK.with(|ink| ink.borrow().as_ref().map(paint))
}

fn scale_of(view: &NSView) -> f64 {
    view.window().map_or(2.0, |window| window.backingScaleFactor())
}

// ---- Layout ---------------------------------------------------------------

/// Where the drawer's own controls sit, from the top of a pane `width`
/// wide and `height` tall.
struct Spots {
    folder_pill: NSRect,
    contents_pill: NSRect,
    up: NSRect,
    filter: NSRect,
    search: NSRect,
    list: NSRect,
    new_window: NSRect,
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn pill_font() -> Retained<NSFont> {
    manrope(15.0, 650.0)
}

fn spots(width: f64, height: f64, contents: bool) -> Spots {
    let inner = width - 1.0;
    let folder = crate::chrome::width("Folder", &pill_font()).ceil() + 38.0;
    let contents_width = crate::chrome::width("Contents", &pill_font()).ceil() + 38.0;
    let top = if contents { 104.0 } else { 264.0 };
    let foot = height - 58.0;
    Spots {
        folder_pill: rect(14.0, 60.0, folder, 32.0),
        contents_pill: rect(14.0 + folder + 4.0, 60.0, contents_width, 32.0),
        up: rect(10.0, 115.0, 32.0, 32.0),
        filter: rect(10.0, 159.0, inner - 20.0, 46.0),
        search: rect(10.0, 216.0, inner - 20.0, 40.0),
        list: rect(10.0, top, inner - 20.0, (foot - top).max(0.0)),
        new_window: rect(13.0, height - 50.0, inner - 26.0, 40.0),
    }
}

fn inside(r: NSRect, point: NSPoint) -> bool {
    point.x >= r.origin.x && point.x < r.origin.x + r.size.width && point.y >= r.origin.y && point.y < r.origin.y + r.size.height
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Spot {
    Folder,
    Contents,
    Up,
    Search,
    NewWindow,
}

// ---- The tree -------------------------------------------------------------

struct Node {
    item: Retained<NSString>,
    label: String,
    children: Vec<usize>,
    folder: bool,
    /// A heading's level in Contents (0 for files and folders).
    level: u8,
}

#[derive(Default)]
pub struct TreeState {
    nodes: RefCell<Vec<Node>>,
    roots: RefCell<Vec<usize>>,
    /// The rows shown under each node (and at the top) once filtered.
    shown: RefCell<HashMap<Option<usize>, Vec<usize>>>,
    by_path: RefCell<HashMap<String, usize>>,
    quiet: Cell<bool>,
    root: RefCell<Option<PathBuf>>,
    /// The note to highlight once the folder has been walked.
    pending: RefCell<Option<PathBuf>>,
    filter: RefCell<String>,
    /// Contents: the open note's headings instead of the folder.
    contents: Cell<bool>,
    headings: RefCell<Vec<(u8, String)>>,
    /// The folder's nodes while Contents shows.
    folder_nodes: RefCell<Option<(Vec<Node>, Vec<usize>, HashMap<String, usize>)>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSidebarTree"]
    #[ivars = TreeState]
    pub struct Tree;

    unsafe impl NSObjectProtocol for Tree {}

    unsafe impl NSTableViewDataSource for Tree {}
    unsafe impl NSControlTextEditingDelegate for Tree {}
    unsafe impl NSTextFieldDelegate for Tree {}
    unsafe impl NSTableViewDelegate for Tree {}

    unsafe impl NSOutlineViewDataSource for Tree {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        fn children_count(&self, _view: &NSOutlineView, item: Option<&AnyObject>) -> NSInteger {
            self.children_of(item).len() as NSInteger
        }

        #[unsafe(method(outlineView:child:ofItem:))]
        fn child(&self, _view: &NSOutlineView, index: NSInteger, item: Option<&AnyObject>) -> *mut AnyObject {
            let children = self.children_of(item);
            let node = children[index.max(0) as usize];
            Retained::as_ptr(&self.ivars().nodes.borrow()[node].item) as *mut AnyObject
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        fn expandable(&self, _view: &NSOutlineView, item: &AnyObject) -> bool {
            self.node(Some(item)).is_some_and(|node| self.ivars().nodes.borrow()[node].folder)
        }

        #[unsafe(method(outlineView:objectValueForTableColumn:byItem:))]
        fn value(&self, _view: &NSOutlineView, _column: Option<&NSTableColumn>, item: Option<&AnyObject>) -> *mut AnyObject {
            match self.node(item) {
                Some(node) => Retained::as_ptr(&self.ivars().nodes.borrow()[node].item) as *mut AnyObject,
                None => std::ptr::null_mut(),
            }
        }
    }

    unsafe impl NSOutlineViewDelegate for Tree {
        #[unsafe(method_id(outlineView:viewForTableColumn:item:))]
        fn cell_for(&self, view: &NSOutlineView, _column: Option<&NSTableColumn>, item: &AnyObject) -> Option<Retained<NSView>> {
            self.cell(view, item)
        }

        #[unsafe(method_id(outlineView:rowViewForItem:))]
        fn row_for(&self, view: &NSOutlineView, _item: &AnyObject) -> Option<Retained<NSTableRowView>> {
            Some(Retained::into_super(Row::new(view.mtm())))
        }

        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn selection_changed(&self, notification: &NSNotification) {
            let Some(view) = notification.object().and_then(|o| o.downcast::<NSOutlineView>().ok()) else { return };
            // The chosen row's label turns bold: redraw the rows on show.
            let rows = view.rowsInRect(view.visibleRect());
            for row in rows.location..rows.location + rows.length {
                if let Some(row) = view.rowViewAtRow_makeIfNecessary(row as NSInteger, false) {
                    mark_dirty(&row);
                }
            }
            if self.ivars().quiet.get() {
                return;
            }
            let row = view.selectedRow();
            if row < 0 {
                return;
            }
            let Some(item) = view.itemAtRow(row) else { return };
            let Some(node) = self.node(Some(&item)) else { return };
            let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm());
            let Some(delegate) = app.delegate() else { return };
            if self.ivars().contents.get() {
                let index = NSNumber::new_usize(node);
                let _: () = unsafe { msg_send![&*delegate, openSidebarHeading: &*index] };
                return;
            }
            if self.ivars().nodes.borrow()[node].folder {
                return;
            }
            let path = self.ivars().nodes.borrow()[node].item.clone();
            let _: () = unsafe { msg_send![&*delegate, openSidebarNote: &*path] };
        }
    }

    impl Tree {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, notification: &NSNotification) {
            let Some(field) = notification.object().and_then(|o| o.downcast::<NSTextField>().ok()) else { return };
            *self.ivars().filter.borrow_mut() = field.stringValue().to_string();
            self.refilter();
            if let Some(view) = self.ivars().view() {
                view.reloadData();
                if !self.ivars().filter.borrow().is_empty() {
                    unsafe { view.expandItem_expandChildren(None, true) };
                }
            }
        }
    }
);

impl TreeState {
    fn view(&self) -> Option<Retained<NSOutlineView>> {
        VIEW.with(|view| view.borrow().clone())
    }
}

thread_local! {
    static VIEW: RefCell<Option<Retained<NSOutlineView>>> = const { RefCell::new(None) };
}

fn mark_dirty(view: &NSView) {
    view.setNeedsDisplay(true);
    for child in view.subviews().iter() {
        mark_dirty(&child);
    }
}

impl Tree {
    fn cell(&self, view: &NSOutlineView, item: &AnyObject) -> Option<Retained<NSView>> {
        let node = self.node(Some(item))?;
        let nodes = self.ivars().nodes.borrow();
        let node = &nodes[node];
        Some(Retained::into_super(NoteCell::new(view.mtm(), &node.label, node.folder, node.level)))
    }

    fn node(&self, item: Option<&AnyObject>) -> Option<usize> {
        let key = item?.downcast_ref::<NSString>()?.to_string();
        self.ivars().by_path.borrow().get(&key).copied()
    }

    fn children_of(&self, item: Option<&AnyObject>) -> Vec<usize> {
        let key = match item {
            None => None,
            Some(item) => match self.node(Some(item)) {
                Some(node) => Some(node),
                None => return Vec::new(),
            },
        };
        self.ivars().shown.borrow().get(&key).cloned().unwrap_or_default()
    }

    fn fill(&self, entry: &Entry) {
        let ivars = self.ivars();
        ivars.nodes.borrow_mut().clear();
        ivars.by_path.borrow_mut().clear();
        let roots: Vec<usize> = entry.children.iter().map(|child| self.add(child)).collect();
        *ivars.roots.borrow_mut() = roots;
        if ivars.contents.get() {
            // Contents shows: keep the folder for when Folder is chosen.
            let nodes = std::mem::take(&mut *ivars.nodes.borrow_mut());
            let roots = std::mem::take(&mut *ivars.roots.borrow_mut());
            let by_path = std::mem::take(&mut *ivars.by_path.borrow_mut());
            *ivars.folder_nodes.borrow_mut() = Some((nodes, roots, by_path));
            self.fill_headings();
        } else {
            self.refilter();
        }
    }

    fn add(&self, entry: &Entry) -> usize {
        let children: Vec<usize> = entry.children.iter().map(|child| self.add(child)).collect();
        let key = entry.path.to_string_lossy().into_owned();
        let mut nodes = self.ivars().nodes.borrow_mut();
        let folder = entry.path.is_dir();
        let name = entry.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        nodes.push(Node { item: NSString::from_str(&key), label: name, children, folder, level: 0 });
        let index = nodes.len() - 1;
        self.ivars().by_path.borrow_mut().insert(key, index);
        index
    }

    /// Show only the notes whose names hold the filter (and the folders
    /// above them).
    fn refilter(&self) {
        let ivars = self.ivars();
        let filter = ivars.filter.borrow().to_lowercase();
        let nodes = ivars.nodes.borrow();
        let mut shown = HashMap::new();
        fn keep(nodes: &[Node], node: usize, filter: &str, shown: &mut HashMap<Option<usize>, Vec<usize>>) -> bool {
            let entry = &nodes[node];
            if entry.folder {
                let kept: Vec<usize> = entry.children.iter().copied().filter(|&child| keep(nodes, child, filter, shown)).collect();
                let any = !kept.is_empty();
                shown.insert(Some(node), kept);
                any || (filter.is_empty())
            } else {
                filter.is_empty() || entry.label.to_lowercase().contains(filter)
            }
        }
        let roots: Vec<usize> = ivars.roots.borrow().iter().copied().filter(|&node| keep(&nodes, node, &filter, &mut shown)).collect();
        shown.insert(None, roots);
        drop(nodes);
        *ivars.shown.borrow_mut() = shown;
    }

    fn fill_headings(&self) {
        let ivars = self.ivars();
        let mut nodes = ivars.nodes.borrow_mut();
        let mut by_path = ivars.by_path.borrow_mut();
        nodes.clear();
        by_path.clear();
        for (index, (level, title)) in ivars.headings.borrow().iter().enumerate() {
            let key = format!("\u{1}heading:{index}");
            nodes.push(Node { item: NSString::from_str(&key), label: title.clone(), children: Vec::new(), folder: false, level: *level });
            by_path.insert(key, index);
        }
        let all: Vec<usize> = (0..nodes.len()).collect();
        *ivars.roots.borrow_mut() = all.clone();
        let mut shown = HashMap::new();
        shown.insert(None, all);
        *ivars.shown.borrow_mut() = shown;
    }

    /// Switch between the folder and the note's headings.
    fn set_contents(&self, contents: bool) {
        let ivars = self.ivars();
        if ivars.contents.get() == contents {
            return;
        }
        ivars.contents.set(contents);
        if contents {
            let nodes = std::mem::take(&mut *ivars.nodes.borrow_mut());
            let roots = std::mem::take(&mut *ivars.roots.borrow_mut());
            let by_path = std::mem::take(&mut *ivars.by_path.borrow_mut());
            *ivars.folder_nodes.borrow_mut() = Some((nodes, roots, by_path));
            self.fill_headings();
        } else {
            if let Some((nodes, roots, by_path)) = ivars.folder_nodes.borrow_mut().take() {
                *ivars.nodes.borrow_mut() = nodes;
                *ivars.roots.borrow_mut() = roots;
                *ivars.by_path.borrow_mut() = by_path;
            }
            self.refilter();
        }
    }
}

// ---- Rows -----------------------------------------------------------------

define_class!(
    #[unsafe(super(NSTableRowView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSidebarRow"]
    pub struct Row;

    impl Row {
        /// GTK's selected row: a secondary-container pill.
        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selection(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let pill = rect(0.0, 1.0, bounds.size.width, bounds.size.height - 2.0);
            with_ink(|ink| round(pill, 20.0, &ink.tonal));
        }

        #[unsafe(method(isEmphasized))]
        fn is_emphasized(&self) -> bool {
            false
        }
    }
);

impl Row {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

pub struct CellState {
    label: String,
    folder: bool,
    level: u8,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSidebarCell"]
    #[ivars = CellState]
    pub struct NoteCell;

    impl NoteCell {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let state = self.ivars();
            let selected = unsafe { self.superview() }
                .and_then(|row| row.downcast::<NSTableRowView>().ok())
                .is_some_and(|row| row.isSelected());
            let bounds = self.bounds();
            let middle = bounds.size.height / 2.0;
            let scale = scale_of(self);
            with_ink(|ink| {
                let color = if selected { ink.on_tonal.clone() } else { ink.text.clone() };
                if state.level > 0 {
                    // GTK's outline: 15/700 for a first heading, 15/450
                    // for a second, 14 in the secondary ink below.
                    let (size, weight) = match state.level {
                        1 => (15.0, 700.0),
                        2 => (15.0, if selected { 650.0 } else { 450.0 }),
                        _ => (14.0, if selected { 650.0 } else { 400.0 }),
                    };
                    let color = if state.level >= 3 && !selected { ink.muted.clone() } else { color };
                    let x = 10.0 + 14.0 * f64::from(state.level - 1);
                    draw_text(&state.label, &manrope(size, weight), &color, x, middle, bounds.size.width - x - 8.0);
                    return;
                }
                let tint = if selected { ink.accent.clone() } else { ink.muted.clone() };
                if let Some(image) = icon(if state.folder { "FolderOpen" } else { "File" }, &tint, 18.0, scale) {
                    image.drawInRect(rect(10.0, middle - 9.0, 18.0, 18.0));
                }
                let font = manrope(15.0, if selected { 650.0 } else { 400.0 });
                draw_text(&state.label, &font, &color, 36.0, middle, bounds.size.width - 44.0);
            });
        }
    }
);

impl NoteCell {
    fn new(mtm: MainThreadMarker, label: &str, folder: bool, level: u8) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CellState { label: label.to_owned(), folder, level });
        unsafe { msg_send![super(this), init] }
    }
}

// ---- The pane -------------------------------------------------------------

type Handler = Box<dyn Fn(Spot)>;

#[derive(Default)]
pub struct PaneState {
    contents: Cell<bool>,
    folder: RefCell<String>,
    hover: Cell<Option<Spot>>,
    handler: OnceCell<Handler>,
    filter: OnceCell<Retained<NSTextField>>,
    list: OnceCell<Retained<NSScrollView>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSidebarPane"]
    #[ivars = PaneState]
    pub struct Pane;

    impl Pane {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.paint();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            if let (Some(spot), Some(handler)) = (self.spot_at(point), self.ivars().handler.get()) {
                handler(spot);
            }
        }

        /// The drawn pills and buttons for VoiceOver, with the filter
        /// field and the list (real views) before them.
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<objc2_foundation::NSArray<AnyObject>>> {
            use crate::drawn_access::{element, Role};
            let base: Option<Retained<objc2_foundation::NSArray<AnyObject>>> = unsafe { msg_send![super(self), accessibilityChildren] };
            let size = self.bounds().size;
            let contents = self.ivars().contents.get();
            let at = spots(size.width, size.height, contents);
            let mut controls = vec![
                (at.folder_pill, Role::Choice(!contents), "Folder".to_owned(), Spot::Folder),
                (at.contents_pill, Role::Choice(contents), "Contents".to_owned(), Spot::Contents),
            ];
            if !contents {
                controls.push((at.up, Role::Button, format!("Up from {}", self.ivars().folder.borrow()), Spot::Up));
                controls.push((at.search, Role::Button, "Search across notes".to_owned(), Spot::Search));
            }
            controls.push((at.new_window, Role::Button, "New window".to_owned(), Spot::NewWindow));
            let key = format!("{contents} {} {:?}", self.ivars().folder.borrow(), (size.width, size.height));
            let drawn = crate::drawn_access::kept(self, key, || controls
                .into_iter()
                .map(|(r, role, label, spot)| {
                    let pane = objc2::rc::Weak::from(self);
                    element(self.mtm(), self, role, &label, r, move || {
                        let Some(pane) = pane.load() else { return false };
                        let Some(handler) = pane.ivars().handler.get() else { return false };
                        handler(spot);
                        true
                    })
                })
                .collect());
            Some(crate::drawn_access::with_children(base, drawn))
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let spot = self.spot_at(point);
            if spot != self.ivars().hover.get() {
                self.ivars().hover.set(spot);
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hover.set(None);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            unsafe { msg_send![super(self), updateTrackingAreas] }
            for area in self.trackingAreas().iter() {
                self.removeTrackingArea(&area);
            }
            use objc2::AnyThread;
            use objc2_app_kit::{NSTrackingArea, NSTrackingAreaOptions};
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    NSTrackingAreaOptions::MouseMoved
                        | NSTrackingAreaOptions::MouseEnteredAndExited
                        | NSTrackingAreaOptions::ActiveInKeyWindow
                        | NSTrackingAreaOptions::InVisibleRect,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            unsafe { msg_send![super(self), setFrameSize: size] }
            self.place();
        }
    }
);

impl Pane {
    fn spot_at(&self, point: NSPoint) -> Option<Spot> {
        let size = self.bounds().size;
        let contents = self.ivars().contents.get();
        let at = spots(size.width, size.height, contents);
        let mut spots = vec![(at.folder_pill, Spot::Folder), (at.contents_pill, Spot::Contents), (at.new_window, Spot::NewWindow)];
        if !contents {
            spots.push((at.up, Spot::Up));
            spots.push((at.search, Spot::Search));
        }
        spots.into_iter().find(|(r, _)| inside(*r, point)).map(|(_, spot)| spot)
    }

    /// Lay the filter and the list where the drawing leaves them room.
    fn place(&self) {
        let size = self.bounds().size;
        let contents = self.ivars().contents.get();
        let at = spots(size.width, size.height, contents);
        if let Some(field) = self.ivars().filter.get() {
            field.setHidden(contents);
            let height = 22.0;
            field.setFrame(rect(at.filter.origin.x + 44.0, at.filter.origin.y + (at.filter.size.height - height) / 2.0, at.filter.size.width - 56.0, height));
        }
        if let Some(list) = self.ivars().list.get() {
            list.setFrame(at.list);
        }
    }

    fn paint(&self) {
        let bounds = self.bounds();
        let size = bounds.size;
        let ivars = self.ivars();
        let contents = ivars.contents.get();
        let hover = ivars.hover.get();
        let at = spots(size.width, size.height, contents);
        let scale = scale_of(self);
        with_ink(|ink| {
            ink.frame.setFill();
            NSBezierPath::fillRect(bounds);
            ink.line.setFill();
            NSBezierPath::fillRect(rect(size.width - 1.0, 0.0, 1.0, size.height));
            draw_text("Your files", &manrope(19.0, 660.0), &ink.text, 15.0, 30.0, size.width - 30.0);
            for (r, label, on, spot) in [(at.folder_pill, "Folder", !contents, Spot::Folder), (at.contents_pill, "Contents", contents, Spot::Contents)] {
                let color = if on {
                    round(r, 22.0, &ink.accent);
                    &ink.on_accent
                } else {
                    let fill = if hover == Some(spot) { mix(&ink.raised, &ink.text, 0.08) } else { ink.raised.clone() };
                    round(r, 22.0, &fill);
                    &ink.text
                };
                let text = width(label, &pill_font());
                draw_text(label, &pill_font(), color, r.origin.x + (r.size.width - text) / 2.0, r.origin.y + r.size.height / 2.0, r.size.width);
            }
            if !contents {
                // The folder's name, with the step up to its parent.
                let fill = if hover == Some(Spot::Up) { mix(&ink.raised, &ink.text, 0.08) } else { ink.raised.clone() };
                round(at.up, 10.0, &fill);
                chevron_up(at.up, &ink.text);
                let name = ivars.folder.borrow();
                draw_text(&name, &manrope(19.0, 700.0), &ink.text, 50.0, at.up.origin.y + 16.0, size.width - 64.0);
                round(at.filter, 20.0, &ink.paper);
                outline(at.filter, 20.0, &ink.line);
                if let Some(image) = icon("FolderSearch", &ink.muted, 20.0, scale) {
                    image.drawInRect(rect(at.filter.origin.x + 14.0, at.filter.origin.y + 13.0, 20.0, 20.0));
                }
                let fill = if hover == Some(Spot::Search) { mix(&ink.tonal, &ink.on_tonal, 0.08) } else { ink.tonal.clone() };
                round(at.search, 20.0, &fill);
                if let Some(image) = icon("FolderSearch", &ink.on_tonal, 20.0, scale) {
                    image.drawInRect(rect(at.search.origin.x + 18.0, at.search.origin.y + 10.0, 20.0, 20.0));
                }
                draw_text("Search across notes", &manrope(15.0, 500.0), &ink.on_tonal, at.search.origin.x + 48.0, at.search.origin.y + 20.0, at.search.size.width - 56.0);
            }
            let fill = if hover == Some(Spot::NewWindow) { mix(&ink.tonal, &ink.on_tonal, 0.08) } else { ink.tonal.clone() };
            round(at.new_window, 20.0, &fill);
            let font = manrope(15.0, 500.0);
            let text = width("New window", &font);
            let r = at.new_window;
            draw_text("New window", &font, &ink.on_tonal, r.origin.x + (r.size.width - text) / 2.0, r.origin.y + 20.0, r.size.width);
        });
    }
}

/// An upward chevron, as GTK's turned caret.
fn chevron_up(r: NSRect, color: &NSColor) {
    let (x, y) = (r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0);
    let path = NSBezierPath::bezierPath();
    path.moveToPoint(NSPoint::new(x - 5.0, y + 2.5));
    path.lineToPoint(NSPoint::new(x, y - 2.5));
    path.lineToPoint(NSPoint::new(x + 5.0, y + 2.5));
    path.setLineWidth(2.0);
    path.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    path.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
    color.setStroke();
    path.stroke();
}

// ---- The sidebar ----------------------------------------------------------

pub struct Sidebar {
    /// The whole drawer, to place and hide.
    pub pane: Retained<Pane>,
    pub view: Retained<NSOutlineView>,
    pub tree: Retained<Tree>,
    filter: Retained<NSTextField>,
}

impl Sidebar {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Self {
        let tree: Retained<Tree> = {
            let this = Tree::alloc(mtm).set_ivars(TreeState::default());
            unsafe { msg_send![super(this), init] }
        };
        let pane: Retained<Pane> = {
            let this = Pane::alloc(mtm).set_ivars(PaneState::default());
            unsafe { msg_send![super(this), initWithFrame: frame] }
        };
        pane.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        let view = NSOutlineView::new(mtm);
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("name"));
        column.setEditable(false);
        view.addTableColumn(&column);
        unsafe {
            view.setOutlineTableColumn(Some(&column));
            view.setDataSource(Some(ProtocolObject::from_ref(&*tree)));
            view.setDelegate(Some(ProtocolObject::from_ref(&*tree)));
        }
        view.setHeaderView(None);
        view.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        view.setColumnAutoresizingStyle(objc2_app_kit::NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle);
        column.setResizingMask(objc2_app_kit::NSTableColumnResizingOptions::AutoresizingMask);
        view.setStyle(NSTableViewStyle::Plain);
        view.setSelectionHighlightStyle(NSTableViewSelectionHighlightStyle::Regular);
        view.setBackgroundColor(&NSColor::clearColor());
        view.setRowHeight(ROW);
        view.setIntercellSpacing(NSSize::new(0.0, 0.0));
        view.setIndentationPerLevel(14.0);
        let list = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), spots(frame.size.width, frame.size.height, false).list);
        list.setHasVerticalScroller(true);
        list.setAutohidesScrollers(true);
        list.setDocumentView(Some(&view));
        list.setDrawsBackground(false);
        list.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        view.sizeLastColumnToFit();
        pane.addSubview(&list);
        let filter = NSTextField::new(mtm);
        filter.setBezeled(false);
        filter.setBordered(false);
        filter.setDrawsBackground(false);
        filter.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        filter.setFont(Some(&manrope(15.0, 400.0)));
        filter.setPlaceholderString(Some(ns_string!("Filter this folder")));
        unsafe { filter.setDelegate(Some(ProtocolObject::from_ref(&*tree))) };
        pane.addSubview(&filter);
        let _ = pane.ivars().filter.set(filter.clone());
        let _ = pane.ivars().list.set(list);
        VIEW.with(|slot| *slot.borrow_mut() = Some(view.clone()));
        let _ = sel!(openSidebarNote:);
        let _ = sel!(openSidebarHeading:);
        let _ = sel!(searchNotes:);
        let sidebar = Self { pane: pane.clone(), view: view.clone(), tree: tree.clone(), filter };
        let handler = {
            let (pane, view, tree) = (pane.clone(), view.clone(), tree.clone());
            move |spot: Spot| match spot {
                Spot::Folder | Spot::Contents => {
                    let contents = spot == Spot::Contents;
                    pane.ivars().contents.set(contents);
                    tree.set_contents(contents);
                    view.reloadData();
                    pane.place();
                    pane.setNeedsDisplay(true);
                }
                Spot::Up => {
                    let root = tree.ivars().root.borrow().clone();
                    if let Some(parent) = root.as_deref().and_then(Path::parent) {
                        show_folder(&pane, &tree, &view, parent.to_path_buf(), None);
                    }
                }
                // This window's own: its delegate answers.
                Spot::Search => {
                    if let Some(delegate) = pane.window().and_then(|window| window.delegate()) {
                        let _: () = unsafe { msg_send![&*delegate, searchNotes: None::<&AnyObject>] };
                    }
                }
                Spot::NewWindow => {
                    if let Some(delegate) = pane.window().and_then(|window| window.delegate()) {
                        let _: () = unsafe { msg_send![&*delegate, newWindow: None::<&AnyObject>] };
                    }
                }
            }
        };
        let _ = pane.ivars().handler.set(Box::new(handler));
        pane.place();
        sidebar
    }

    pub fn root(&self) -> Option<PathBuf> {
        self.tree.ivars().root.borrow().clone()
    }

    /// Paint in `ink` (the window's palette).
    pub fn set_ink(&self, ink: Ink) {
        self.filter.setTextColor(Some(&ink.text));
        INK.with(|slot| *slot.borrow_mut() = Some(ink));
        mark_dirty(&self.pane);
    }

    /// Walk `root` in the background and show its notes when done.
    pub fn show_folder(&self, root: PathBuf, current: Option<PathBuf>) {
        show_folder(&self.pane, &self.tree, &self.view, root, current);
    }

    /// The open note's headings, for Contents.
    pub fn set_headings(&self, headings: Vec<(u8, String)>) {
        if *self.tree.ivars().headings.borrow() == headings {
            return;
        }
        *self.tree.ivars().headings.borrow_mut() = headings;
        if self.tree.ivars().contents.get() {
            self.tree.fill_headings();
            self.view.reloadData();
        }
    }

    /// Show Contents (or the folder); for the probe.
    pub fn show_contents(&self, contents: bool) {
        if let Some(handler) = self.pane.ivars().handler.get() {
            handler(if contents { Spot::Contents } else { Spot::Folder });
        }
    }

    /// Filter the folder's notes by name; for the probe.
    pub fn set_filter(&self, text: &str) {
        self.filter.setStringValue(&NSString::from_str(text));
        *self.tree.ivars().filter.borrow_mut() = text.to_owned();
        self.tree.refilter();
        self.view.reloadData();
        unsafe { self.view.expandItem_expandChildren(None, true) };
    }

    /// Highlight the open note, expanding the folders above it.
    pub fn select(&self, note: &Path) {
        select(&self.tree, &self.view, note);
    }
}

fn show_folder(pane: &Pane, tree: &Tree, view: &NSOutlineView, root: PathBuf, current: Option<PathBuf>) {
    *tree.ivars().root.borrow_mut() = Some(root.clone());
    *pane.ivars().folder.borrow_mut() = root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| root.to_string_lossy().into_owned());
    pane.setNeedsDisplay(true);
    let slot = std::sync::Arc::new(std::sync::Mutex::new(None::<Entry>));
    let filler = slot.clone();
    std::thread::spawn(move || {
        let entry = Entry::scan(root, || false);
        *filler.lock().unwrap() = Some(entry);
    });
    let tree = tree.retain();
    let view = view.retain();
    let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
        let Some(entry) = slot.lock().unwrap().take() else { return };
        unsafe { timer.as_ref().invalidate() };
        if tree.ivars().root.borrow().as_deref() != Some(entry.path.as_path()) {
            return; // another folder was chosen meanwhile
        }
        tree.fill(&entry);
        view.reloadData();
        if !tree.ivars().filter.borrow().is_empty() {
            unsafe { view.expandItem_expandChildren(None, true) };
        }
        let current = tree.ivars().pending.borrow().clone().or(current.clone());
        if let Some(current) = &current {
            select(&tree, &view, current);
        }
    });
    unsafe {
        objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.05, true, &block);
    }
}

fn select(tree: &Tree, view: &NSOutlineView, note: &Path) {
    *tree.ivars().pending.borrow_mut() = Some(note.to_path_buf());
    if tree.ivars().contents.get() {
        return;
    }
    let key = note.to_string_lossy().into_owned();
    let Some(&index) = tree.ivars().by_path.borrow().get(&key) else {
        tree.ivars().quiet.set(true);
        unsafe { view.deselectAll(None) };
        tree.ivars().quiet.set(false);
        return;
    };
    // Expand each folder from the top down to the note.
    let mut chain = Vec::new();
    let mut folder = note.parent();
    while let Some(dir) = folder {
        if let Some(&node) = tree.ivars().by_path.borrow().get(dir.to_string_lossy().as_ref()) {
            chain.push(node);
        } else {
            break;
        }
        folder = dir.parent();
    }
    for node in chain.into_iter().rev() {
        let item = tree.ivars().nodes.borrow()[node].item.clone();
        unsafe { view.expandItem(Some(&item)) };
    }
    let item = tree.ivars().nodes.borrow()[index].item.clone();
    let row = unsafe { view.rowForItem(Some(&item)) };
    if row >= 0 {
        tree.ivars().quiet.set(true);
        view.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row as usize), false);
        view.scrollRowToVisible(row);
        tree.ivars().quiet.set(false);
    }
}

/// A note's headings (level and plain title), as Contents lists them.
pub fn headings(source: &str) -> Vec<(u8, String)> {
    smd_document::rich_presentation(source)
        .iter()
        .filter(|block| block.kind == smd_document::BlockKind::Heading)
        .map(|block| (block.level.clamp(1, 6), block.runs.iter().map(|run| run.text.as_str()).collect::<String>().trim().to_owned()))
        .collect()
}
