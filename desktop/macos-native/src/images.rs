//! Pictures pasted into a note, as GTK and Windows take them: a screenshot
//! or copied image, or image files copied in Finder, are kept with the note
//! (beside a Markdown note in `assets/`, inside a portable `.smd`) and go in
//! at the caret as `![Image](assets/…)`. The storing is platform-free and
//! tested everywhere; reading the pasteboard is AppKit's.

use std::path::Path;

use smd_portable::Note;

use crate::note::Container;

/// GTK's limit for one paste of image files.
pub const MAX_FILES: usize = 24;

/// Keep `bytes` with the note at `path` and return its Markdown target.
pub fn store(path: Option<&Path>, container: &mut Container, bytes: &[u8], name_hint: &str) -> anyhow::Result<String> {
    if bytes.len() > smd_portable::MAX_IMAGE {
        anyhow::bail!("Images up to 25 MB can be added to a note.");
    }
    let extension = match smd_portable::sniff_image(bytes) {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("image/avif") => "avif",
        _ => anyhow::bail!("Choose a PNG, JPEG, GIF, WebP or AVIF image."),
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
            let Some(folder) = path.and_then(Path::parent) else {
                anyhow::bail!("Save the note first so its images have a folder to live in.");
            };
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

/// A stable stamp from the image's bytes (FNV-1a), so pasting the same
/// picture twice reuses its file.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// The pictures on the general pasteboard, as (bytes, name): image files
/// copied in Finder (up to [`MAX_FILES`]), else one copied image (a TIFF,
/// as screenshots and Preview copy, becomes a PNG). Empty for text.
#[cfg(target_os = "macos")]
pub fn from_pasteboard() -> Vec<(Vec<u8>, String)> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard};
    use objc2_foundation::{NSDictionary, NSString, NSURL};
    let board = NSPasteboard::generalPasteboard();
    let mut files = Vec::new();
    if let Some(items) = board.pasteboardItems() {
        for item in items.iter() {
            let Some(url) = item.stringForType(&NSString::from_str("public.file-url")) else { continue };
            let Some(path) = NSURL::URLWithString(&url).and_then(|url| url.path()) else { continue };
            files.push(std::path::PathBuf::from(path.to_string()));
        }
    }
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

    #[test]
    fn a_pasted_picture_is_kept_beside_a_markdown_note_once() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("note.md");
        let mut container = Container::Markdown { bom: false };
        let target = store(Some(&note), &mut container, PNG, "image.png").unwrap();
        assert!(target.starts_with("assets/image-") && target.ends_with(".png"));
        assert_eq!(std::fs::read(dir.path().join(&target)).unwrap(), PNG);
        assert_eq!(store(Some(&note), &mut container, PNG, "image.png").unwrap(), target);
        assert_eq!(markdown(&[target.clone(), target.clone()]), format!("![Image]({target})\n\n![Image]({target})"));
    }

    #[test]
    fn a_portable_note_embeds_and_an_unsaved_one_says_why_not() {
        let mut container = Container::portable();
        let target = store(None, &mut container, PNG, "shot.png").unwrap();
        let Container::Portable { note: Note::Portable { document, .. } } = &container else { panic!() };
        assert_eq!(smd_portable::image_bytes(&document.assets[&target]).unwrap().1, PNG);
        let error = store(None, &mut Container::Markdown { bom: false }, PNG, "a.png").unwrap_err();
        assert!(error.to_string().contains("Save the note first"));
        assert!(store(None, &mut Container::portable(), b"text", "a.txt").is_err());
    }
}
