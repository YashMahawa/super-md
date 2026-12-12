use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use smd_document::held::HeldPicture;
use smd_portable::{Note, PortableDocument, MAX_FILE};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct OpenNote {
    pub path: PathBuf,
    pub note: Arc<Note>,
    loaded: [u8; 32],
}

impl OpenNote {
    pub fn open(path: &Path) -> Result<Self> {
        let path = fs::canonicalize(path)?;
        let content = read_bounded(&path)?;
        let loaded = Sha256::digest(&content).into();
        let note = Note::decode(content, extension(&path))?;
        let opened = Self {
            path,
            note: Arc::new(note),
            loaded,
        };
        if opened.markdown().contains('\0') {
            bail!("The note contains a NUL character.");
        }
        Ok(opened)
    }

    pub fn markdown(&self) -> &str {
        match self.note.as_ref() {
            Note::Markdown { text, .. } => text,
            Note::Portable { document, .. } => &document.markdown,
        }
    }

    pub fn insert_asset(&mut self, bytes: &[u8], name_hint: &str) -> Result<String> {
        let target = asset_target(bytes, name_hint)?;
        self.adopt_asset(&target, bytes)?;
        Ok(target)
    }

    /// Keep `bytes` as the note's image `target` (`assets/…`): embedded in a
    /// portable note, else written beside it.
    pub fn adopt_asset(&mut self, target: &str, bytes: &[u8]) -> Result<()> {
        let hash = Sha256::digest(bytes);
        let file = target.strip_prefix("assets/").context("Not an asset path")?;
        if bytes.len() > smd_portable::MAX_IMAGE {
            bail!("Image exceeds 25 MB.");
        }
        if file.is_empty() || file.contains(['/', '\\']) || file.starts_with('.') {
            bail!("Not an asset path");
        }
        match self.note.as_ref() {
            Note::Portable {
                document,
                compressed,
            } => {
                let mut updated = clone_portable(document);
                updated.markdown.clone_from(&document.markdown);
                let data = smd_portable::asset_data(target, bytes)?;
                if document
                    .assets
                    .get(target)
                    .is_some_and(|previous| previous != &data)
                {
                    bail!("An image already uses this filename.");
                }
                updated.assets.insert(target.to_owned(), data);
                self.note = Arc::new(Note::Portable {
                    document: updated,
                    compressed: *compressed,
                });
            }
            Note::Markdown { .. } => {
                let parent = self.path.parent().context("Missing note folder")?;
                let folder = parent.join("assets");
                fs::create_dir_all(&folder)?;
                let folder = folder.canonicalize()?;
                if !folder.starts_with(parent) {
                    bail!("The asset folder points outside the note folder.");
                }
                let output = folder.join(file);
                if output.exists() {
                    if fingerprint(&output)? != <[u8; 32]>::from(hash) {
                        bail!("An image already uses this filename.");
                    }
                } else {
                    write_atomic(&output, bytes, None, false)?;
                }
            }
        }
        Ok(())
    }

    /// Whether another program changed the note since it was opened or saved.
    pub fn changed_on_disk(&self) -> bool {
        fingerprint(&self.path).is_ok_and(|now| now != self.loaded)
    }

    pub fn save(&mut self, markdown: String) -> Result<()> {
        if fingerprint(&self.path)? != self.loaded {
            bail!("The note changed on disk. Use Save As to save a separate copy.");
        }
        let note = match self.note.as_ref() {
            Note::Markdown { text, utf8_bom } => Note::Markdown {
                text: if text.contains("\r\n") && !text.replace("\r\n", "").contains('\n') {
                    markdown.replace('\n', "\r\n")
                } else {
                    markdown
                },
                utf8_bom: *utf8_bom,
            },
            Note::Portable {
                document,
                compressed,
            } => Note::Portable {
                document: PortableDocument {
                    markdown,
                    ..clone_portable(document)
                },
                compressed: *compressed,
            },
        };
        let bytes = encode(&note)?;
        let permissions = fs::metadata(&self.path)?.permissions();
        write_atomic(&self.path, &bytes, Some(permissions), true)?;
        self.loaded = Sha256::digest(&bytes).into();
        self.note = Arc::new(note);
        Ok(())
    }
}

