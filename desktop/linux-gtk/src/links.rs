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

/// Every note in the workspace, for `[[` completion and name lookup.
pub(super) fn note_index(root: &Path) -> Vec<PathBuf> {
    crate::quick_switcher::walk(root)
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
        let tag = gtk::TextTag::builder()
            .name(&name)
            .underline(pango::Underline::Single)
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
    if !view.is_mapped() || !(0.0..f64::from(view.width())).contains(&x)
        || !(0.0..f64::from(view.height())).contains(&y)
    {
        return None;
    }
    let (x, y) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    let (line, _) = view.line_at_y(y);
    let (top, height) = view.line_yrange(&line);
    if line.is_end() || !(top..top.saturating_add(height)).contains(&y) {
        return None;
    }
    view.iter_at_position(x, y).map(|(iter, _)| iter)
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

pub(super) fn connect_reader(view: &gtk::TextView) {
    let motion = gtk::EventControllerMotion::new();
    let over_link = std::rc::Rc::new(Cell::new(false));
    let previous = over_link.clone();
    let target = view.downgrade();
    motion.connect_motion(move |_, x, y| {
        if let Some(view) = target.upgrade() {
            let link = link_at_position(&view, x, y).is_some();
            if previous.replace(link) != link {
                view.set_cursor_from_name(link.then_some("pointer"));
            }
        }
    });
    let target = view.downgrade();
    motion.connect_leave(move |_| {
        if let Some(view) = target.upgrade().filter(|_| over_link.replace(false)) {
            view.set_cursor_from_name(None);
        }
    });
    view.add_controller(motion);

    let press = std::rc::Rc::new(RefCell::new(None));
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = view.downgrade();
    let start = press.clone();
    click.connect_pressed(move |_, count, x, y| {
        let next = target
            .upgrade()
            .filter(|_| count == 1)
            .and_then(|view| link_at_position(&view, x, y));
        start.replace(next.map(|href| (href, x, y)));
    });
    let target = view.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let Some((destination, was_x, was_y)) = press.take() else {
            return;
        };
        let Some(view) = target.upgrade() else { return };
        if (x - was_x).hypot(y - was_y) <= 6.0
            && !view.buffer().has_selection()
            && link_at_position(&view, x, y).as_ref() == Some(&destination)
        {
            activate(&view, &destination);
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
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

pub(super) fn activate(view: &gtk::TextView, href: &str) {
    let _ = view.activate_action("note.follow-link", Some(&href.to_variant()));
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
