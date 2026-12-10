use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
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
        let target = format!("assets/{file}");
        match self.note.as_ref() {
            Note::Portable {
                document,
                compressed,
            } => {
                let mut updated = clone_portable(document);
                updated.markdown.clone_from(&document.markdown);
                let data = smd_portable::asset_data(&target, bytes)?;
                if document
                    .assets
                    .get(&target)
                    .is_some_and(|previous| previous != &data)
                {
                    bail!("An image already uses this filename.");
                }
                updated.assets.insert(target.clone(), data);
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
        Ok(target)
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
            bail!("Choose .smd or .fmd to keep the embedded assets.");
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
