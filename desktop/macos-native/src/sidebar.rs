//! The sidebar: the notes under a folder (the open note's, or one chosen
//! with File → Open Folder), as the Linux and Windows apps list them —
//! folders first, then notes, with folders that hold no note hidden. The
//! folder is walked off the main thread by the Windows app's walker.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSControlTextEditingDelegate, NSOutlineView, NSOutlineViewDataSource, NSOutlineViewDelegate, NSScrollView,
    NSTableColumn, NSTableViewDelegate, NSTableViewStyle, NSTableViewDataSource,
};
use objc2_foundation::{ns_string, NSIndexSet, NSInteger, NSNotification, NSObject, NSObjectProtocol, NSRect, NSString};

use crate::workspace::Entry;

struct Node {
    item: Retained<NSString>,
    /// What the row shows: a folder's name, a note's name without suffix.
    label: Retained<NSString>,
    children: Vec<usize>,
    folder: bool,
}

#[derive(Default)]
pub struct TreeState {
    nodes: RefCell<Vec<Node>>,
    roots: RefCell<Vec<usize>>,
    by_path: RefCell<HashMap<String, usize>>,
    /// Set while the app selects the open note, so that is not an "open".
    quiet: Cell<bool>,
    root: RefCell<Option<PathBuf>>,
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
    unsafe impl NSTableViewDelegate for Tree {}

    unsafe impl NSOutlineViewDataSource for Tree {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        fn children_count(&self, _view: &NSOutlineView, item: Option<&AnyObject>) -> NSInteger {
            self.children_of(item).len() as NSInteger
        }

        #[unsafe(method(outlineView:child:ofItem:))]
        fn child(&self, _view: &NSOutlineView, index: NSInteger, item: Option<&AnyObject>) -> *mut AnyObject {
            // The nodes own their items for as long as the tree is shown.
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
                Some(node) => Retained::as_ptr(&self.ivars().nodes.borrow()[node].label) as *mut AnyObject,
                None => std::ptr::null_mut(),
            }
        }
    }

    unsafe impl NSOutlineViewDelegate for Tree {
        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn selection_changed(&self, notification: &NSNotification) {
            if self.ivars().quiet.get() {
                return;
            }
            let Some(view) = notification.object().and_then(|o| o.downcast::<NSOutlineView>().ok()) else { return };
            let row = view.selectedRow();
            if row < 0 {
                return;
            }
            let Some(item) = view.itemAtRow(row) else { return };
            let Some(node) = self.node(Some(&item)) else { return };
            if self.ivars().nodes.borrow()[node].folder {
                return;
            }
            let path = self.ivars().nodes.borrow()[node].item.clone();
            let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm());
            if let Some(delegate) = app.delegate() {
                let _: () = unsafe { msg_send![&*delegate, openSidebarNote: &*path] };
            }
        }
    }
);

impl Tree {
    fn node(&self, item: Option<&AnyObject>) -> Option<usize> {
        let path = self.path_of(item?)?;
        self.ivars().by_path.borrow().get(path.to_string_lossy().as_ref()).copied()
    }

    fn path_of(&self, item: &AnyObject) -> Option<PathBuf> {
        let text = item.downcast_ref::<NSString>()?;
        Some(PathBuf::from(text.to_string()))
    }

    fn children_of(&self, item: Option<&AnyObject>) -> Vec<usize> {
        match item {
            None => self.ivars().roots.borrow().clone(),
            Some(item) => self.node(Some(item)).map(|node| self.ivars().nodes.borrow()[node].children.clone()).unwrap_or_default(),
        }
    }

    fn fill(&self, entry: &Entry) {
        let ivars = self.ivars();
        ivars.nodes.borrow_mut().clear();
        ivars.by_path.borrow_mut().clear();
        let roots: Vec<usize> = entry.children.iter().map(|child| self.add(child)).collect();
        *ivars.roots.borrow_mut() = roots;
    }

    fn add(&self, entry: &Entry) -> usize {
        let children: Vec<usize> = entry.children.iter().map(|child| self.add(child)).collect();
        let key = entry.path.to_string_lossy().into_owned();
        let mut nodes = self.ivars().nodes.borrow_mut();
        let folder = entry.path.is_dir();
        let name = if folder { entry.path.file_name() } else { entry.path.file_stem() };
        let label = NSString::from_str(&name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        nodes.push(Node { item: NSString::from_str(&key), label, children, folder });
        let index = nodes.len() - 1;
        self.ivars().by_path.borrow_mut().insert(key, index);
        index
    }
}

pub struct Sidebar {
    pub scroll: Retained<NSScrollView>,
    pub view: Retained<NSOutlineView>,
    pub tree: Retained<Tree>,
}

pub const WIDTH: f64 = 240.0;

impl Sidebar {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Self {
        let tree: Retained<Tree> = {
            let this = Tree::alloc(mtm).set_ivars(TreeState::default());
            unsafe { msg_send![super(this), init] }
        };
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
        column.setWidth(frame.size.width);
        view.setStyle(NSTableViewStyle::SourceList);
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        scroll.setDocumentView(Some(&view));
        scroll.setDrawsBackground(false);
        scroll.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        view.sizeLastColumnToFit();
        let _ = sel!(openSidebarNote:);
        Self { scroll, view, tree }
    }

    pub fn root(&self) -> Option<PathBuf> {
        self.tree.ivars().root.borrow().clone()
    }

    /// Walk `root` in the background and show its notes when done.
    pub fn show_folder(&self, root: PathBuf, current: Option<PathBuf>) {
        *self.tree.ivars().root.borrow_mut() = Some(root.clone());
        let slot = std::sync::Arc::new(std::sync::Mutex::new(None::<Entry>));
        let filler = slot.clone();
        std::thread::spawn(move || {
            let entry = Entry::scan(root, || false);
            *filler.lock().unwrap() = Some(entry);
        });
        let tree = self.tree.clone();
        let view = self.view.clone();
        let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            let Some(entry) = slot.lock().unwrap().take() else { return };
            unsafe { timer.as_ref().invalidate() };
            if tree.ivars().root.borrow().as_deref() != Some(entry.path.as_path()) {
                return; // another folder was chosen meanwhile
            }
            tree.fill(&entry);
            view.reloadData();
            if let Some(current) = &current {
                select(&tree, &view, current);
            }
        });
        unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.05, true, &block);
        }
    }

    /// Highlight the open note, expanding the folders above it.
    pub fn select(&self, note: &Path) {
        select(&self.tree, &self.view, note);
    }
}

fn select(tree: &Tree, view: &NSOutlineView, note: &Path) {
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
