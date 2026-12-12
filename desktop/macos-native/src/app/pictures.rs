//! Pictures in the note, as GTK and Windows take them: image files dragged
//! from Finder into Live or Source (GTK's image drop), Edit › Paste of a
//! screenshot, a copied image or image files copied in Finder, and an
//! Untitled note's pictures, which wait in the new-note folder until its
//! first save moves them beside it. The choices are `crate::images`'.

use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, ClassType, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::{NSDragOperation, NSDraggingInfo, NSResponder, NSText, NSTextView, NSView};
use objc2_foundation::{NSArray, NSObject, NSRange, NSString};

use super::{alert, Delegate, Mode};

define_class!(
    /// The note's text view: a drop of picture files from Finder goes in as
    /// GTK's image drop; any other drop is the text view's own.
    #[unsafe(super(NSTextView, NSText, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeNoteText"]
    pub struct NoteText;

    impl NoteText {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let operation: NSDragOperation = unsafe { msg_send![super(self), draggingEntered: sender] };
            self.picture_operation(sender, operation)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let operation: NSDragOperation = unsafe { msg_send![super(self), draggingUpdated: sender] };
            self.picture_operation(sender, operation)
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> Bool {
            if self.drop_pictures(sender) {
                return Bool::YES;
            }
            unsafe { msg_send![super(self), performDragOperation: sender] }
        }

        /// Finder's files are always welcome, as GTK's drop target takes them.
        #[unsafe(method_id(acceptableDragTypes))]
        fn acceptable_drag_types(&self) -> Retained<NSArray<NSString>> {
            let types: Retained<NSArray<NSString>> = unsafe { msg_send![super(self), acceptableDragTypes] };
            let file = NSString::from_str("public.file-url");
            if types.containsObject(&file) { types } else { types.arrayByAddingObject(&file) }
        }
    }
);

impl NoteText {
    /// The window's delegate, which keeps the note.
    fn host(&self) -> Option<Retained<Delegate>> {
        let delegate = self.delegate()?;
        let object: &AnyObject = (*delegate).as_ref();
        object.downcast_ref::<Delegate>().map(Message::retain)
    }

    /// The dragged files when they are all pictures and the note takes edits.
    fn pictures(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> Option<Vec<PathBuf>> {
        if !self.isEditable() {
            return None;
        }
        let files = crate::images::files_on(&sender.draggingPasteboard());
        crate::images::all_pictures(&files).then_some(files)
    }

    fn picture_operation(&self, sender: &ProtocolObject<dyn NSDraggingInfo>, operation: NSDragOperation) -> NSDragOperation {
        if self.pictures(sender).is_some() { NSDragOperation::Copy } else { operation }
    }

    fn drop_pictures(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
        let (Some(files), Some(host)) = (self.pictures(sender), self.host()) else { return false };
        if host.mode() == Mode::Read {
            return false;
        }
        // Where the pointer is, as GTK places the caret at the drop.
        let point = self.convertPoint_fromView(sender.draggingLocation(), None);
        let index = self.characterIndexForInsertionAtPoint(point);
        host.drop_picture_files(&files, index)
    }
}

/// Make the note's text view a [`NoteText`]: it adds no state, so the view
/// AppKit made (and everything set on it) stays as it is.
pub(super) fn adopt(text: &NSTextView) {
    let object: &AnyObject = text.as_ref();
    // SAFETY: NoteText is a subclass of NSTextView without instance variables.
    unsafe { AnyObject::set_class(object, NoteText::class()) };
    text.updateDragTypeRegistration();
}

impl Delegate {
    /// GTK's image drop at the UTF-16 offset `index`: pictures copied with
    /// the note (or linked where they are in its folder), then the Markdown.
    fn drop_picture_files(&self, files: &[PathBuf], index: usize) -> bool {
        let Some(text) = self.ivars().text.get() else { return false };
        let path = self.ivars().path.borrow().clone();
        let dropped = {
            let mut container = self.ivars().container.borrow_mut();
            let container = container.get_or_insert(crate::note::Container::Markdown { bom: false });
            crate::images::drop_files(files, path.as_deref(), &crate::images::new_note_folder(), container)
        };
        self.keep_untitled(&dropped.untitled);
        if !dropped.markdown.is_empty() {
            let length = text.string().length();
            text.setSelectedRange(NSRange::new(index.min(length), 0));
            self.insert_picture_block(&dropped.markdown.join("\n\n"));
            if let Some(window) = self.ivars().window.get() {
                window.makeFirstResponder(Some(text));
            }
        }
        if let Some(error) = dropped.failure {
            alert(self.mtm(), &format!("Could not save the image. {error}"), "");
        }
        true
    }

