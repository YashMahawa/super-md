//! Pictures pasted or dropped into a note, as GTK and Windows take them: a
//! screenshot or copied image, or image files copied or dragged from Finder,
//! are kept with the note (beside a Markdown note in `assets/`, inside a
//! portable `.smd`) and go in at the caret as `![Image](assets/…)`. An
//! Untitled note keeps them in the new-note folder's `assets/` until its
//! first save moves them beside it. The storing is platform-free and tested
//! everywhere; reading the pasteboard is AppKit's.

use std::path::{Path, PathBuf};

use smd_portable::Note;

use crate::note::Container;

/// GTK's limit for one paste of image files.
pub const MAX_FILES: usize = 24;

/// Where an Untitled note keeps its pictures until it is saved, as GTK's
/// new-note folder: Downloads, else home (the save panel starts there).
pub fn new_note_folder() -> PathBuf {
    new_note_folder_in(std::env::var_os("HOME").map(PathBuf::from).as_deref())
}

fn new_note_folder_in(home: Option<&Path>) -> PathBuf {
    match home {
        Some(home) if home.join("Downloads").is_dir() => home.join("Downloads"),
        Some(home) if home.is_dir() => home.to_path_buf(),
        _ => std::env::temp_dir(),
    }
}

/// Keep `bytes` with the note and return its Markdown target: inside a
/// portable note, else in `folder/assets` (beside the note, or the new-note
/// folder while it is Untitled).
pub fn store(folder: &Path, container: &mut Container, bytes: &[u8], name_hint: &str) -> anyhow::Result<String> {
    if bytes.len() > smd_portable::MAX_IMAGE {
        anyhow::bail!("Images up to 25 MB can be added to a note.");
    }
    let extension = match smd_portable::sniff_image(bytes) {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("image/avif") => "avif",
        // SVG is text, as GTK and Windows take it.
        _ if smd_portable::asset_mime(name_hint) == Some("image/svg+xml") && std::str::from_utf8(bytes).is_ok() => "svg",
        _ => anyhow::bail!("Choose a PNG, JPEG, GIF, WebP, AVIF, or SVG image."),
    };
    let stem = Path::new(name_hint).file_stem().and_then(|stem| stem.to_str()).unwrap_or("image");
    let stamp = format!("{:016x}", fnv(bytes));
    let file = smd_document::editing::asset_file_name(stem, &stamp, extension);
    let target = format!("assets/{file}");
    match container {
        Container::Portable { note: Note::Portable { document, .. } } => {
            let data = smd_portable::asset_data(&target, bytes)?;
            if document.assets.get(&target).is_some_and(|previous| previous != &data) {
                anyhow::bail!("An image already uses this filename.");
            }
            document.assets.insert(target.clone(), data);
        }
        _ => {
            let assets = folder.join("assets");
            std::fs::create_dir_all(&assets)?;
            let output = assets.join(&file);
            match std::fs::read(&output) {
                Ok(existing) if existing == bytes => {}
                Ok(_) => anyhow::bail!("An image already uses this filename."),
                Err(_) => std::fs::write(&output, bytes)?,
            }
        }
    }
    Ok(target)
}

/// The Markdown for pictures at `targets`, one paragraph each.
pub fn markdown(targets: &[String]) -> String {
    targets.iter().map(|target| format!("![Image]({target})")).collect::<Vec<_>>().join("\n\n")
}

/// Block Markdown as GTK's `insert_block` puts it at the caret: a blank
/// line on each side keeps a picture its own paragraph. `before` and
/// `after` are the text on either side of the caret.
pub fn block(before: &str, after: &str, markdown: &str) -> String {
    let mut text = String::new();
    if !before.is_empty() && !before.ends_with("\n\n") {
        text.push_str(if before.ends_with('\n') { "\n" } else { "\n\n" });
    }
    text.push_str(markdown);
    if !after.starts_with("\n\n") {
        text.push_str(if after.starts_with('\n') || after.is_empty() { "\n" } else { "\n\n" });
    }
    text
}

/// Whether a drop of `paths` is GTK's image drop: every file a picture by
/// its name. Otherwise the text view drops as it always has.
pub fn all_pictures(paths: &[PathBuf]) -> bool {
    !paths.is_empty() && paths.iter().all(|path| smd_portable::asset_mime(&path.to_string_lossy()).is_some())
}

/// What a drop of image files put in the note.
#[derive(Debug, Default)]
pub struct Dropped {
    /// One `![name](target)` per picture, as GTK writes them.
    pub markdown: Vec<String>,
    /// Pictures written to the new-note folder for an Untitled note.
    pub untitled: Vec<PathBuf>,
    /// The last picture that could not be kept, and why.
    pub failure: Option<String>,
}