/// The asset path an image gets: `assets/` + its stem, a hash stamp and the
/// extension its bytes say.
pub fn asset_target(bytes: &[u8], name_hint: &str) -> Result<String> {
    if bytes.len() > smd_portable::MAX_IMAGE {
        bail!("Image exceeds 25 MB.");
    }
    let extension = match smd_portable::sniff_image(bytes) {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("image/avif") => "avif",
        _ if smd_portable::asset_mime(name_hint) == Some("image/svg+xml")
            && std::str::from_utf8(bytes).is_ok() =>
        {
            "svg"
        }
        _ => bail!("Choose a PNG, JPEG, GIF, WebP, AVIF, or SVG image."),
    };
    let hash = Sha256::digest(bytes);
    let stamp: String = hash[..8].iter().map(|byte| format!("{byte:02x}")).collect();
    let stem = Path::new(name_hint)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("image");
    let file = smd_document::editing::asset_file_name(stem, &stamp, extension);
    Ok(format!("assets/{file}"))
}

/// An image for a note not yet saved: kept in `folder/assets` (the new-note
/// folder, where Save starts); `adopt_untitled_assets` moves it on.
pub fn insert_untitled_asset(folder: &Path, bytes: &[u8], name_hint: &str) -> Result<String> {
    let target = asset_target(bytes, name_hint)?;
    let assets = folder.join("assets");
    fs::create_dir_all(&assets)?;
    let output = folder.join(&target);
    if !output.exists() {
        write_atomic(&output, bytes, None, false)?;
    }
    Ok(target)
}

/// The pictures an Untitled note holds in `from` (the new-note folder),
/// read from its `text` so a note restored from drafts after a restart
/// takes them too. `others` are the texts of the other open notes: a
/// picture one of them, or a note kept in `from`, still mentions is copied
/// rather than moved.
pub fn untitled_pictures(from: &Path, text: &str, others: &[String]) -> Vec<HeldPicture> {
    let kept = smd_document::held::notes_in(from);
    let others: Vec<&str> = others.iter().chain(&kept).map(String::as_str).collect();
    smd_document::held::held_pictures(text, &others)
}

/// After an Untitled note's first save: the pictures it holds under `from`
/// (see `untitled_pictures`) move beside it (or into it, when it is
/// portable) at the same `assets/…` paths, so its links keep working; one
/// still used elsewhere is copied and stays. The caller saves a portable
/// note again.
pub fn adopt_untitled_assets(note: &mut OpenNote, from: &Path, held: &[HeldPicture]) -> Result<()> {
    for picture in held {
        let source = from.join(&picture.target);
        if !fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        let Ok(bytes) = fs::read(&source) else { continue };
        let beside = note.path.parent().map(|parent| parent.join(&picture.target));
        if beside.as_deref() == Some(source.as_path()) {
            continue;
        }
        note.adopt_asset(&picture.target, &bytes)?;
        if !picture.keep {
            let _ = fs::remove_file(&source);
        }
    }
    let _ = fs::remove_dir(from.join("assets"));
    Ok(())
}

/// The picture file a note at `note` links as `target`: relative to the
/// note's folder and inside it. Web and other schemes, absolute paths,
/// drives and network paths (`\\host\share`, which Windows would answer
/// with the person's credentials) give `None` before anything is touched.
pub fn local_picture(note: &Path, target: &str) -> Option<PathBuf> {
    if target.contains(':') || target.starts_with(['/', '\\']) {
        return None;
    }
    let target = target.split(['#', '?']).next()?;
    let path = percent_encoding::percent_decode_str(target).decode_utf8().ok()?;
    // Decoding can reveal `\\host\share` or a drive: never touch either.
    if smd_document::links::is_network_path(&path) || path.contains(':') || Path::new(path.as_ref()).has_root() {
        return None;
    }
    let parent = note.parent()?;
    let local = parent.join(Path::new(path.as_ref())).canonicalize().ok()?;
    local.starts_with(parent).then_some(local)
}

/// An Untitled note's stand-in path in its holding folder (the new-note
/// folder, where its pasted or dropped pictures wait in `assets/` for its
/// first save): the holding folder counts as its folder, so `local_picture`
/// finds them there and nothing outside it. A network folder gives `None`,
/// checked before the disk is touched and again once links are resolved.
pub fn holding_note(folder: &Path) -> Option<PathBuf> {
    if !local_folder(folder) {
        return None;
    }
    let folder = folder.canonicalize().ok()?;
    (local_folder(&folder) && folder.is_dir()).then(|| folder.join("Untitled.md"))
}

/// A folder on this machine: not `\\host\share`, `\\?\UNC\…` or a `\\.\`
/// device; a canonical `\\?\C:\…` is local.
fn local_folder(folder: &Path) -> bool {
    let text = folder.to_string_lossy();
    let plain = match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") || rest.starts_with("UNC/") => return false,
        Some(rest) => rest,
        None => &text,
    };
    !smd_document::links::is_network_path(plain)
}

