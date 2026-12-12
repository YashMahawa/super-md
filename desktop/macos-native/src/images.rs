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

/// The pictures an Untitled note holds in `folder` (the new-note folder's
/// `assets/`), read from its `text`, so a note brought back from drafts after
/// a restart takes them along too: only pictures it links as
/// `assets/<file>`. `others` are the texts of the other open notes; a
/// picture one of them, or a note kept in `folder`, still mentions is
/// copied on the first save rather than moved (`smd_document::held`).
pub fn untitled_pictures(folder: &Path, text: &str, others: &[String]) -> Vec<smd_document::held::HeldPicture> {
    let kept = smd_document::held::notes_in(folder);
    let others: Vec<&str> = others.iter().chain(&kept).map(String::as_str).collect();
    smd_document::held::held_pictures(text, &others)
}

/// The pictures waiting in `folder` that an Untitled note's `text` links
/// (to show them, and to know it holds some, when it is brought back).
pub fn waiting(folder: &Path, text: &str) -> Vec<PathBuf> {
    smd_document::held::held_pictures(text, &[]).into_iter().map(|picture| folder.join(picture.target)).filter(|path| path.is_file()).collect()
}

/// After an Untitled note's first save to `note`: the pictures it holds in
/// `folder` (`held`, each `assets/<file>`, see `untitled_pictures`) move
/// beside it at the same paths, or into it when it is portable, so its links
/// keep working; one still used elsewhere is copied and stays. True when a
/// portable note took them and must be written again. A same-named picture
/// already beside the note is kept.
pub fn move_untitled(folder: &Path, held: &[smd_document::held::HeldPicture], note: &Path, container: &mut Container) -> anyhow::Result<bool> {
    let mut embedded = false;
    for picture in held {
        let Some(file) = picture.target.strip_prefix("assets/") else { continue };
        if file.is_empty() || file.starts_with('.') || file.contains(['/', '\\']) {
            continue;
        }
        let source = folder.join(&picture.target);
        if !std::fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        let target = picture.target.clone();
        match container {
            Container::Portable { note: Note::Portable { document, .. } } => {
                if !document.assets.contains_key(&target) {
                    let data = smd_portable::asset_data(&target, &std::fs::read(&source)?)?;
                    document.assets.insert(target, data);
                    embedded = true;
                }
                if !picture.keep {
                    std::fs::remove_file(&source)?;
                }
            }
            _ => {
                let Some(beside) = note.parent().map(|folder| folder.join(&target)) else { continue };
                if beside == source {
                    continue;
                }
                if beside.exists() {
                    // The same picture (its name is its bytes' stamp) is
                    // already there: the copy in the new-note folder goes.
                    if !picture.keep && std::fs::read(&beside).ok() == std::fs::read(&source).ok() {
                        std::fs::remove_file(&source)?;
                    }
                } else {
                    std::fs::create_dir_all(beside.parent().unwrap_or(Path::new(".")))?;
                    if picture.keep {
                        std::fs::copy(&source, &beside)?;
                    } else if std::fs::rename(&source, &beside).is_err() {
                        std::fs::copy(&source, &beside)?;
                        std::fs::remove_file(&source)?;
                    }
                }
            }
        }
    }
    // The new-note folder's assets folder goes when nothing else is in it.
    let _ = std::fs::remove_dir(folder.join("assets"));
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
    const GIF: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0";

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
        let text = format!("{}\n\n![Image]({pasted})\n\n![Image](assets/gone.png)\n", dropped.markdown[0]);
        let held = untitled_pictures(&downloads, &text, &[]);
        assert_eq!(held.len(), 3);
        assert!(!move_untitled(&downloads, &held, &course.join("note.md"), &mut untitled).unwrap());
        assert_eq!(std::fs::read(course.join(&target)).unwrap(), PNG);
        assert!(!downloads.join(&target).exists());
        assert_eq!(std::fs::read(course.join(&pasted)).unwrap(), b"kept");
        assert!(downloads.join(&pasted).exists());
        assert!(dir.path().join("shot.png").exists());
        // Saved where it already was: nothing moves.
        assert!(!move_untitled(&course, &untitled_pictures(&course, &text, &[]), &course.join("note.md"), &mut untitled).unwrap());
        assert!(course.join(&target).exists());
    }

    /// After a restart nothing remembers which pictures an Untitled note
    /// pasted: brought back from drafts, it finds them from its text, and
    /// its first save moves them, keeping those other notes still use and
    /// never touching ones it does not link.
    #[test]
    fn a_restored_untitled_note_takes_its_pictures_on_first_save() {
        let dir = tempfile::tempdir().unwrap();
        let (downloads, course) = (dir.path().join("Downloads"), dir.path().join("Course"));
        let mut untitled = Container::Markdown { bom: false };
        let mine = store(&downloads, &mut untitled, PNG, "shot.png").unwrap();
        let shared = store(&downloads, &mut untitled, JPEG, "shared.jpg").unwrap();
        let saved = store(&downloads, &mut untitled, GIF, "saved.gif").unwrap();
        let stray = store(&downloads, &mut untitled, b"<svg/>", "stray.svg").unwrap();
        // A note kept in the new-note folder uses one of them.
        std::fs::write(downloads.join("Lecture.md"), format!("![x]({saved})")).unwrap();
        // The draft as the session brings it back, with no list of pictures.
        let restored = format!("# Draft\n\n![shot]({mine})\n\n![shared]({shared})\n\n![saved]({saved})\n");
        let mut found = waiting(&downloads, &restored);
        found.sort();
        let mut expected = vec![downloads.join(&mine), downloads.join(&shared), downloads.join(&saved)];
        expected.sort();
        assert_eq!(found, expected);
        // Another open Untitled note still links one.
        let others = [format!("![Image]({shared})")];
        let held = untitled_pictures(&downloads, &restored, &others);
        assert!(!move_untitled(&downloads, &held, &course.join("note.md"), &mut untitled).unwrap());
        for target in [&mine, &shared, &saved] {
            assert!(course.join(target).is_file(), "{target} beside the note");
        }
        assert!(!downloads.join(&mine).exists());
        assert!(downloads.join(&shared).exists() && downloads.join(&saved).exists());
        assert!(downloads.join(&stray).exists() && !course.join(&stray).exists());

        // First saved as .smd: the pictures go inside; shared ones stay.
        let again = store(&downloads, &mut untitled, PNG, "again.png").unwrap();
        let text = format!("![a]({again})\n\n![s]({shared})");
        let mut container = Container::portable();
        let held = untitled_pictures(&downloads, &text, &others);
        assert!(move_untitled(&downloads, &held, &dir.path().join("Course/bundle.smd"), &mut container).unwrap());
        let Container::Portable { note: Note::Portable { document, .. } } = &container else { panic!() };
        assert!(document.assets.contains_key(&again) && document.assets.contains_key(&shared));
        assert!(!downloads.join(&again).exists() && downloads.join(&shared).exists());
        assert!(downloads.join(&stray).exists());
    }

    #[test]
    fn untitled_pictures_go_inside_a_note_first_saved_as_smd() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("Downloads");
        let target = store(&downloads, &mut Container::Markdown { bom: false }, PNG, "image.png").unwrap();
        let mut container = Container::portable();
        let bundle = dir.path().join("Course/bundle.smd");
        let held = untitled_pictures(&downloads, &format!("![Image]({target})"), &[]);
        assert!(move_untitled(&downloads, &held, &bundle, &mut container).unwrap());
        let Container::Portable { note: Note::Portable { document, .. } } = &container else { panic!() };
        assert_eq!(smd_portable::image_bytes(&document.assets[&target]).unwrap().1, PNG);
        assert!(!downloads.join(&target).exists() && !downloads.join("assets").exists());
        assert!(!dir.path().join("Course/assets").exists());
    }
}
