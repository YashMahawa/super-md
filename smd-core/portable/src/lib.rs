//! Portable SMD v1: a bounded UTF-8 JSON envelope. Editors expose only `markdown`.
//! The former FMD envelope remains readable, without silently renaming user files.
use anyhow::{bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use flate2::{bufread::GzDecoder, Compression, GzBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, BufReader, Cursor, Read, Write},
};

pub const MAX_FILE: usize = 120_000_000;
pub const MAX_IMAGE: usize = 25_000_000;
pub const MAX_ASSET_FILENAME_LEN: usize = 150;
pub const MAX_COMPAT_ASSET_FILENAME_LEN: usize = 159;

pub enum Note {
    Markdown {
        text: String,
        utf8_bom: bool,
    },
    Portable {
        document: PortableDocument,
        compressed: bool,
    },
}

impl Note {
    pub fn decode(raw: Vec<u8>, extension: &str) -> Result<Self> {
        if raw.len() > MAX_FILE {
            bail!("Note exceeds 120 MB");
        }
        if raw.starts_with(&[0x1f, 0x8b]) {
            return Ok(Self::Portable {
                document: PortableDocument::decode_bytes(&raw)?,
                compressed: true,
            });
        }
        let mut text = String::from_utf8(raw)?;
        let utf8_bom = text.starts_with('\u{feff}');
        if utf8_bom {
            text.drain(..3);
        }
        if portable_json(&text, extension) {
            Ok(Self::Portable {
                document: PortableDocument::decode(&text)?,
                compressed: false,
            })
        } else {
            Ok(Self::Markdown { text, utf8_bom })
        }
    }

    /// Extract only the note text for indexing. Asset payloads are skipped here
    /// and remain fully validated when the note is opened.
    pub fn searchable_text(raw: Vec<u8>, extension: &str) -> Result<String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TextEnvelope {
            format: String,
            version: u32,
            markdown: String,
            #[serde(rename = "assets")]
            _assets: serde::de::IgnoredAny,
        }
        if raw.len() > MAX_FILE {
            bail!("Note exceeds 120 MB");
        }
        let note: TextEnvelope = if raw.starts_with(&[0x1f, 0x8b]) {
            let gzip = GzDecoder::new(Cursor::new(raw.as_slice()));
            let mut reader = BufReader::new(gzip.take((MAX_FILE + 1) as u64));
            let document = serde_json::from_reader(&mut reader)?;
            let bounded = reader.into_inner();
            if bounded.limit() == 0
                || bounded.into_inner().into_inner().position() != raw.len() as u64
            {
                bail!("Invalid SMD gzip size or trailing data");
            }
            document
        } else {
            let mut text = String::from_utf8(raw)?;
            if text.starts_with('\u{feff}') {
                text.drain(..3);
            }
            if !portable_json(&text, extension) {
                return Ok(text);
            }
            serde_json::from_str(&text)?
        };
        if !["supermd-smd", "supermd-fmd"].contains(&note.format.as_str())
            || note.version != 1
            || note.markdown.len() > 20_000_000
        {
            bail!("Invalid portable note text or version");
        }
        Ok(note.markdown)
    }
}