/// GTK's image drop (`insert_files`): up to [`MAX_FILES`] pictures, each
/// linked in place when it is already inside a Markdown note's folder, else
/// copied with the note as a paste is (`store`). `note` is the note's
/// file, `None` while Untitled: then its pictures go in `untitled`.
pub fn drop_files(paths: &[PathBuf], note: Option<&Path>, untitled: &Path, container: &mut Container) -> Dropped {
    let mut dropped = Dropped::default();
    let folder = note.and_then(Path::parent);
    for path in paths.iter().take(MAX_FILES) {
        let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        let inside = folder.filter(|_| matches!(container, Container::Markdown { .. })).and_then(|folder| path.strip_prefix(folder).ok());
        let target = match inside {
            Some(relative) => link_target(&relative.to_string_lossy()),
            None => {
                let Some(bytes) = read_image(path) else { continue };
                let file = path.file_name().map(|file| file.to_string_lossy().into_owned()).unwrap_or_default();
                match store(folder.unwrap_or(untitled), container, &bytes, &file) {
                    Ok(target) => {
                        if note.is_none() && matches!(container, Container::Markdown { .. }) {
                            let kept = untitled.join(&target);
                            if !dropped.untitled.contains(&kept) {
                                dropped.untitled.push(kept);
                            }
                        }
                        target
                    }
                    Err(error) => {
                        dropped.failure = Some(error.to_string());
                        continue;
                    }
                }
            }
        };
        dropped.markdown.push(format!("![{name}]({target})"));
    }
    dropped
}

/// A link target as GTK writes one: forward slashes, in `<…>` when it has
/// spaces or brackets.
fn link_target(path: &str) -> String {
    let path = path.replace('\\', "/");
    if path.contains([' ', '(', ')', '<', '>']) { format!("<{path}>") } else { path }
}

/// A picture file's bytes, when it is a file of at most 25 MB.
fn read_image(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > smd_portable::MAX_IMAGE as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path).ok()?.take(smd_portable::MAX_IMAGE as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= smd_portable::MAX_IMAGE).then_some(bytes)
}

/// After an Untitled note's first save to `note`: the pictures it kept in
/// the new-note folder (`stored`, each `…/assets/<file>`) move beside it at
/// the same `assets/<file>` paths, or into it when it is portable, so its
/// links keep working. True when a portable note took them and must be
/// written again. A same-named picture already beside the note is kept.
pub fn move_untitled(stored: &[PathBuf], note: &Path, container: &mut Container) -> anyhow::Result<bool> {
    let mut embedded = false;
    let mut emptied = Vec::new();
    for source in stored {
        let Some(file) = source.file_name().and_then(|file| file.to_str()) else { continue };
        let Some(assets) = source.parent().filter(|parent| parent.file_name().is_some_and(|name| name == "assets")) else { continue };
        if file.starts_with('.') || !source.is_file() {
            continue;
        }
        let target = format!("assets/{file}");
        match container {
            Container::Portable { note: Note::Portable { document, .. } } => {
                if !document.assets.contains_key(&target) {
                    let data = smd_portable::asset_data(&target, &std::fs::read(source)?)?;
                    document.assets.insert(target, data);
                    embedded = true;
                }
                std::fs::remove_file(source)?;
            }
            _ => {
                let Some(beside) = note.parent().map(|folder| folder.join(&target)) else { continue };
                if beside == *source {
                    continue;
                }
                if beside.exists() {
                    // The same picture (its name is its bytes' stamp) is
                    // already there: the copy in the new-note folder goes.
                    if std::fs::read(&beside).ok() == std::fs::read(source).ok() {
                        std::fs::remove_file(source)?;
                    }
                } else {
                    std::fs::create_dir_all(beside.parent().unwrap_or(Path::new(".")))?;
                    if std::fs::rename(source, &beside).is_err() {
                        std::fs::copy(source, &beside)?;
                        std::fs::remove_file(source)?;
                    }
                }
            }
        }
        if !emptied.iter().any(|known: &PathBuf| known == assets) {
            emptied.push(assets.to_path_buf());
        }
    }
    // The new-note folder's assets folder goes when nothing else is in it.
    for folder in emptied {
        let _ = std::fs::remove_dir(folder);
    }
    Ok(embedded)
}

