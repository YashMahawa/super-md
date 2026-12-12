//! "Search across notes", as the GTK app's dialog: a card over a dimmed
//! window with the words, Match case and Diagram source, how many matched,
//! and the matches under each note's name, the words in bold.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBezierPath, NSColor, NSControlTextEditingDelegate, NSEvent, NSFont, NSResponder,
    NSScrollView, NSTableColumn, NSTableRowView, NSTableView, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewSelectionHighlightStyle, NSTableViewStyle, NSTextField, NSTextFieldDelegate, NSView,
};
use objc2_foundation::{ns_string, NSInteger, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use crate::chrome::{draw_text, icon, manrope, mix, outline, round, width};
use crate::search::Hit;
use crate::style::Ink;

/// What the panel asks of the window.
pub enum Ask {
    /// Open the note and show the match.
    Open(Hit),
    Close,
}

type Handler = Box<dyn Fn(Ask)>;

#[derive(Clone)]
enum Line {
    Note { name: String, count: usize },
    Hit(Hit),
}

thread_local! {
    static INK: RefCell<Option<Ink>> = const { RefCell::new(None) };
}

fn with_ink<R>(paint: impl FnOnce(&Ink) -> R) -> Option<R> {
    INK.with(|ink| ink.borrow().as_ref().map(paint))
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn inside(r: NSRect, point: NSPoint) -> bool {
    point.x >= r.origin.x && point.x < r.origin.x + r.size.width && point.y >= r.origin.y && point.y < r.origin.y + r.size.height
}

/// The card and its parts, in a window `size`.
struct Spots {
    card: NSRect,
    close: NSRect,
    field: NSRect,
    case: NSRect,
    diagrams: NSRect,
    status: f64,
    list: NSRect,
}

fn pill_font() -> Retained<NSFont> {
    manrope(15.0, 500.0)
}

fn spots(size: NSSize) -> Spots {
    let w = (size.width - 80.0).clamp(320.0, 700.0);
    let h = (size.height - 80.0).clamp(240.0, 500.0);
    let card = rect(((size.width - w) / 2.0).round(), ((size.height - h) / 2.0).round(), w, h);
    let (x, y) = (card.origin.x, card.origin.y);
    let diagrams_w = width("Diagram source", &pill_font()).ceil() + 36.0;
    let case_w = width("Match case", &pill_font()).ceil() + 36.0;
    let right = x + w - 18.0;
    let diagrams = rect(right - diagrams_w, y + 56.0, diagrams_w, 40.0);
    let case = rect(diagrams.origin.x - 8.0 - case_w, y + 56.0, case_w, 40.0);
    Spots {
        card,
        close: rect(x + w - 54.0, y + 10.0, 36.0, 36.0),
        field: rect(x + 18.0, y + 56.0, (case.origin.x - 8.0 - x - 18.0).max(120.0), 40.0),
        case,
        diagrams,
        status: y + 118.0,
        list: rect(x + 18.0, y + 138.0, w - 36.0, (h - 138.0 - 18.0).max(40.0)),
    }
}

// ---- The list -------------------------------------------------------------

#[derive(Default)]
pub struct ListState {
    lines: RefCell<Vec<Line>>,
    words: RefCell<String>,
    case: Cell<bool>,
    handler: OnceCell<Handler>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSearchList"]
    #[ivars = ListState]
    pub struct List;

    unsafe impl NSObjectProtocol for List {}
    unsafe impl NSControlTextEditingDelegate for List {}

    unsafe impl NSTableViewDataSource for List {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn rows(&self, _view: &NSTableView) -> NSInteger {
            self.ivars().lines.borrow().len() as NSInteger
        }
    }

    unsafe impl NSTableViewDelegate for List {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell_for(&self, view: &NSTableView, _column: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<NSView>> {
            self.cell(view, row)
        }

        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn row_for(&self, view: &NSTableView, row: NSInteger) -> Option<Retained<NSTableRowView>> {
            let note = matches!(self.ivars().lines.borrow().get(row as usize), Some(Line::Note { .. }));
            Some(Retained::into_super(HitRow::new(view.mtm(), note)))
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn height(&self, _view: &NSTableView, row: NSInteger) -> f64 {
            match self.ivars().lines.borrow().get(row as usize) {
                Some(Line::Note { .. }) => 44.0,
                _ => 45.0,
            }
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn should_select(&self, _view: &NSTableView, row: NSInteger) -> bool {
            matches!(self.ivars().lines.borrow().get(row as usize), Some(Line::Hit(_)))
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, notification: &NSNotification) {
            let Some(view) = notification.object().and_then(|o| o.downcast::<NSTableView>().ok()) else { return };
            let row = view.selectedRow();
            let Some(Line::Hit(hit)) = self.ivars().lines.borrow().get(row.max(0) as usize).cloned().filter(|_| row >= 0) else { return };
            if let Some(handler) = self.ivars().handler.get() {
                handler(Ask::Open(hit));
            }
        }
    }
);

impl List {
    fn cell(&self, view: &NSTableView, row: NSInteger) -> Option<Retained<NSView>> {
        let line = self.ivars().lines.borrow().get(row as usize)?.clone();
        let cell = HitCell::new(view.mtm(), line, self.ivars().words.borrow().clone(), self.ivars().case.get());
        Some(Retained::into_super(cell))
    }
}

#[derive(Default)]
pub struct HitRowState {
    note: bool,
}

define_class!(
    #[unsafe(super(NSTableRowView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSearchRow"]
    #[ivars = HitRowState]
    pub struct HitRow;

    impl HitRow {
        #[unsafe(method(drawBackgroundInRect:))]
        fn draw_background(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            with_ink(|ink| {
                // A note's name sits on a raised band; matches on the page.
                let fill = if self.ivars().note { ink.raised.clone() } else { mix(&ink.paper, &ink.frame, 0.5) };
                fill.setFill();
                NSBezierPath::fillRect(bounds);
            });
        }

        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selection(&self, _dirty: NSRect) {
            with_ink(|ink| {
                ink.raised.setFill();
                NSBezierPath::fillRect(self.bounds());
            });
        }

        #[unsafe(method(isEmphasized))]
        fn is_emphasized(&self) -> bool {
            false
        }
    }
);

impl HitRow {
    fn new(mtm: MainThreadMarker, note: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HitRowState { note });
        unsafe { msg_send![super(this), init] }
    }
}

pub struct HitCellState {
    line: Line,
    words: String,
    case: bool,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSearchHit"]
    #[ivars = HitCellState]
    pub struct HitCell;

    impl HitCell {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let middle = bounds.size.height / 2.0;
            let state = self.ivars();
            with_ink(|ink| match &state.line {
                Line::Note { name, count } => {
                    let shown = draw_text(name, &manrope(15.0, 700.0), &ink.text, 14.0, middle, bounds.size.width - 120.0);
                    let tail = if *count == 1 { "1 match".to_owned() } else { format!("{count} matches") };
                    draw_text(&tail, &manrope(15.0, 400.0), &ink.muted, 14.0 + shown + 8.0, middle, 160.0);
                }
                Line::Hit(hit) => {
                    let number = if hit.line == 0 { "name".to_owned() } else { hit.line.to_string() };
                    draw_text(&number, &manrope(15.0, 400.0), &ink.muted, 14.0, middle, 40.0);
                    // The words in bold among the snippet.
                    let regular = manrope(15.0, 400.0);
                    let bold = manrope(15.0, 700.0);
                    let mut x = 52.0;
                    let limit = bounds.size.width - 8.0;
                    for (piece, strong) in pieces(&hit.snippet, &state.words, state.case) {
                        if x >= limit {
                            break;
                        }
                        let font = if strong { &bold } else { &regular };
                        x += draw_text(&piece, font, &ink.text, x, middle, limit - x) - 1.0;
                    }
                }
            });
        }
    }
);

impl HitCell {
    fn new(mtm: MainThreadMarker, line: Line, words: String, case: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HitCellState { line, words, case });
        unsafe { msg_send![super(this), init] }
    }
}

/// `text` cut at each appearance of `words`: (piece, is the words).
fn pieces(text: &str, words: &str, case: bool) -> Vec<(String, bool)> {
    let Some(regex) = crate::search::pattern_with(words, case) else { return vec![(text.to_owned(), false)] };
    let mut out = Vec::new();
    let mut at = 0;
    for found in regex.find_iter(text) {
        if found.start() > at {
            out.push((text[at..found.start()].to_owned(), false));
        }
        out.push((found.as_str().to_owned(), true));
        at = found.end();
    }
    if at < text.len() {
        out.push((text[at..].to_owned(), false));
    }
    out
}

/// The hits as lines: each note's name and count, then its matches.
fn lines(hits: &[Hit]) -> Vec<Line> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < hits.len() {
        let path = hits[index].path.clone();
        let group: Vec<&Hit> = hits[index..].iter().take_while(|hit| hit.path == path).collect();
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(Line::Note { name, count: group.len() });
        out.extend(group.iter().map(|hit| Line::Hit((*hit).clone())));
        index += group.len();
    }
    out
}

// ---- The panel ------------------------------------------------------------

#[derive(Default)]
pub struct PanelState {
    root: RefCell<Option<PathBuf>>,
    count: Cell<Option<usize>>,
    searching: Cell<bool>,
    diagrams: Cell<bool>,
    /// Each search's number: a slower, older one is dropped.
    generation: Cell<u64>,
    hover: Cell<Option<u8>>,
    field: OnceCell<Retained<NSTextField>>,
    table: OnceCell<Retained<NSTableView>>,
    scroll: OnceCell<Retained<NSScrollView>>,
    list: OnceCell<Retained<List>>,
    handler: OnceCell<std::rc::Rc<Handler>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSearchPanel"]
    #[ivars = PanelState]
    pub struct Panel;

    impl Panel {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.paint();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let at = spots(self.bounds().size);
            if inside(at.close, point) || !inside(at.card, point) {
                self.ask(Ask::Close);
            } else if inside(at.case, point) {
                if let Some(list) = self.ivars().list.get() {
                    list.ivars().case.set(!list.ivars().case.get());
                }
                self.search();
            } else if inside(at.diagrams, point) {
                self.ivars().diagrams.set(!self.ivars().diagrams.get());
                self.search();
            }
        }

        /// The drawn close button and toggles for VoiceOver, with the field
        /// and the results (real views).
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<objc2_foundation::NSArray<AnyObject>>> {
            use crate::drawn_access::{element, Role};
            let base: Option<Retained<objc2_foundation::NSArray<AnyObject>>> = unsafe { msg_send![super(self), accessibilityChildren] };
            let at = spots(self.bounds().size);
            let case = self.ivars().list.get().is_some_and(|list| list.ivars().case.get());
            let weak = || objc2::rc::Weak::from(self);
            let (close, flip_case, flip_diagrams) = (weak(), weak(), weak());
            let key = format!("{case} {} {:?}", self.ivars().diagrams.get(), (at.card.origin.x, at.card.origin.y, at.card.size.width));
            let drawn = crate::drawn_access::kept(self, key, || vec![
                element(self.mtm(), self, Role::Button, "Close search", at.close, move || close.load().map(|panel| panel.ask(Ask::Close)).is_some()),
                element(self.mtm(), self, Role::Toggle(case), "Match case", at.case, move || {
                    let Some(panel) = flip_case.load() else { return false };
                    if let Some(list) = panel.ivars().list.get() {
                        list.ivars().case.set(!list.ivars().case.get());
                    }
                    panel.search();
                    true
                }),
                element(self.mtm(), self, Role::Toggle(self.ivars().diagrams.get()), "Diagram source", at.diagrams, move || {
                    let Some(panel) = flip_diagrams.load() else { return false };
                    panel.ivars().diagrams.set(!panel.ivars().diagrams.get());
                    panel.search();
                    true
                }),
            ]);
            Some(crate::drawn_access::with_children(base, drawn))
        }

        /// Clicks and scrolls stay in the panel, off the note beneath.
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, _event: &NSEvent) {}

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if event.keyCode() == 53 {
                self.ask(Ask::Close);
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.ask(Ask::Close);
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            unsafe { msg_send![super(self), setFrameSize: size] }
            self.place();
        }

        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _notification: &NSNotification) {
            self.search();
        }
    }

    unsafe impl NSObjectProtocol for Panel {}
    unsafe impl NSControlTextEditingDelegate for Panel {}
    unsafe impl NSTextFieldDelegate for Panel {}
);

