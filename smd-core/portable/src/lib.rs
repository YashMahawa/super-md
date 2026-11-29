//! Portable SMD v1: a bounded UTF-8 JSON envelope. Editors expose only `markdown`.
//! The former FMD envelope remains readable, without silently renaming user files.
use anyhow::{bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use flate2::{bufread::GzDecoder, Compression, GzBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Cursor, Read, Write},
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
        #[derive(Deserialize)]
        struct FormatMarker {
            format: Option<String>,
        }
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
        // Older .smd files can be plain Markdown and portable notes can be renamed.
        let portable = text.trim_start().starts_with('{')
            && (serde_json::from_str::<FormatMarker>(&text)
                .ok()
                .is_some_and(|header| {
                    matches!(
                        header.format.as_deref(),
                        Some("supermd-smd" | "supermd-fmd")
                    )
                })
                || (extension.eq_ignore_ascii_case("smd")
                    || extension.eq_ignore_ascii_case("fmd"))
                    && text.contains("\"format\""));
        if portable {
            Ok(Self::Portable {
                document: PortableDocument::decode(&text)?,
                compressed: false,
            })
        } else {
            Ok(Self::Markdown { text, utf8_bom })
        }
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