/// A stable stamp from the image's bytes (FNV-1a), so pasting the same
/// picture twice reuses its file.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// The pictures on the general pasteboard, as (bytes, name): image files
/// copied in Finder (up to [`MAX_FILES`]), else one copied image (a TIFF,
/// as screenshots and Preview copy, becomes a PNG). Empty for text.
/// The files on a pasteboard (copied in Finder, or dragged), in order.
#[cfg(target_os = "macos")]
pub fn files_on(board: &objc2_app_kit::NSPasteboard) -> Vec<PathBuf> {
    use objc2_foundation::{NSString, NSURL};
    let mut files = Vec::new();
    if let Some(items) = board.pasteboardItems() {
        for item in items.iter() {
            let Some(url) = item.stringForType(&NSString::from_str("public.file-url")) else { continue };
            let Some(path) = NSURL::URLWithString(&url).and_then(|url| url.path()) else { continue };
            files.push(PathBuf::from(path.to_string()));
        }
    }
    files
}

#[cfg(target_os = "macos")]
pub fn from_pasteboard() -> Vec<(Vec<u8>, String)> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard};
    use objc2_foundation::{NSDictionary, NSString};
    let board = NSPasteboard::generalPasteboard();
    let files = files_on(&board);
    if !files.is_empty() {
        // Only when every file is a picture: other files paste as text.
        if !files.iter().all(|path| smd_portable::asset_mime(&path.to_string_lossy()).is_some()) {
            return Vec::new();
        }
        return files
            .iter()
            .take(MAX_FILES)
            .filter_map(|path| {
                let meta = std::fs::metadata(path).ok()?;
                if !meta.is_file() || meta.len() > smd_portable::MAX_IMAGE as u64 {
                    return None;
                }
                let name = path.file_name()?.to_string_lossy().into_owned();
                Some((std::fs::read(path).ok()?, name))
            })
            .collect();
    }
    // Text wins when an app copies both (as on Windows).
    if board.stringForType(&NSString::from_str("public.utf8-plain-text")).is_some() {
        return Vec::new();
    }
    for kind in ["public.png", "public.jpeg", "com.compuserve.gif", "org.webmproject.webp"] {
        if let Some(data) = board.dataForType(&NSString::from_str(kind)) {
            let bytes = data.to_vec();
            if smd_portable::sniff_image(&bytes).is_some() {
                return vec![(bytes, "image.png".into())];
            }
        }
    }
    let Some(tiff) = board.dataForType(&NSString::from_str("public.tiff")) else { return Vec::new() };
    #[allow(unused_unsafe)]
    let png = unsafe {
        NSBitmapImageRep::imageRepWithData(&tiff)
            .and_then(|image| image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()))
    };
    png.map(|png| vec![(png.to_vec(), "image.png".into())]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF";

    #[test]
    fn a_pasted_picture_is_kept_beside_a_markdown_note_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut container = Container::Markdown { bom: false };
        let target = store(dir.path(), &mut container, PNG, "image.png").unwrap();
        assert!(target.starts_with("assets/image-") && target.ends_with(".png"));
        assert_eq!(std::fs::read(dir.path().join(&target)).unwrap(), PNG);
        assert_eq!(store(dir.path(), &mut container, PNG, "image.png").unwrap(), target);
        assert_eq!(markdown(&[target.clone(), target.clone()]), format!("![Image]({target})\n\n![Image]({target})"));
        let svg = store(dir.path(), &mut container, b"<svg/>", "plot.svg").unwrap();
        assert!(svg.starts_with("assets/plot-") && svg.ends_with(".svg"));
    }

    #[test]
    fn a_portable_note_embeds_its_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let mut container = Container::portable();
        let target = store(dir.path(), &mut container, PNG, "shot.png").unwrap();
        let Container::Portable { note: Note::Portable { document, .. } } = &container else { panic!() };
        assert_eq!(smd_portable::image_bytes(&document.assets[&target]).unwrap().1, PNG);
        assert!(!dir.path().join("assets").exists());
        assert!(store(dir.path(), &mut Container::portable(), b"text", "a.txt").is_err());
    }

    #[test]
    fn the_new_note_folder_is_downloads_else_home() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(new_note_folder_in(Some(home.path())), home.path());
        std::fs::create_dir(home.path().join("Downloads")).unwrap();
        assert_eq!(new_note_folder_in(Some(home.path())), home.path().join("Downloads"));
        assert_eq!(new_note_folder_in(None), std::env::temp_dir());
    }

    #[test]
    fn a_picture_is_its_own_paragraph_as_gtk_inserts_blocks() {
        let image = "![a](assets/a.png)";
        assert_eq!(block("", "", image), "![a](assets/a.png)\n");
        assert_eq!(block("text", "", image), "\n\n![a](assets/a.png)\n");
        assert_eq!(block("t\n", "more", image), "\n![a](assets/a.png)\n\n");
        assert_eq!(block("t\n\n", "\n\nx", image), "![a](assets/a.png)");
        assert_eq!(block("ab", "\nx", image), "\n\n![a](assets/a.png)\n");
    }

    #[test]
    fn only_a_drop_of_pictures_is_an_image_drop() {
        assert!(all_pictures(&["/a/b.PNG".into(), "/a/c.jpeg".into(), "/a/d.svg".into()]));
        assert!(!all_pictures(&["/a/b.png".into(), "/a/notes.pdf".into()]));
        assert!(!all_pictures(&[]));
    }

    #[test]
    fn dropped_pictures_are_copied_beside_the_note_or_linked_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let (notes, finder) = (dir.path().join("Course"), dir.path().join("Desktop"));
        std::fs::create_dir_all(notes.join("figures")).unwrap();
        std::fs::create_dir_all(&finder).unwrap();
        std::fs::write(finder.join("Moon shot.jpg"), JPEG).unwrap();
        std::fs::write(notes.join("figures/graph 1.png"), PNG).unwrap();
        std::fs::write(finder.join("broken.png"), b"not a picture").unwrap();
        let note = notes.join("note.md");
        let mut container = Container::Markdown { bom: false };
        let paths = [finder.join("Moon shot.jpg"), notes.join("figures/graph 1.png"), finder.join("broken.png"), finder.join("gone.png")];
        let dropped = drop_files(&paths, Some(&note), Path::new("/nowhere"), &mut container);
        assert_eq!(dropped.markdown.len(), 2);
        let copied = dropped.markdown[0].strip_prefix("![Moon shot](").and_then(|rest| rest.strip_suffix(')')).unwrap();
        assert!(copied.starts_with("assets/moon-shot-") && copied.ends_with(".jpg"));
        assert_eq!(std::fs::read(notes.join(copied)).unwrap(), JPEG);
        // Already in the note's folder: linked where it is, not copied.
        assert_eq!(dropped.markdown[1], "![graph 1](<figures/graph 1.png>)");
        assert!(dropped.failure.is_some() && dropped.untitled.is_empty());
        assert!(finder.join("Moon shot.jpg").exists());
    }

    #[test]
    fn untitled_pictures_wait_in_the_new_note_folder_and_follow_the_first_save() {
        let dir = tempfile::tempdir().unwrap();
        let (downloads, course) = (dir.path().join("Downloads"), dir.path().join("Course"));
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::create_dir_all(course.join("assets")).unwrap();
        std::fs::write(dir.path().join("shot.png"), PNG).unwrap();
        let mut untitled = Container::Markdown { bom: false };
        let dropped = drop_files(&[dir.path().join("shot.png")], None, &downloads, &mut untitled);
        let target = dropped.markdown[0].strip_prefix("![shot](").and_then(|rest| rest.strip_suffix(')')).unwrap().to_owned();
        assert_eq!(dropped.untitled, vec![downloads.join(&target)]);
        assert_eq!(std::fs::read(downloads.join(&target)).unwrap(), PNG);
        // A pasted one waits there too; one already beside the note stays.
        let pasted = store(&downloads, &mut untitled, JPEG, "image.png").unwrap();
        std::fs::write(course.join(&pasted), b"kept").unwrap();
        let mut stored = dropped.untitled.clone();
        stored.push(downloads.join(&pasted));
        stored.push(downloads.join("assets/gone.png"));
        stored.push(dir.path().join("elsewhere.png"));
        assert!(!move_untitled(&stored, &course.join("note.md"), &mut untitled).unwrap());
        assert_eq!(std::fs::read(course.join(&target)).unwrap(), PNG);
        assert!(!downloads.join(&target).exists());
        assert_eq!(std::fs::read(course.join(&pasted)).unwrap(), b"kept");
        assert!(downloads.join(&pasted).exists());
        assert!(dir.path().join("shot.png").exists());
        // Saved where it already was: nothing moves.
        assert!(!move_untitled(&[course.join(&target)], &course.join("note.md"), &mut untitled).unwrap());
        assert!(course.join(&target).exists());
    }

    #[test]
    fn untitled_pictures_go_inside_a_note_first_saved_as_smd() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("Downloads");
        let target = store(&downloads, &mut Container::Markdown { bom: false }, PNG, "image.png").unwrap();
        let mut container = Container::portable();
        let bundle = dir.path().join("Course/bundle.smd");
        assert!(move_untitled(&[downloads.join(&target)], &bundle, &mut container).unwrap());
        let Container::Portable { note: Note::Portable { document, .. } } = &container else { panic!() };
        assert_eq!(smd_portable::image_bytes(&document.assets[&target]).unwrap().1, PNG);
        assert!(!downloads.join(&target).exists() && !downloads.join("assets").exists());
        assert!(!dir.path().join("Course/assets").exists());
    }
}
