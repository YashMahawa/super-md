use gtk::{gdk, glib, pango, prelude::*};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

const LINK_TAG: &str = "smd-link:";
const LINK_INDEX: &str = "smd-link-index";

pub(super) enum Destination {
    External(String),
    Heading(String),
    Note { relative: String, heading: String },
}

impl Destination {
    pub(super) fn parse(href: &str) -> Option<Self> {
        if href.is_empty() || href.len() > 4096 || href.chars().any(char::is_control) {
            return None;
        }
        // The shared allowlist first: web, mail, anchors and local paths only.
        if smd_document::links::classify(href) == smd_document::links::Link::Blocked {
            return None;
        }
        if let Some(scheme) = glib::Uri::peek_scheme(href) {
            let uri = glib::Uri::parse(href, glib::UriFlags::NONE).ok()?;
            return match scheme.to_ascii_lowercase().as_str() {
                "http" | "https" if uri.host().is_some_and(|host| !host.is_empty()) => {
                    Some(Self::External(href.into()))
                }
                "mailto" if !uri.path().is_empty() => Some(Self::External(href.into())),
                _ => None,
            };
        }
        let (path, fragment) = href.split_once('#').unwrap_or((href, ""));
        let heading = decode(fragment)?;
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        if path.is_empty() {
            return (!heading.is_empty()).then_some(Self::Heading(heading));
        }
        let relative = decode(path)?;
        if relative.starts_with('/') || relative.contains('\\') {
            return None;
        }
        Some(Self::Note { relative, heading })
    }
}

fn decode(encoded: &str) -> Option<String> {
    let bytes = glib::Uri::unescape_bytes(encoded, None).ok()?;
    let decoded = std::str::from_utf8(&bytes).ok()?;
    (!decoded.chars().any(char::is_control)).then(|| decoded.to_owned())
}