pub fn create(path: &Path, markdown: String, original: Option<&OpenNote>) -> Result<OpenNote> {
    let path = path
        .parent()
        .context("Missing parent folder")?
        .canonicalize()?
        .join(path.file_name().context("Missing note name")?);
    let note = if matches!(
        extension(&path).to_ascii_lowercase().as_str(),
        "reze" | "smd" | "fmd"
    ) {
        let assets = match original.map(|original| original.note.as_ref()) {
            Some(Note::Portable { document, .. }) => document.assets.clone(),
            _ => Default::default(),
        };
        let document = PortableDocument::new(markdown, assets);
        Note::Portable {
            document,
            compressed: ["smd", "reze"].iter().any(|e| extension(&path).eq_ignore_ascii_case(e)),
        }
    } else {
        if matches!(original.map(|original| original.note.as_ref()), Some(Note::Portable { document, .. }) if !document.assets.is_empty())
        {
            bail!("Choose .reze or .fmd to keep the embedded assets.");
        }
        Note::Markdown {
            text: markdown,
            utf8_bom: false,
        }
    };
    let bytes = encode(&note)?;
    let loaded = Sha256::digest(&bytes).into();
    write_atomic(&path, &bytes, None, false)?;
    Ok(OpenNote {
        path,
        note: Arc::new(note),
        loaded,
    })
}

fn clone_portable(document: &PortableDocument) -> PortableDocument {
    PortableDocument {
        format: document.format.clone(),
        version: document.version,
        markdown: String::new(),
        assets: document.assets.clone(),
    }
}

fn extension(path: &Path) -> &str {
    path.extension()
        .and_then(|suffix| suffix.to_str())
        .unwrap_or("")
}

