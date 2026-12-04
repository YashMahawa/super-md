use gtk::{gio, glib, prelude::*};
use crate::i18n::tr;
use smd_portable::{Note, PortableDocument, MAX_FILE};
use std::{collections::BTreeMap, sync::{Arc, RwLock}};

/// A bundle's assets, shared by every view of the note; images pasted or
/// dropped into an `.smd` are added here and saved with it.
pub(super) type Assets = Arc<RwLock<BTreeMap<String, Arc<str>>>>;

#[derive(Clone)]
pub(super) enum Format {
    Markdown {
        utf8_bom: bool,
    },
    Portable {
        marker: String,
        version: u32,
        compressed: bool,
        assets: Assets,
    },
}

impl Format {
    /// The live-tab format name the agent bridge reports.
    pub(super) fn agent_name(&self) -> &'static str {
        match self {
            Self::Markdown { .. } => "markdown",
            Self::Portable { .. } => "smd",
        }
    }

    pub(super) fn open(file: &gio::File) -> Result<(String, Option<glib::GString>, Self), String> {
        let info = file
            .query_info(
                "standard::size,standard::type",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .map_err(|error| error.to_string())?;
        if info.file_type() != gio::FileType::Regular {
            return Err(tr("Choose a regular note file.").into());
        }
        if info.size() as u64 > MAX_FILE as u64 {
            return Err(tr("Note exceeds 120 MB.").into());
        }
        let (bytes, etag) = file
            .load_contents(gio::Cancellable::NONE)
            .map_err(|error| error.to_string())?;
        let name = file.basename().unwrap_or_default();
        let extension = name
            .extension()
            .and_then(|suffix| suffix.to_str())
            .unwrap_or("");
        let (text, format) =
            match Note::decode(bytes.into(), extension).map_err(|error| error.to_string())? {
                Note::Markdown { text, utf8_bom } => (text, Self::Markdown { utf8_bom }),
                Note::Portable {
                    document,
                    compressed,
                } => (
                    document.markdown,
                    Self::Portable {
                        marker: document.format,
                        version: document.version,
                        compressed,
                        assets: Arc::new(RwLock::new(
                            document
                                .assets
                                .into_iter()
                                .map(|(key, value)| (key, value.into()))
                                .collect(),
                        )),
                    },
                ),
            };
        if text.contains('\0') {
            return Err(tr("Open a Markdown or Super MD note.").into());
        }
        Ok((text, etag, format))
    }

    pub(super) fn encode(&self, text: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Markdown { utf8_bom } => {
                let mut bytes = Vec::with_capacity(text.len() + usize::from(*utf8_bom) * 3);
                if *utf8_bom {
                    bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
                }
                bytes.extend_from_slice(text.as_bytes());
                Ok(bytes)
            }
            Self::Portable {
                marker,
                version,
                compressed,
                assets,
            } => {
                let document = PortableDocument {
                    format: marker.clone(),
                    version: *version,
                    markdown: text.into(),
                    assets: assets
                        .read()
                        .unwrap()
                        .iter()
                        .map(|(key, value)| (key.clone(), value.to_string()))
                        .collect(),
                };
                if *compressed {
                    document.encode_compressed()
                } else {
                    document.encode().map(String::into_bytes)
                }
                .map_err(|error| error.to_string())
            }
        }
    }

    pub(super) fn assets(&self) -> BTreeMap<String, Arc<str>> {
        match self {
            Self::Markdown { .. } => BTreeMap::new(),
            Self::Portable { assets, .. } => assets.read().unwrap().clone(),
        }
    }

    pub(super) fn image(&self, target: &str) -> Option<Arc<str>> {
        match self {
            Self::Portable { assets, .. } => assets.read().unwrap().get(target).cloned(),
            _ => None,
        }
    }

    /// Keep `bytes` in the bundle as `assets/<name>` (original bytes, no
    /// re-encoding); `None` for plain Markdown, which stores files beside it.
    pub(super) fn add_asset(&self, name: &str, mime: &str, bytes: &[u8]) -> Option<String> {
        let Self::Portable { assets, .. } = self else { return None };
        use base64::Engine;
        let key = format!("assets/{name}");
        let data = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        assets.write().unwrap().insert(key.clone(), data.into());
        Some(key)
    }
}
