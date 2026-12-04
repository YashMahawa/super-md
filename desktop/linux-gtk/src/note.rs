use gtk::{gio, glib, prelude::*};
use crate::i18n::tr;
use smd_portable::{Note, PortableDocument, MAX_FILE};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone)]
pub(super) enum Format {
    Markdown {
        utf8_bom: bool,
    },
    Portable {
        marker: String,
        version: u32,
        compressed: bool,
        assets: Arc<BTreeMap<String, Arc<str>>>,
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
                        assets: Arc::new(
                            document
                                .assets
                                .into_iter()
                                .map(|(key, value)| (key, value.into()))
                                .collect(),
                        ),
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

    pub(super) fn assets(&self) -> impl Iterator<Item = (&str, &str)> {
        match self {
            Self::Markdown { .. } => None,
            Self::Portable { assets, .. } => Some(assets.iter()),
        }
        .into_iter()
        .flatten()
        .map(|(key, data)| (key.as_str(), data.as_ref()))
    }

    pub(super) fn image(&self, target: &str) -> Option<Arc<str>> {
        match self {
            Self::Portable { assets, .. } => assets.get(target).cloned(),
            _ => None,
        }
    }
}