fn portable_json(text: &str, extension: &str) -> bool {
    #[derive(Deserialize)]
    struct FormatMarker {
        format: Option<String>,
    }
    // Older .smd files can be plain Markdown and portable notes can be renamed.
    text.trim_start().starts_with('{')
        && (serde_json::from_str::<FormatMarker>(text)
            .ok()
            .is_some_and(|header| {
                matches!(
                    header.format.as_deref(),
                    Some("supermd-smd" | "supermd-fmd")
                )
            })
            || (extension.eq_ignore_ascii_case("smd") || extension.eq_ignore_ascii_case("fmd"))
                && text.contains("\"format\""))
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn searchable_notes_preserve_text_and_skip_asset_payloads() {
        let markdown = "# αβ\r\n\nA search match at the end.";
        let document = PortableDocument::new(markdown.into(), BTreeMap::new());
        let compressed = document.encode_compressed().unwrap();
        assert_eq!(
            Note::searchable_text(compressed.clone(), "md").unwrap(),
            markdown
        );
        assert_eq!(
            Note::searchable_text(document.encode().unwrap().into_bytes(), "fmd").unwrap(),
            markdown
        );
        assert_eq!(
            Note::searchable_text(format!("\u{feff}{markdown}").into_bytes(), "smd").unwrap(),
            markdown
        );

        let payload = br#"{"format":"supermd-smd","version":1,"markdown":"text","assets":{"broken.svg":"unopened asset"}}"#;
        assert_eq!(
            Note::searchable_text(payload.to_vec(), "smd").unwrap(),
            "text"
        );
        assert!(Note::decode(payload.to_vec(), "smd").is_err());
        let mut trailing = compressed.clone();
        trailing.push(1);
        assert!(Note::searchable_text(trailing, "smd").is_err());
        assert!(Note::searchable_text(compressed[..compressed.len() - 1].to_vec(), "smd").is_err());
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableDocument {
    pub format: String,
    pub version: u32,
    pub markdown: String,
    pub assets: BTreeMap<String, String>,
}
pub fn asset_mime(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "svg" => Some("image/svg+xml"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}
fn valid_asset_basename(name: &str, max_len: usize) -> bool {
    !name.is_empty()
        && name.len() <= max_len
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn new_asset_name(name: &str) -> bool {
    name.strip_prefix("assets/")
        .is_some_and(|name| valid_asset_basename(name, MAX_ASSET_FILENAME_LEN))
}
pub fn asset_name(name: &str) -> bool {
    name.strip_prefix("assets/")
        .is_some_and(|name| valid_asset_basename(name, MAX_COMPAT_ASSET_FILENAME_LEN))
}
pub fn image_bytes(data: &str) -> Result<(&str, Vec<u8>)> {
    let (header, encoded) = data
        .split_once(",")
        .ok_or_else(|| anyhow::anyhow!("Invalid image data"))?;
    let mime = header
        .strip_prefix("data:")
        .and_then(|s| s.strip_suffix(";base64"))
        .ok_or_else(|| anyhow::anyhow!("Expected a base64 image"))?;
    if ![
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/avif",
        "image/svg+xml",
    ]
    .contains(&mime)
    {
        bail!("Unsupported image type: {mime}");
    }
    if encoded.len() > MAX_IMAGE * 4 / 3 + 4 {
        bail!("Image exceeds 25 MB");
    }
    let bytes = STANDARD.decode(encoded)?;
    if bytes.len() > MAX_IMAGE {
        bail!("Image exceeds 25 MB");
    }
    Ok((mime, bytes))
}
impl PortableDocument {
    pub fn new(markdown: String, assets: BTreeMap<String, String>) -> Self {
        Self {
            format: "supermd-smd".into(),
            version: 1,
            markdown,
            assets,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if !["supermd-smd", "supermd-fmd"].contains(&self.format.as_str()) || self.version != 1 {
            bail!("Unsupported portable SMD format/version");
        }
        if self.markdown.len() > 20_000_000 || self.assets.len() > 512 {
            bail!("FMD document is too large");
        }
        let mut total = 0;
        for (name, data) in &self.assets {
            if !asset_name(name) {
                bail!("Unsafe FMD asset name: {name}");
            }
            let (mime, bytes) = image_bytes(data)?;
            if asset_mime(name) != Some(mime) {
                bail!("FMD image extension does not match its type: {name}");
            }
            total += bytes.len();
            if total > 75_000_000 {
                bail!("FMD assets exceed 75 MB in total");
            }
        }
        Ok(())
    }
    pub fn decode(input: &str) -> Result<Self> {
        if input.len() > MAX_FILE {
            bail!("FMD file exceeds 120 MB");
        }
        let document: Self = serde_json::from_str(input)?;
        document.validate()?;
        Ok(document)
    }
    pub fn encode(&self) -> Result<String> {
        self.validate()?;
        let value = serde_json::to_string(self)?;
        if value.len() > MAX_FILE {
            bail!("FMD file exceeds 120 MB");
        }
        Ok(value)
    }

    /// Encode the unchanged v1 JSON envelope in a deterministic, single-member gzip stream.
    pub fn encode_compressed(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut output = Vec::new();
        {
            let mut gzip = GzBuilder::new()
                .mtime(0)
                .operating_system(255)
                .write(&mut output, Compression::best());
            struct Bounded<'a, W: Write> {
                inner: &'a mut W,
                bytes: usize,
            }
            impl<W: Write> Write for Bounded<'_, W> {
                fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                    if self.bytes.saturating_add(bytes.len()) > MAX_FILE {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "SMD JSON exceeds 120 MB",
                        ));
                    }
                    let written = self.inner.write(bytes)?;
                    self.bytes += written;
                    Ok(written)
                }
                fn flush(&mut self) -> io::Result<()> {
                    self.inner.flush()
                }
            }
            let mut bounded = Bounded {
                inner: &mut gzip,
                bytes: 0,
            };
            serde_json::to_writer(&mut bounded, self)?;
            drop(bounded);
            gzip.finish()?;
        }
        if output.len() > MAX_FILE {
            bail!("Compressed SMD file exceeds 120 MB");
        }
        Ok(output)
    }

    /// Decode legacy JSON or the default gzip-wrapped v1 envelope. Both limits are
    /// applied before JSON parsing, and gzip must contain exactly one complete member.
    pub fn decode_bytes(input: &[u8]) -> Result<Self> {
        if input.len() > MAX_FILE {
            bail!("SMD file exceeds 120 MB");
        }
        if input.starts_with(&[0x1f, 0x8b]) {
            let cursor = Cursor::new(input);
            let mut decoder = GzDecoder::new(cursor);
            let mut json = Vec::new();
            decoder
                .by_ref()
                .take((MAX_FILE + 1) as u64)
                .read_to_end(&mut json)?;
            if json.len() > MAX_FILE {
                bail!("Inflated SMD exceeds 120 MB");
            }
            let consumed = decoder.into_inner().position() as usize;
            if consumed != input.len() {
                bail!("SMD gzip stream contains trailing or concatenated data");
            }
            let document: Self = serde_json::from_slice(&json)?;
            document.validate()?;
            Ok(document)
        } else {
            let text = std::str::from_utf8(input)?;
            Self::decode(text)
        }
    }
}

