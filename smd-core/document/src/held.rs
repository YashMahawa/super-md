//! Pictures an Untitled note holds in the new-note folder.
//!
//! A picture pasted or dropped into a note that has no file yet waits in the
//! new-note folder's `assets/` and is linked as `assets/<file>`; the note's
//! first save moves it beside the note so the link keeps working. Which
//! pictures those are is read from the note's own text, not remembered, so
//! a note brought back from drafts after a restart takes its pictures along
//! too. Only pictures the note links as `assets/<file>` are taken, and one
//! that something else still mentions (another open note, a note kept in the
//! new-note folder, or this note in some other way) is copied, never moved.

use std::path::Path;

use pulldown_cmark::{Event, LinkType, Tag};

/// One picture an Untitled note's first save takes from the new-note
/// folder's `assets/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPicture {
    /// `assets/<file>`: where it waits under the new-note folder, and where
    /// it goes beside the saved note.
    pub target: String,
    /// Something else still mentions it: copy it and leave the original.
    pub keep: bool,
}

/// Picture extensions a held picture can have (the ones Reze stores).
const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "avif", "svg"];

/// Note extensions read when looking for other users of a held picture.
const NOTES: [&str; 6] = ["md", "markdown", "smd", "reze", "fmd", "txt"];

/// A note larger than this in the new-note folder is not read.
const MAX_NOTE: u64 = 8 * 1024 * 1024;

/// The pictures `note` (an Untitled note's text) holds: every picture it
/// links as `assets/<file>` (an inline or reference image, `./` allowed),
/// once each, in order. `others` are the texts of every other note that may
/// use the same folder (other open notes, `notes_in` the new-note folder):
/// a picture any of them mentions is marked `keep`, as is one this note also
/// mentions other than by such a link (an absolute path, `../`, HTML).
pub fn held_pictures(note: &str, others: &[&str]) -> Vec<HeldPicture> {
    let mut links: Vec<(String, usize)> = Vec::new();
    for (event, _) in crate::Prepared::new(note).events() {
        let Event::Start(Tag::Image { link_type, dest_url, .. }) = event else { continue };
        if !matches!(
            link_type,
            LinkType::Inline | LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
        ) {
            continue;
        }
        let Some(file) = held_file(&dest_url) else { continue };
        match links.iter_mut().find(|(known, _)| *known == file) {
            Some((_, count)) => *count += 1,
            None => links.push((file, 1)),
        }
    }
    links
        .iter()
        .map(|(file, count)| {
            let elsewhere = others.iter().any(|other| mentions(other, file) > 0);
            // More mentions than links (a reference definition is one
            // mention for many images): the note uses it another way too.
            let otherwise = mentions(note, file) > *count;
            HeldPicture { target: format!("assets/{file}"), keep: elsewhere || otherwise }
        })
        .collect()
}

/// The file name a link destination names when it is `assets/<file>`
/// relative to the note: one picture file, not hidden, no `..`.
fn held_file(destination: &str) -> Option<String> {
    let path = destination.split(['#', '?']).next()?;
    if path.contains(':') || path.starts_with(['/', '\\']) {
        return None;
    }
    let path = crate::links::percent_decode(path).unwrap_or_else(|| path.to_owned());
    let mut parts = path.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".");
    let (Some(folder), Some(file), None) = (parts.next(), parts.next(), parts.next()) else { return None };
    if folder != "assets" || file == ".." || file.starts_with('.') {
        return None;
    }
    let extension = file.rsplit_once('.')?.1.to_ascii_lowercase();
    PICTURES.contains(&extension.as_str()).then(|| file.to_owned())
}

/// How many times `text` mentions the file name `file`, as written or
/// percent-encoded, anywhere (links, HTML, code, plain words): a generous
/// count, so a picture in doubt is kept.
fn mentions(text: &str, file: &str) -> usize {
    let encoded = encode(file);
    let plain = text.matches(file).count();
    if encoded == file { plain } else { plain + text.matches(encoded.as_str()).count() }
}

fn encode(file: &str) -> String {
    let mut out = String::with_capacity(file.len());
    for byte in file.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The texts of the notes kept directly in `folder` (the new-note folder),
/// for `held_pictures`' `others`: a note saved there may link the same
/// `assets/` pictures.
pub fn notes_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            let note = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| NOTES.contains(&extension.to_ascii_lowercase().as_str()));
            note && entry.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_NOTE)
        })
        .filter_map(|entry| std::fs::read(entry.path()).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(held: &[HeldPicture]) -> Vec<(&str, bool)> {
        held.iter().map(|picture| (picture.target.as_str(), picture.keep)).collect()
    }

    #[test]
    fn a_restored_note_holds_the_pictures_it_links_from_assets() {
        let note = "# Notes\n\n![Image](assets/shot-0011.png)\n\n![a](./assets/b%20c-22.jpg \"t\")\n\n![again](assets/shot-0011.png)\n";
        assert_eq!(targets(&held_pictures(note, &[])), [("assets/shot-0011.png", false), ("assets/b c-22.jpg", false)]);
    }

    #[test]
    fn only_pictures_linked_as_assets_files_are_held() {
        let note = "[link](assets/doc-1.png)\n\n![web](https://x.org/assets/a.png)\n\n![abs](/home/u/Downloads/assets/b.png)\n\n\
                    ![up](../assets/c.png)\n\n![deep](assets/sub/d.png)\n\n![hidden](assets/.e.png)\n\n![text](assets/f.pdf)\n\n\
                    ![file](file:///home/u/Downloads/assets/g.png)\n\n![[assets/h.png]]\n\n`![code](assets/i.png)`\n";
        assert!(held_pictures(note, &[]).is_empty());
    }

    #[test]
    fn a_picture_another_note_mentions_is_kept() {
        let note = "![a](assets/a-1.png)\n\n![b](assets/b-2.png)\n\n![c](assets/my%20c-3.png)";
        let other = "![same](assets/a-1.png)";
        let saved = "<img src=\"assets/my%20c-3.png\">";
        assert_eq!(
            targets(&held_pictures(note, &[other, saved])),
            [("assets/a-1.png", true), ("assets/b-2.png", false), ("assets/my c-3.png", true)]
        );
    }

    #[test]
    fn a_picture_this_note_also_mentions_another_way_is_kept() {
        let note = "![a](assets/a-1.png)\n\n![b](assets/b-2.png)\n\n![abs](/home/u/Downloads/assets/a-1.png)\n\n\
                    ![r][pic]\n![r2][pic]\n\n[pic]: assets/r-3.png\n";
        assert_eq!(
            targets(&held_pictures(note, &[])),
            [("assets/a-1.png", true), ("assets/b-2.png", false), ("assets/r-3.png", false)]
        );
    }

    #[test]
    fn notes_in_reads_only_notes_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("smd-held-notes-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("kept.md"), "![a](assets/a-1.png)").unwrap();
        std::fs::write(dir.join("photo.png"), "assets/b-2.png").unwrap();
        std::fs::write(dir.join("sub/deep.md"), "assets/c-3.png").unwrap();
        assert_eq!(notes_in(&dir), ["![a](assets/a-1.png)"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