    /// Paste the pasteboard's pictures into the note at the caret; false
    /// when the note's text view is not focused or there are none.
    pub(super) fn paste_pictures(&self) -> bool {
        let Some(text) = self.ivars().text.get() else { return false };
        let focused = self.ivars().window.get().and_then(|window| window.firstResponder())
            .is_some_and(|responder| Retained::as_ptr(&responder).cast::<AnyObject>() == Retained::as_ptr(text).cast::<AnyObject>());
        if !focused || self.mode() == Mode::Read || !text.isEditable() {
            return false;
        }
        let pictures = crate::images::from_pasteboard();
        if pictures.is_empty() {
            return false;
        }
        let path = self.ivars().path.borrow().clone();
        // An Untitled note's pictures wait in the new-note folder.
        let folder = path.as_deref().and_then(Path::parent).map_or_else(crate::images::new_note_folder, Path::to_path_buf);
        let mut targets = Vec::new();
        let mut untitled = Vec::new();
        let mut failure = None;
        {
            let mut container = self.ivars().container.borrow_mut();
            let container = container.get_or_insert(crate::note::Container::Markdown { bom: false });
            let markdown = matches!(container, crate::note::Container::Markdown { .. });
            for (bytes, name) in &pictures {
                match crate::images::store(&folder, container, bytes, name) {
                    Ok(target) => {
                        if path.is_none() && markdown {
                            untitled.push(folder.join(&target));
                        }
                        targets.push(target);
                    }
                    Err(error) => failure = Some(error.to_string()),
                }
            }
        }
        self.keep_untitled(&untitled);
        if !targets.is_empty() {
            self.insert_picture_block(&crate::images::markdown(&targets));
        }
        if let Some(error) = failure {
            alert(self.mtm(), &format!("Could not save the image. {error}"), "");
        }
        true
    }

    /// Put block Markdown at the caret on its own paragraph, replacing a
    /// selection, as GTK's `insert_block`: one undoable edit.
    fn insert_picture_block(&self, markdown: &str) {
        let Some(text) = self.ivars().text.get() else { return };
        let range = text.selectedRange();
        let string = text.string();
        let length = string.length();
        let end = (range.location + range.length).min(length);
        let start = range.location.min(end);
        let before = string.substringWithRange(NSRange::new(start.saturating_sub(2), start.min(2))).to_string();
        let after = string.substringWithRange(NSRange::new(end, (length - end).min(2))).to_string();
        let block = NSString::from_str(&crate::images::block(&before, &after, markdown));
        // As the spelling menu replaces a word.
        let _: () = unsafe { msg_send![&**text, insertText: &*block, replacementRange: NSRange::new(start, end - start)] };
        text.scrollRangeToVisible(text.selectedRange());
    }

    /// Remember pictures an Untitled note keeps in the new-note folder.
    fn keep_untitled(&self, stored: &[PathBuf]) {
        if self.ivars().path.borrow().is_some() {
            return;
        }
        let mut kept = self.ivars().untitled_assets.borrow_mut();
        for path in stored {
            if !kept.contains(path) {
                kept.push(path.clone());
            }
        }
    }

    /// The folder the note's pictures are found in: its own, or for an
    /// Untitled note holding pictures the new-note folder they wait in.
    pub(super) fn picture_folder(&self) -> Option<PathBuf> {
        match self.ivars().path.borrow().as_deref() {
            Some(path) => path.parent().map(Path::to_path_buf),
            None if !self.ivars().untitled_assets.borrow().is_empty() => Some(crate::images::new_note_folder()),
            None => None,
        }
    }

    /// An Untitled note brought back from drafts after a restart: the
    /// pictures its text links in the new-note folder are waiting there for
    /// its first save again (and show meanwhile).
    pub(super) fn hold_restored_pictures(&self) {
        let waiting = crate::images::waiting(&crate::images::new_note_folder(), &self.ivars().source.borrow());
        self.keep_untitled(&waiting);
    }

    /// The texts of every other open note, in every window: a picture one
    /// of them still mentions is copied on a first save, not moved.
    fn other_notes(&self) -> Vec<String> {
        let mut texts = Vec::new();
        for delegate in super::windows::all() {
            let mine = std::ptr::eq(&*delegate, self);
            let ivars = delegate.ivars();
            let tabs = ivars.tabs.borrow();
            if !mine && tabs.slots.is_empty() {
                texts.push(ivars.source.borrow().clone());
            }
            for (index, slot) in tabs.slots.iter().enumerate() {
                if index != tabs.current {
                    texts.push(slot.source.clone());
                } else if !mine {
                    texts.push(ivars.source.borrow().clone());
                }
            }
        }
        texts
    }