pub(super) fn resolve_note(source: &Path, workspace: &Path, relative: &str) -> Option<PathBuf> {
    let workspace = workspace.canonicalize().ok()?;
    let folder = source.parent()?;
    for base in [folder, workspace.as_path()] {
        let path = base.join(relative);
        let Some(path) = path.canonicalize().ok() else {
            continue;
        };
        if !path.starts_with(&workspace) {
            return None;
        }
        if crate::workspace::is_note_path(&path) && path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Picture files the viewer shows (a GIF animates there).
pub(super) fn is_picture_path(path: &Path) -> bool {
    path.extension().is_some_and(|suffix| {
        ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp"]
            .iter()
            .any(|extension| suffix.eq_ignore_ascii_case(extension))
    })
}

/// A link to an existing picture, inside the linking note's folder or the
/// workspace (after following symbolic links). Other files (programs,
/// scripts, `.desktop` launchers, documents) are never opened from a note.
pub(super) fn resolve_file(source: &Path, workspace: &Path, relative: &str) -> Option<PathBuf> {
    if crate::workspace::is_note_path(Path::new(relative)) {
        return None;
    }
    let folder = source.parent()?;
    match smd_document::links::resolve_local(folder, relative, &[folder, workspace])? {
        (path, smd_document::links::LocalKind::Picture) => Some(path),
        _ => None,
    }
}

/// Whether a link names a kind of file other than a note, so a missing
/// one must not become a new `name.gif.md` note.
fn names_other_file(name: &str) -> bool {
    Path::new(name).extension().and_then(|suffix| suffix.to_str()).is_some_and(|suffix| {
        let suffix = suffix.to_ascii_lowercase();
        smd_portable::asset_mime(&suffix).is_some()
            || ["pdf", "zip", "docx", "pptx", "xlsx", "csv", "mp4", "mp3", "html", "ipynb", "py"].contains(&suffix.as_str())
    })
}

/// Every note in the workspace, for `[[` completion and name lookup.
pub(super) fn note_index(root: &Path) -> Vec<PathBuf> {
    crate::quick_switcher::walk(root)
}

/// A link target as `[[wikilinks]]` name notes: a relative path first, then
/// the same with a note extension, then any note in the workspace with that
/// name (case, spaces, dashes and underscores folded), the nearest to the
/// linking note winning.
pub(super) fn resolve_link(source: &Path, workspace: &Path, relative: &str) -> Option<PathBuf> {
    if let Some(path) = resolve_note(source, workspace, relative) {
        return Some(path);
    }
    if crate::workspace::is_note_path(Path::new(relative)) {
        return None;
    }
    for extension in ["md", "reze", "smd"] {
        if let Some(path) = resolve_note(source, workspace, &format!("{relative}.{extension}")) {
            return Some(path);
        }
    }
    let key = smd_document::editing::note_key(relative);
    let folder = source.parent()?;
    let workspace = workspace.canonicalize().ok()?;
    note_index(&workspace)
        .into_iter()
        .filter(|path| smd_document::editing::note_key(&path.to_string_lossy()) == key)
        .filter(|path| {
            // A folder in the link (`[[week 2/notes]]`) must match too.
            relative.rsplit_once('/').is_none_or(|(dirs, _)| {
                path.parent().is_some_and(|parent| parent.to_string_lossy().to_lowercase().ends_with(&dirs.to_lowercase()))
            })
        })
        .min_by_key(|path| (!path.starts_with(folder), path.components().count()))
}

/// Where clicking an unresolved `[[New note]]` creates it: beside the
/// linking note, as Markdown. `None` for targets that are not plain names.
pub(super) fn new_note_path(source: &Path, relative: &str) -> Option<PathBuf> {
    let name = relative.trim();
    if name.is_empty()
        || name.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.split('/').any(|part| part.is_empty() || part == "." || part == "..")
        || name.chars().count() > 200
    {
        return None;
    }
    let file = if Path::new(name).extension().is_some_and(|suffix| suffix.eq_ignore_ascii_case("md")) {
        name.to_owned()
    } else if crate::workspace::is_note_path(Path::new(name)) || names_other_file(name) {
        return None;
    } else {
        format!("{name}.md")
    };
    Some(source.parent()?.join(file))
}

/// Create `path` as a Markdown note headed with its name (never replacing
/// a file).
pub(super) fn create_note(path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let title = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(format!("# {title}\n\n").as_bytes())
}

pub(super) fn tag_range(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    href: &str,
) {
    if href.is_empty() || href.len() > 4096 || href.contains('\0') {
        return;
    }
    let name = format!("{LINK_TAG}{href}");
    let table = buffer.tag_table();
    if table.lookup(LINK_INDEX).is_none() {
        table.add(&gtk::TextTag::new(Some(LINK_INDEX)));
    }
    let tag = table.lookup(&name).unwrap_or_else(|| {
        // A `<details>` summary toggles in place: no underline.
        let underline = if href.starts_with(crate::DETAILS_LINK) { pango::Underline::None } else { pango::Underline::Low };
        let tag = gtk::TextTag::builder()
            .name(&name)
            .underline(underline)
            .build();
        table.add(&tag);
        tag
    });
    buffer.apply_tag(&tag, from, to);
}

pub(super) fn tags(iter: &gtk::TextIter) -> impl Iterator<Item = gtk::TextTag> {
    iter.tags()
        .into_iter()
        .filter(|tag| tag.name().is_some_and(|name| name.starts_with(LINK_TAG)))
}

pub(super) fn iter_at(view: &gtk::TextView, x: f64, y: f64) -> Option<gtk::TextIter> {
    if !view.is_mapped()
        || view.width() <= 0
        || view.height() <= 0
        || !(0.0..f64::from(view.width())).contains(&x)
        || !(0.0..f64::from(view.height())).contains(&y)
    {
        return None;
    }
    let (x, y) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    if x < 0 || y < 0 {
        return None;
    }
    let (line, _) = view.line_at_y(y);
    let (top, height) = view.line_yrange(&line);
    if line.is_end() || !(top..top.saturating_add(height)).contains(&y) {
        return None;
    }
    view.iter_at_position(x, y).map(|(iter, _)| iter)
}

/// Where something dropped at widget point (`x`, `y`) lands: the text
/// under it, or the nearest place in the text. Below the last line it is
/// the end of the note; in a side margin, the start or end of the line
/// beside it. `None` only while the view has no size.
pub(super) fn drop_position(view: &gtk::TextView, x: f64, y: f64) -> Option<gtk::TextIter> {
    if view.width() <= 0 || view.height() <= 0 {
        return None;
    }
    let buffer = view.buffer();
    let (x, y) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    let end = buffer.end_iter();
    let (last_top, last_height) = view.line_yrange(&end);
    if y >= last_top.saturating_add(last_height) {
        return Some(end);
    }
    let y = y.max(0);
    // The text column, in buffer coordinates.
    let visible = view.visible_rect();
    let left = visible.x() + view.left_margin();
    let right = (visible.x() + visible.width() - view.right_margin() - 1).max(left);
    let column = x.clamp(left, right);
    if let Some(iter) = view.iter_at_location(column, y) {
        return Some(iter);
    }
    if let Some((iter, _)) = view.iter_at_position(column, y) {
        return Some(iter);
    }
    // Past the end of a (display) line, or on an empty one: the line's
    // start found from the left edge, moved to its end when right of it.
    let start = view
        .iter_at_location(left, y)
        .or_else(|| view.iter_at_position(left, y).map(|(iter, _)| iter));
    match start {
        Some(mut iter) => {
            if column > left && !iter.ends_line() {
                view.forward_display_line_end(&mut iter);
            }
            Some(iter)
        }
        None => Some(view.line_at_y(y).0),
    }
}

fn link_at_position(view: &gtk::TextView, x: f64, y: f64) -> Option<String> {
    view.buffer().tag_table().lookup(LINK_INDEX)?;
    href(&iter_at(view, x, y)?)
}

pub(super) fn href_at(iter: &gtk::TextIter) -> Option<String> {
    href(iter)
}

fn href(iter: &gtk::TextIter) -> Option<String> {
    tags(iter).find_map(|tag| tag.name()?.strip_prefix(LINK_TAG).map(str::to_owned))
}

/// What the pointer is over in a reader view, for its cursor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Over {
    Nothing,
    Text,
    Link,
}

/// Whether (`x`, `y`) in widget coordinates is on a character of the text
/// (not the margin, the empty end of a line, a blank line or a picture).
pub(super) fn over_text(view: &gtk::TextView, x: f64, y: f64) -> bool {
    let Some(iter) = iter_at(view, x, y) else { return false };
    if iter.ends_line() || iter.char() == '\u{fffc}' {
        return false;
    }
    let (bx, _) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    let cell = view.iter_location(&iter);
    (cell.x() - 2..=cell.x() + cell.width().max(1) + 2).contains(&bx)
}

pub(super) fn connect_reader(view: &gtk::TextView) {
    let motion = gtk::EventControllerMotion::new();
    let over = std::rc::Rc::new(Cell::new(Over::Text));
    let previous = over.clone();
    let target = view.downgrade();
    // An arrow over empty space; the I-beam only over selectable text.
    motion.connect_motion(move |_, x, y| {
        if let Some(view) = target.upgrade() {
            let now = if crate::step_cards::hover_button(&view, Some((x, y))) || link_at_position(&view, x, y).is_some() {
                Over::Link
            } else if over_text(&view, x, y) {
                Over::Text
            } else {
                Over::Nothing
            };
            if previous.replace(now) != now {
                view.set_cursor_from_name(Some(match now {
                    Over::Link => "pointer",
                    Over::Text => "text",
                    Over::Nothing => "default",
                }));
            }
        }
    });
    let target = view.downgrade();
    motion.connect_leave(move |_| {
        over.set(Over::Text);
        if let Some(view) = target.upgrade() {
            crate::step_cards::hover_button(&view, None);
            view.set_cursor_from_name(None);
        }
    });
    view.add_controller(motion);

    // A click follows the link it was pressed on. Content moving under
    // the pointer before release (a scroll still gliding, a picture
    // loading above) does not cancel it; only a drag that selects text does.
    let press: std::rc::Rc<RefCell<Option<(String, f64, f64, Option<(i32, i32)>)>>> = std::rc::Rc::new(RefCell::new(None));
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = view.downgrade();
    let start = press.clone();
    click.connect_pressed(move |_, count, x, y| {
        let next = target.upgrade().filter(|view| count == 1 && !crate::media_copy::on_button(view, x, y)).and_then(|view| {
            let href = link_at_position(&view, x, y)?;
            Some((href, x, y, selection(&view.buffer())))
        });
        start.replace(next);
    });
    let target = view.downgrade();
    let pressed = press.clone();
    click.connect_released(move |gesture, _, x, y| {
        let Some((destination, was_x, was_y, selected)) = pressed.take() else {
            return;
        };
        let Some(view) = target.upgrade() else { return };
        let now = selection(&view.buffer());
        let dragged = now.is_some() && now != selected;
        if (x - was_x).hypot(y - was_y) <= 8.0 && !dragged {
            activate(&view, &destination);
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    let start = press.clone();
    click.connect_cancel(move |_, _| {
        start.take();
    });
    view.add_controller(click);

    let keys = gtk::EventControllerKey::new();
    let target = view.downgrade();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
            && modifiers.contains(gdk::ModifierType::CONTROL_MASK)
        {
            if let Some(view) = target.upgrade() {
                let buffer = view.buffer();
                if let Some(href) = href(&buffer.iter_at_offset(buffer.cursor_position())) {
                    activate(&view, &href);
                    return glib::Propagation::Stop;
                }
            }
        }
        glib::Propagation::Proceed
    });
    view.add_controller(keys);
}

fn selection(buffer: &gtk::TextBuffer) -> Option<(i32, i32)> {
    buffer.selection_bounds().map(|(a, b)| (a.offset(), b.offset()))
}

pub(super) fn activate(view: &gtk::TextView, href: &str) {
    let _ = view.activate_action("note.follow-link", Some(&href.to_variant()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reader shows the I-beam only over text: not in the margin past
    /// a short line, nor on a blank line.
    #[gtk::test]
    fn only_text_counts_as_text_under_the_pointer() {
        let view = gtk::TextView::builder().editable(false).left_margin(20).build();
        view.buffer().set_text("Short line\n\nAnother short line");
        let window = gtk::Window::builder().default_width(700).default_height(300).child(&view).build();
        window.present();
        let context = gtk::glib::MainContext::default();
        for _ in 0..20 {
            while context.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let buffer = view.buffer();
        let first = view.iter_location(&buffer.iter_at_offset(2));
        let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, first.x() + 1, first.y() + first.height() / 2);
        assert!(over_text(&view, f64::from(x), f64::from(y)));
        assert!(!over_text(&view, 600.0, f64::from(y)), "past the end of a line");
        assert!(!over_text(&view, 5.0, f64::from(y)), "in the margin");
        let blank = view.iter_location(&buffer.iter_at_line(1).unwrap());
        let (_, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, blank.y() + blank.height() / 2);
        assert!(!over_text(&view, f64::from(x), f64::from(y)), "on a blank line");
        window.close();
    }

    /// A drop that misses the text still lands nearby: at the end of the
    /// note below the last line, at a line's end right of it and at its
    /// start in the left margin.
    #[gtk::test]
    fn drops_beside_or_below_the_text_land_at_the_nearest_place() {
        let view = gtk::TextView::builder().left_margin(40).right_margin(40).build();
        assert!(drop_position(&view, 10.0, 10.0).is_none(), "an unsized view");
        view.buffer().set_text("Short line\n\nAnother short line");
        let window = gtk::Window::builder().default_width(700).default_height(400).child(&view).build();
        window.present();
        let context = gtk::glib::MainContext::default();
        for _ in 0..20 {
            while context.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        assert!(view.is_mapped() && view.height() > 0);
        let buffer = view.buffer();
        let at = |x: f64, line: i32| {
            let place = view.iter_location(&buffer.iter_at_line(line).unwrap());
            let (_, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, place.y() + place.height() / 2);
            drop_position(&view, x, f64::from(y)).map(|iter| iter.offset())
        };
        let below = drop_position(&view, 300.0, f64::from(view.height() - 4)).map(|iter| iter.offset());
        assert_eq!(below, Some(buffer.end_iter().offset()), "below the last line");
        assert_eq!(at(690.0, 0), Some(10), "right margin: the line's end");
        assert_eq!(at(400.0, 0), Some(10), "past a short line: its end");
        assert_eq!(at(4.0, 2), Some(12), "left margin: the line's start");
        assert_eq!(at(690.0, 1), Some(11), "beside a blank line");
        let inside = view.iter_location(&buffer.iter_at_offset(3));
        let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, inside.x() + 1, inside.y() + inside.height() / 2);
        assert_eq!(drop_position(&view, f64::from(x), f64::from(y)).map(|iter| iter.offset()), Some(3), "over text");
        window.close();
    }

    #[test]
    fn parses_relative_links_and_rejects_unsafe_or_malformed_destinations() {
        let Destination::Note { relative, heading } =
            Destination::parse("Course%20notes/Signal.smd#T%C3%A9-1").unwrap()
        else {
            panic!("expected a note");
        };
        assert_eq!(relative, "Course notes/Signal.smd");
        assert_eq!(heading, "Té-1");
        for href in [
            "javascript:alert(1)",
            "smb://host/share/a.md",
            "calculator:",
            "\\\\host\\share\\a.md",
            "%5C%5Chost%5Cshare%5Ca.md",
            "https:/",
            "file:///tmp/a",
            "//server/share",
            "%2Ftmp/a",
            "Note.md#%FF",
            "%00",
        ] {
            assert!(Destination::parse(href).is_none(), "{href}");
        }
        assert!(matches!(
            Destination::parse("https://example.com"),
            Some(Destination::External(_))
        ));
    }

    #[test]
    fn workspace_resolution_stays_inside_root_after_following_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("workspace");
        let folder = root.join("course");
        std::fs::create_dir_all(&folder).unwrap();
        let original = folder.join("Original.md");
        let target = root.join("Signal.smd");
        let outside = temp.path().join("Private.md");
        std::fs::write(&target, "").unwrap();
        std::fs::write(&outside, "").unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("escape.md")).unwrap();
        assert_eq!(
            resolve_note(&original, &root, "../Signal.smd"),
            Some(target.clone())
        );
        assert_eq!(resolve_note(&original, &root, "Signal.smd"), Some(target));
        assert_eq!(resolve_note(&original, &root, "../../Private.md"), None);
        assert_eq!(resolve_note(&original, &root, "escape.md"), None);
    }
    #[test]
    fn wikilink_names_resolve_anywhere_in_the_workspace_and_new_notes_stay_beside() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("week 2")).unwrap();
        std::fs::create_dir_all(root.join("course")).unwrap();
        let heap = root.join("week 2").join("Heap_Sort.md");
        let graphs = root.join("course").join("Graphs.smd");
        std::fs::write(&heap, "# Heap\n").unwrap();
        std::fs::write(&graphs, "").unwrap();
        let source = root.join("course").join("Index.md");
        assert_eq!(resolve_link(&source, &root, "heap sort"), Some(heap.clone()));
        assert_eq!(resolve_link(&source, &root, "week 2/Heap Sort"), Some(heap));
        assert_eq!(resolve_link(&source, &root, "Graphs"), Some(graphs));
        assert_eq!(resolve_link(&source, &root, "other/Heap Sort"), None);
        assert_eq!(resolve_link(&source, &root, "Missing"), None);
        assert_eq!(new_note_path(&source, "Missing"), Some(root.join("course").join("Missing.md")));
        assert_eq!(new_note_path(&source, "sub/New.md"), Some(root.join("course").join("sub").join("New.md")));
        // A link to a missing picture or document never becomes a note.
        for bad in ["", "../Up", "a//b", "x.smd", "what?", "anim.gif", "Diagram.SVG", "paper.pdf"] {
            assert_eq!(new_note_path(&source, bad), None, "{bad}");
        }
        let created = root.join("course").join("Missing.md");
        create_note(&created).unwrap();
        assert_eq!(std::fs::read_to_string(&created).unwrap(), "# Missing\n\n");
        assert!(create_note(&created).is_err(), "never replaces a note");
        // Existing pictures resolve beside the note.
        let gif = root.join("course").join("anim.gif");
        std::fs::write(&gif, "GIF89a").unwrap();
        assert_eq!(resolve_file(&source, &root, "anim.gif"), Some(gif.clone()));
        assert_eq!(resolve_file(&source, &root, "../course/anim.gif"), Some(gif.clone()));
        assert_eq!(resolve_file(&source, &root, "Missing.md"), None);
        assert_eq!(resolve_file(&source, &root, "nothing.png"), None);
        // Programs, launchers and files outside the workspace never open.
        let outside = root.parent().unwrap().join(format!("outside-{}.png", std::process::id()));
        std::fs::write(&outside, "PNG").unwrap();
        for name in ["run.sh", "app.desktop", "tool.exe", "paper.pdf"] {
            std::fs::write(root.join("course").join(name), "x").unwrap();
            assert_eq!(resolve_file(&source, &root, name), None, "{name}");
        }
        assert_eq!(resolve_file(&source, &root, &format!("../../{}", outside.file_name().unwrap().to_string_lossy())), None);
        assert_eq!(resolve_file(&source, &root, &outside.to_string_lossy()), None);
        std::fs::remove_file(&outside).unwrap();
        assert!(is_picture_path(&gif) && !is_picture_path(&created));
    }

    #[gtk::test]
    fn iter_at_rejects_unmapped_or_out_of_bounds_views() {
        let view = gtk::TextView::new();
        view.buffer().set_text("hello world");
        assert!(iter_at(&view, 10.0, 10.0).is_none());
        assert!(iter_at(&view, -1.0, 5.0).is_none());
        assert!(iter_at(&view, 5.0, -1.0).is_none());
    }
}