impl Panel {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, handler: impl Fn(Ask) + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PanelState::default());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        let handler: std::rc::Rc<Handler> = std::rc::Rc::new(Box::new(handler));
        let _ = this.ivars().handler.set(handler.clone());
        let list: Retained<List> = {
            let made = List::alloc(mtm).set_ivars(ListState::default());
            unsafe { msg_send![super(made), init] }
        };
        let _ = list.ivars().handler.set(Box::new(move |ask| handler(ask)));
        let table = NSTableView::new(mtm);
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("hit"));
        table.addTableColumn(&column);
        column.setResizingMask(objc2_app_kit::NSTableColumnResizingOptions::AutoresizingMask);
        table.setColumnAutoresizingStyle(objc2_app_kit::NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle);
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::Plain);
        table.setSelectionHighlightStyle(NSTableViewSelectionHighlightStyle::Regular);
        table.setIntercellSpacing(NSSize::new(0.0, 0.0));
        table.setBackgroundColor(&NSColor::clearColor());
        table.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*list)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*list)));
        }
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), spots(frame.size).list);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&table));
        scroll.setDrawsBackground(false);
        table.sizeLastColumnToFit();
        this.addSubview(&scroll);
        let field = NSTextField::new(mtm);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        field.setFont(Some(&manrope(16.0, 400.0)));
        field.setPlaceholderString(Some(ns_string!("Search across notes")));
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*this))) };
        this.addSubview(&field);
        let _ = this.ivars().field.set(field);
        let _ = this.ivars().table.set(table);
        let _ = this.ivars().scroll.set(scroll);
        let _ = this.ivars().list.set(list);
        this.place();
        this
    }

    fn ask(&self, ask: Ask) {
        if let Some(handler) = self.ivars().handler.get() {
            handler(ask);
        }
    }

    /// Show over the window for the notes under `root`, in `ink`.
    pub fn show(&self, root: Option<PathBuf>, ink: Ink, words: Option<&str>) {
        if let Some(field) = self.ivars().field.get() {
            field.setTextColor(Some(&ink.text));
            if let Some(words) = words {
                field.setStringValue(&NSString::from_str(words));
            }
            if let Some(window) = self.window() {
                window.makeFirstResponder(Some(field));
            }
        }
        INK.with(|slot| *slot.borrow_mut() = Some(ink));
        *self.ivars().root.borrow_mut() = root;
        self.search();
        self.setNeedsDisplay(true);
    }

    fn place(&self) {
        let at = spots(self.bounds().size);
        if let Some(field) = self.ivars().field.get() {
            field.setFrame(rect(at.field.origin.x + 40.0, at.field.origin.y + 9.0, at.field.size.width - 52.0, 22.0));
        }
        if let Some(scroll) = self.ivars().scroll.get() {
            scroll.setFrame(at.list);
        }
    }

    /// Run the search for the words in the field, off the main thread.
    fn search(&self) {
        let ivars = self.ivars();
        let words = ivars.field.get().map(|field| field.stringValue().to_string()).unwrap_or_default();
        let case = ivars.list.get().is_some_and(|list| list.ivars().case.get());
        let diagrams = ivars.diagrams.get();
        let generation = ivars.generation.get() + 1;
        ivars.generation.set(generation);
        self.setNeedsDisplay(true);
        let Some(root) = ivars.root.borrow().clone().filter(|_| !words.trim().is_empty()) else {
            ivars.count.set(None);
            self.fill(Vec::new(), &words, case);
            return;
        };
        ivars.searching.set(true);
        let slot = Arc::new(Mutex::new(None::<Vec<Hit>>));
        let filler = slot.clone();
        let query = words.clone();
        std::thread::spawn(move || {
            let hits = crate::search::run_with(&root, &query, case, diagrams, || false);
            *filler.lock().unwrap() = Some(hits);
        });
        let this = self.retain();
        let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            let Some(hits) = slot.lock().unwrap().take() else { return };
            unsafe { timer.as_ref().invalidate() };
            if this.ivars().generation.get() != generation {
                return;
            }
            this.ivars().searching.set(false);
            this.ivars().count.set(Some(hits.len()));
            this.fill(hits, &words, case);
        });
        unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.03, true, &block);
        }
    }

    fn fill(&self, hits: Vec<Hit>, words: &str, case: bool) {
        if let Some(list) = self.ivars().list.get() {
            *list.ivars().lines.borrow_mut() = lines(&hits);
            *list.ivars().words.borrow_mut() = words.to_owned();
            list.ivars().case.set(case);
        }
        if let Some(table) = self.ivars().table.get() {
            table.reloadData();
        }
        self.setNeedsDisplay(true);
    }

    fn paint(&self) {
        let bounds = self.bounds();
        let at = spots(bounds.size);
        let scale = self.window().map_or(2.0, |window| window.backingScaleFactor());
        let ivars = self.ivars();
        let case = ivars.list.get().is_some_and(|list| list.ivars().case.get());
        with_ink(|ink| {
            NSColor::blackColor().colorWithAlphaComponent(if ink.dark { 0.5 } else { 0.32 }).setFill();
            NSBezierPath::fillRect(bounds);
            round(at.card, 28.0, &ink.frame);
            outline(at.card, 28.0, &ink.line);
            let title = "Search across notes";
            let title_font = manrope(19.0, 700.0);
            let title_width = width(title, &title_font);
            draw_text(title, &title_font, &ink.text, at.card.origin.x + (at.card.size.width - title_width) / 2.0, at.card.origin.y + 28.0, at.card.size.width);
            if let Some(image) = icon("X", &ink.text, 20.0, scale) {
                image.drawInRect(rect(at.close.origin.x + 8.0, at.close.origin.y + 8.0, 20.0, 20.0));
            }
            round(at.field, 12.0, &ink.paper);
            outline(at.field, 12.0, &ink.accent);
            if let Some(image) = icon("MagnifyingGlass", &ink.muted, 18.0, scale) {
                image.drawInRect(rect(at.field.origin.x + 14.0, at.field.origin.y + 11.0, 18.0, 18.0));
            }
            for (r, label, on) in [(at.case, "Match case", case), (at.diagrams, "Diagram source", ivars.diagrams.get())] {
                let (fill, color) = if on { (ink.accent.clone(), ink.on_accent.clone()) } else { (ink.tonal.clone(), ink.on_tonal.clone()) };
                round(r, 20.0, &fill);
                let text = width(label, &pill_font());
                draw_text(label, &pill_font(), &color, r.origin.x + (r.size.width - text) / 2.0, r.origin.y + 20.0, r.size.width);
            }
            let status = match (ivars.searching.get(), ivars.count.get()) {
                (true, _) => "Searching…".to_owned(),
                (_, Some(0)) => "No matches".to_owned(),
                (_, Some(1)) => "1 match".to_owned(),
                (_, Some(count)) => format!("{count} matches"),
                (_, None) => "Type to search the notes in this folder".to_owned(),
            };
            draw_text(&status, &manrope(16.0, 400.0), &ink.text, at.field.origin.x, at.status, at.card.size.width - 36.0);
            round(at.list, 14.0, &mix(&ink.paper, &ink.frame, 0.5));
        });
    }
}