    /// After the note was written to `path`: an Untitled note's pictures
    /// follow it there (a portable note is written again holding them).
    /// Which ones is read from its `text`, not from what was pasted, so only
    /// pictures it links move, and ones other notes use are copied.
    pub(super) fn move_untitled_pictures(&self, path: &Path, container: &mut crate::note::Container, text: &str) -> Result<(), String> {
        let stored = std::mem::take(&mut *self.ivars().untitled_assets.borrow_mut());
        if stored.is_empty() {
            return Ok(());
        }
        let folder = crate::images::new_note_folder();
        let held = crate::images::untitled_pictures(&folder, text, &self.other_notes());
        match crate::images::move_untitled(&folder, &held, path, container) {
            Ok(true) => crate::note::save(path, container, text).map_err(|error| error.to_string()),
            Ok(false) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// For the probe (`--images MODE:SAVE`): an Untitled note takes a picture
    /// dragged from Finder in Source and one pasted in Live, through the same
    /// code as a person's drop and Edit › Paste; then, unless SAVE is `-`, its
    /// first save to SAVE; then MODE shows it.
    pub(super) fn probe_images(&self, spec: &str) {
        use objc2_app_kit::NSPasteboard;
        use objc2_foundation::{NSData, NSURL};
        let (mode, save) = spec.split_once(':').unwrap_or((spec, "-"));
        let file = |relative: &str| std::fs::canonicalize(relative).unwrap_or_else(|_| PathBuf::from(relative));
        let (dragged, copied) = (file("desktop/macos-native/probe/images/earthrise.jpg"), file("desktop/brand/icon-source.png"));
        self.new_tab(None, String::new(), None);
        self.set_mode(Mode::Source as u8);
        let Some(text) = self.ivars().text.get().cloned() else { return };
        let end = |text: &NSTextView| NSRange::new(text.string().length(), 0);
        let typed = NSString::from_str("# Pictures in an Untitled note\n\nDragged from Finder in Source:");
        let _: () = unsafe { msg_send![&*text, insertText: &*typed, replacementRange: end(&text)] };
        // What Finder's drag carries: the file's URL on a drag pasteboard.
        let board = NSPasteboard::pasteboardWithUniqueName();
        board.clearContents();
        let pasteboard_files = |board: &NSPasteboard, paths: &[&Path]| {
            board.clearContents();
            for path in paths {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
                if let Some(url) = url.absoluteString() {
                    board.setString_forType(&url, &NSString::from_str("public.file-url"));
                }
            }
            crate::images::files_on(board)
        };
        let files = pasteboard_files(&board, &[Path::new("/tmp/notes.pdf")]);
        eprintln!("reze-probe images other-file drop is a picture drop: {}", crate::images::all_pictures(&files));
        let files = pasteboard_files(&board, &[&dragged]);
        let pictures = crate::images::all_pictures(&files);
        let handled = pictures && self.drop_picture_files(&files, end(&text).location);
        eprintln!("reze-probe images dropped {} file(s), picture drop {pictures}, handled {handled}", files.len());
        // Edit › Paste of a copied image, in Live.
        self.set_mode(Mode::Live as u8);
        let typed = NSString::from_str("Pasted in Live:");
        let _: () = unsafe { msg_send![&*text, insertText: &*typed, replacementRange: end(&text)] };
        let general = NSPasteboard::generalPasteboard();
        general.clearContents();
        let bytes = std::fs::read(&copied).unwrap_or_default();
        general.setData_forType(Some(&NSData::with_bytes(&bytes)), &NSString::from_str("public.png"));
        if let Some(window) = self.ivars().window.get() {
            window.makeFirstResponder(Some(&text));
        }
        text.setSelectedRange(end(&text));
        eprintln!("reze-probe images pasted {}", self.paste_pictures());
        let folder = crate::images::new_note_folder();
        let list = |folder: &Path| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(folder.join("assets")).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        eprintln!("reze-probe images untitled waiting={:?} in {}: {:?}", self.ivars().untitled_assets.borrow().len(), folder.display(), list(&folder));
        eprintln!("reze-probe images text={:?}", text.string().to_string());
        if save != "-" {
            let path = PathBuf::from(save);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let saved = self.save_to(path.clone());
            let beside = path.parent().map(list).unwrap_or_default();
            let inside = match &*self.ivars().container.borrow() {
                Some(crate::note::Container::Portable { note: smd_portable::Note::Portable { document, .. } }) => document.assets.keys().cloned().collect(),
                _ => Vec::new(),
            };
            eprintln!("reze-probe images saved={saved} to {}; beside: {beside:?}; inside: {inside:?}; still waiting in {}: {:?}", path.display(), folder.display(), list(&folder));
        }
        self.set_mode(match mode {
            "read" => Mode::Read,
            "source" => Mode::Source,
            _ => Mode::Live,
        } as u8);
    }
}