/// The image type the bytes themselves declare (magic numbers), for the
/// raster formats `.smd` stores; SVG is text and is not sniffed.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"avif" | b"avis") {
        Some("image/avif")
    } else {
        None
    }
}

/// Embed image bytes as the `data:` URL of `.smd` asset `name`
/// (`assets/…`), byte for byte: an animated GIF keeps every frame and its
/// timing, nothing is re-encoded. The name must be a new-asset name, the
/// extension a supported image type matching the bytes, and the size within
/// the per-image limit.
pub fn asset_data(name: &str, bytes: &[u8]) -> Result<String> {
    if !new_asset_name(name) {
        bail!("Unsafe SMD asset name: {name}");
    }
    let Some(mime) = asset_mime(name) else {
        bail!("Unsupported image type: {name}");
    };
    if bytes.len() > MAX_IMAGE {
        bail!("Image exceeds 25 MB");
    }
    if mime != "image/svg+xml" && sniff_image(bytes) != Some(mime) {
        bail!("SMD image extension does not match its contents: {name}");
    }
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// A GIF's logical size and frame count, read from its block structure
/// without decoding pixels; `None` when the bytes are not a well-formed GIF.
/// Viewers use it to bound memory before animating (every decoded frame
/// costs width × height × 4 bytes).
pub fn gif_frames(bytes: &[u8]) -> Option<(u16, u16, usize)> {
    if !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) || bytes.len() < 13 {
        return None;
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]);
    let height = u16::from_le_bytes([bytes[8], bytes[9]]);
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    let mut at = 13 + table(bytes[10]);
    // Skip a run of data sub-blocks; the position after the terminator.
    let sub_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let size = *bytes.get(at)? as usize;
            at += 1 + size;
            if size == 0 {
                return Some(at);
            }
        }
    };
    let mut frames = 0;
    loop {
        match *bytes.get(at)? {
            0x21 => at = sub_blocks(at + 2)?,
            0x2c => {
                let flags = *bytes.get(at + 9)?;
                at = sub_blocks(at + 10 + table(flags) + 1)?;
                frames += 1;
            }
            0x3b => return (frames > 0).then_some((width, height, frames)),
            _ => return None,
        }
    }
}

#[cfg(test)]
mod asset_tests {
    use super::*;

    /// A 2 × 1 GIF89a with two frames of 100 ms that loops forever.
    fn animated_gif() -> Vec<u8> {
        let mut gif = b"GIF89a\x02\x00\x01\x00\x80\x00\x00".to_vec();
        gif.extend_from_slice(&[0xff, 0x00, 0x00, 0x00, 0x00, 0xff]); // red, blue
        gif.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00");
        for _ in 0..2 {
            gif.extend_from_slice(&[0x21, 0xf9, 0x04, 0x00, 0x0a, 0x00, 0x00, 0x00]);
            gif.extend_from_slice(&[0x2c, 0, 0, 0, 0, 0x02, 0x00, 0x01, 0x00, 0x00]);
            gif.extend_from_slice(&[0x02, 0x02, 0x44, 0x01, 0x00]);
        }
        gif.push(0x3b);
        gif
    }

    #[test]
    fn animated_gifs_round_trip_byte_for_byte() {
        let gif = animated_gif();
        assert_eq!(gif_frames(&gif), Some((2, 1, 2)));
        assert_eq!(sniff_image(&gif), Some("image/gif"));
        let data = asset_data("assets/loop-20261205-120000.gif", &gif).unwrap();
        assert!(data.starts_with("data:image/gif;base64,"));
        let mut assets = BTreeMap::new();
        assets.insert("assets/loop-20261205-120000.gif".to_owned(), data);
        let document = PortableDocument::new("![Loop](assets/loop-20261205-120000.gif)\n".into(), assets);
        for raw in [document.encode().unwrap().into_bytes(), document.encode_compressed().unwrap()] {
            let Note::Portable { document, .. } = Note::decode(raw, "smd").unwrap() else { panic!("portable") };
            let (mime, bytes) = image_bytes(&document.assets["assets/loop-20261205-120000.gif"]).unwrap();
            assert_eq!(mime, "image/gif");
            assert_eq!(bytes, gif, "frames and timing survive unchanged");
            assert_eq!(gif_frames(&bytes), Some((2, 1, 2)));
        }
    }

    #[test]
    fn asset_data_rejects_mismatched_or_unsafe_images() {
        let gif = animated_gif();
        assert!(asset_data("assets/fake.png", &gif).is_err());
        assert!(asset_data("assets/../x.gif", &gif).is_err());
        assert!(asset_data("x.gif", &gif).is_err());
        assert!(asset_data("assets/a.bmp", &gif).is_err());
        assert!(asset_data("assets/a.svg", b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_ok());
        assert_eq!(gif_frames(&gif[..gif.len() - 1]), None, "truncated");
        assert_eq!(gif_frames(b"GIF89a"), None);
    }
}