fn fingerprint(path: &Path) -> Result<[u8; 32]> {
    let mut file = File::open(path)?.take((MAX_FILE + 1) as u64);
    let mut digest = Sha256::new();
    if std::io::copy(&mut file, &mut digest)? > MAX_FILE as u64 {
        bail!("Note exceeds 120 MB.");
    }
    Ok(digest.finalize().into())
}

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take((MAX_FILE + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE {
        bail!("Note exceeds 120 MB.");
    }
    Ok(bytes)
}

fn encode(note: &Note) -> Result<Vec<u8>> {
    match note {
        Note::Markdown { text, utf8_bom } => {
            let mut bytes = Vec::with_capacity(text.len() + 3);
            if *utf8_bom {
                bytes.extend([0xef, 0xbb, 0xbf]);
            }
            bytes.extend(text.bytes());
            if bytes.len() > MAX_FILE {
                bail!("Note exceeds 120 MB.");
            }
            Ok(bytes)
        }
        Note::Portable {
            document,
            compressed: false,
        } => Ok(document.encode()?.into_bytes()),
        Note::Portable {
            document,
            compressed: true,
        } => document.encode_compressed(),
    }
}

pub fn write_atomic(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
    replace: bool,
) -> Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing parent folder")?)?;
    temp.write_all(bytes)?;
    if let Some(permissions) = permissions {
        temp.as_file().set_permissions(permissions)?;
    }
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserted_asset_survives_portable_save_and_markdown_uses_a_relative_copy() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
        let bundle = temp.path().join("note.smd");
        let mut note = create(&bundle, String::new(), None).unwrap();
        let target = note.insert_asset(bytes, "My diagram.svg").unwrap();
        note.save(format!("![Diagram]({target})")).unwrap();
        let restored = OpenNote::open(&bundle).unwrap();
        let Note::Portable { document, .. } = restored.note.as_ref() else {
            panic!("Expected a bundle")
        };
        assert_eq!(
            smd_portable::image_bytes(&document.assets[&target])
                .unwrap()
                .1,
            bytes
        );

        let adjacent = temp.path().join("note.md");
        let mut note = create(&adjacent, String::new(), None).unwrap();
        let copied = note.insert_asset(bytes, "My diagram.svg").unwrap();
        assert_eq!(copied, target);
        assert_eq!(fs::read(temp.path().join(copied)).unwrap(), bytes);
    }

    #[test]
    fn untitled_images_follow_the_note_to_where_it_is_first_saved() {
        let temp = tempfile::tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        let new_notes = temp.path().join("Downloads");
        fs::create_dir_all(&new_notes).unwrap();
        let target = insert_untitled_asset(&new_notes, png, "image.png").unwrap();
        assert!(target.starts_with("assets/image-") && target.ends_with(".png"));
        assert_eq!(fs::read(new_notes.join(&target)).unwrap(), png);

        // Saved as Markdown in another folder: the image moves beside it.
        let course = temp.path().join("Course");
        fs::create_dir_all(&course).unwrap();
        let mut note = create(&course.join("note.md"), format!("![Image]({target})"), None).unwrap();
        adopt_untitled_assets(&mut note, &new_notes, &[held(&target, false)]).unwrap();
        assert_eq!(fs::read(course.join(&target)).unwrap(), png);
        assert!(!new_notes.join(&target).exists());

        // Saved as a portable note: the image goes inside it.
        let target = insert_untitled_asset(&new_notes, png, "shot.png").unwrap();
        let bundle = course.join("bundle.smd");
        let text = format!("![Image]({target})");
        let mut note = create(&bundle, text.clone(), None).unwrap();
        adopt_untitled_assets(&mut note, &new_notes, &[held(&target, false)]).unwrap();
        note.save(text).unwrap();
        let reopened = OpenNote::open(&bundle).unwrap();
        let Note::Portable { document, .. } = reopened.note.as_ref() else {
            panic!("Expected a bundle")
        };
        assert_eq!(smd_portable::image_bytes(&document.assets[&target]).unwrap().1, png);
        assert!(adopt_untitled_assets(&mut note, &new_notes, &[held("../escape.png", false)]).is_ok());
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    /// An Untitled note's pictures wait in the new-note folder's assets/:
    /// they resolve there before the first save, and nothing outside it.
    #[test]
    fn untitled_pictures_resolve_in_the_holding_folder() {
        let temp = tempfile::tempdir().unwrap();
        let holding = temp.path().join("Downloads");
        fs::create_dir_all(holding.join("assets")).unwrap();
        fs::write(holding.join("assets/image-1.png"), PNG).unwrap();
        fs::write(holding.join("assets/my shot-2.png"), PNG).unwrap();
        fs::write(temp.path().join("outside.png"), PNG).unwrap();
        let note = holding_note(&holding).unwrap();
        let canonical = holding.canonicalize().unwrap();
        assert_eq!(note.parent(), Some(canonical.as_path()));
        assert_eq!(local_picture(&note, "assets/image-1.png"), Some(canonical.join("assets/image-1.png")));
        assert_eq!(local_picture(&note, "./assets/my%20shot-2.png#x"), Some(canonical.join("assets/my shot-2.png")));
        // Kept inside the holding folder, as for a saved note's folder.
        for target in [
            "../outside.png",
            "assets/../../outside.png",
            "%2E%2E/outside.png",
            "assets/missing.png",
            "/outside.png",
            "C:/outside.png",
            "%5C%5Chost/share/a.png",
            "%2F%2Fhost/share/a.png",
            "file:///C:/outside.png",
            "https://example.com/a.png",
        ] {
            assert_eq!(local_picture(&note, target), None, "{target}");
        }
        // Not a folder: no holding folder.
        assert_eq!(holding_note(&holding.join("assets/image-1.png")), None);
        assert_eq!(holding_note(&temp.path().join("gone")), None);
    }

    #[test]
    fn a_network_holding_folder_is_never_used() {
        for folder in [r"\\host\share\Downloads", "//host/share", r"\\?\UNC\host\share", r"\\.\pipe\x"] {
            assert!(!local_folder(Path::new(folder)), "{folder}");
            assert_eq!(holding_note(Path::new(folder)), None, "{folder}");
        }
        assert!(local_folder(Path::new(r"\\?\C:\Users\dev\Downloads")));
        assert!(local_folder(Path::new("C:/Users/dev/Downloads")));
    }

    fn held(target: &str, keep: bool) -> HeldPicture {
        HeldPicture { target: target.to_owned(), keep }
    }

    /// After a restart nothing remembers which pictures an Untitled note was
    /// given: its first save reads them from the text it was restored with,
    /// and copies one that another note still links.
    #[test]
    fn a_restored_untitled_note_takes_its_pictures_on_first_save() {
        let temp = tempfile::tempdir().unwrap();
        let new_notes = temp.path().join("Downloads");
        let course = temp.path().join("Course");
        fs::create_dir_all(new_notes.join("assets")).unwrap();
        fs::create_dir_all(&course).unwrap();
        for name in ["shot-1.png", "shared-2.png", "saved-3.png", "stray-4.png"] {
            fs::write(new_notes.join("assets").join(name), [PNG, name.as_bytes()].concat()).unwrap();
        }
        // A note saved in the new-note folder uses one picture.
        fs::write(new_notes.join("Lecture.md"), "![x](assets/saved-3.png)").unwrap();
        let restored = "# Draft\n\n![Image](assets/shot-1.png)\n\n![Image](assets/shared-2.png)\n\n![Image](assets/saved-3.png)\n";
        // Another open Untitled note still links one of them.
        let others = ["![Image](assets/shared-2.png)".to_owned()];
        let pictures = untitled_pictures(&new_notes, restored, &others);
        assert_eq!(
            pictures,
            [held("assets/shot-1.png", false), held("assets/shared-2.png", true), held("assets/saved-3.png", true)]
        );
        let mut note = create(&course.join("note.md"), restored.to_owned(), None).unwrap();
        adopt_untitled_assets(&mut note, &new_notes, &pictures).unwrap();
        for name in ["shot-1.png", "shared-2.png", "saved-3.png"] {
            assert_eq!(fs::read(course.join("assets").join(name)).unwrap(), [PNG, name.as_bytes()].concat(), "{name} beside the note");
        }
        // Moved when only this note used it; copied where others still link it.
        assert!(!new_notes.join("assets/shot-1.png").exists());
        assert!(new_notes.join("assets/shared-2.png").exists());
        assert!(new_notes.join("assets/saved-3.png").exists());
        // A picture the note does not link never moves.
        assert!(new_notes.join("assets/stray-4.png").exists());
        assert!(!course.join("assets/stray-4.png").exists());

        // Saved as a portable note: a shared picture goes inside it and stays.
        let shared = "![Image](assets/shared-2.png)";
        let bundle = course.join("bundle.fmd");
        let mut note = create(&bundle, shared.to_owned(), None).unwrap();
        let pictures = untitled_pictures(&new_notes, shared, &others);
        assert_eq!(pictures, [held("assets/shared-2.png", true)]);
        adopt_untitled_assets(&mut note, &new_notes, &pictures).unwrap();
        note.save(shared.to_owned()).unwrap();
        let reopened = OpenNote::open(&bundle).unwrap();
        let Note::Portable { document, .. } = reopened.note.as_ref() else {
            panic!("Expected a bundle")
        };
        assert!(document.assets.contains_key("assets/shared-2.png"));
        assert!(new_notes.join("assets/shared-2.png").exists());
    }

    /// Saved straight into the new-note folder: its pictures are already
    /// beside it and stay where they are.
    #[test]
    fn an_untitled_note_saved_in_the_new_note_folder_keeps_its_pictures() {
        let temp = tempfile::tempdir().unwrap();
        let new_notes = temp.path().join("Downloads");
        fs::create_dir_all(new_notes.join("assets")).unwrap();
        fs::write(new_notes.join("assets/shot-1.png"), b"png").unwrap();
        let text = "![Image](assets/shot-1.png)";
        let mut note = create(&new_notes.join("note.md"), text.to_owned(), None).unwrap();
        let pictures = untitled_pictures(&new_notes, text, &[]);
        adopt_untitled_assets(&mut note, &new_notes.canonicalize().unwrap(), &pictures).unwrap();
        assert_eq!(fs::read(new_notes.join("assets/shot-1.png")).unwrap(), b"png");
    }

    #[test]
    fn existing_markdown_keeps_bom_and_crlf_and_detects_external_edits() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("note.md");
        fs::write(&path, b"\xef\xbb\xbf# Old\r\n").unwrap();
        let mut note = OpenNote::open(&path).unwrap();
        note.save("# New\n".into()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"\xef\xbb\xbf# New\r\n");
        fs::write(&path, "Outside").unwrap();
        assert!(note.save("Local".into()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "Outside");
    }

    #[test]
    fn portable_edits_keep_embedded_assets_and_save_as_cannot_clobber() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("note.smd");
        let assets = [(
            "assets/drawing.svg".into(),
            smd_portable::asset_data(
                "assets/drawing.svg",
                b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            )
            .unwrap(),
        )]
        .into();
        let portable = PortableDocument::new("# Sample".into(), assets);
        fs::write(&path, portable.encode_compressed().unwrap()).unwrap();
        let mut note = OpenNote::open(&path).unwrap();
        note.save("Edited".into()).unwrap();
        assert!(fs::read(&path).unwrap().starts_with(&[0x1f, 0x8b]));
        let reopened = OpenNote::open(&path).unwrap();
        let Note::Portable { document, .. } = reopened.note.as_ref() else {
            panic!("Expected a portable note");
        };
        assert_eq!(document.markdown, "Edited");
        assert_eq!(document.assets, portable.assets);
        assert!(create(&path, "Overwrite".into(), None).is_err());
    }
}
