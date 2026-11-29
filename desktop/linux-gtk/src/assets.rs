use gtk::{gdk, gdk_pixbuf, gio, glib, prelude::*};
use smd_portable::{asset_mime, image_bytes, MAX_IMAGE};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub(super) enum Image {
    Svg(Arc<str>),
    Embedded(Arc<str>),
    Local(PathBuf),
}

impl Image {
    pub(super) fn resolve(
        file: &gio::File,
        format: &crate::note::Format,
        target: &str,
    ) -> Option<Self> {
        if let Some(data) = format.image(target) {
            return Some(Self::Embedded(data));
        }
        if target.starts_with("data:") {
            return Some(Self::Embedded(Arc::from(target)));
        }
        let path = match glib::Uri::parse_scheme(target).as_deref() {
            Some("file") => gio::File::for_uri(target).path()?,
            Some(_) => return None,
            None => {
                let path = PathBuf::from(glib::Uri::unescape_string(target, None)?.as_str());
                if path.is_absolute() {
                    path
                } else {
                    file.parent()?.path()?.join(path)
                }
            }
        };
        asset_mime(path.extension()?.to_str()?)?;
        Some(Self::Local(path))
    }

    pub(super) fn texture(&self, width: f64, height: f64, budget: u32) -> Option<gdk::Texture> {
        let (mime, bytes) = match self {
            Self::Svg(svg) => {
                return crate::graphics::raster_texture(svg, width, height, true, budget)
            }
            Self::Embedded(data) => image_bytes(data).ok()?,
            Self::Local(path) => (asset_mime(path.extension()?.to_str()?)?, read_image(path)?),
        };
        if mime == "image/svg+xml" {
            let svg = std::str::from_utf8(&bytes).ok()?;
            return crate::graphics::raster_texture(svg, width, height, true, budget);
        }
        if budget < 4 {
            return None;
        }
        let scale = (f64::from(budget) / (width * height * 4.0)).sqrt().min(1.0);
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
        let pixbuf = gdk_pixbuf::Pixbuf::from_stream_at_scale(
            &stream,
            (width * scale).max(1.0) as i32,
            (height * scale).max(1.0) as i32,
            true,
            gio::Cancellable::NONE,
        )
        .ok()?;
        Some(gdk::Texture::for_pixbuf(&pixbuf))
    }
}

fn read_image(path: &Path) -> Option<Vec<u8>> {
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .ok()?
        .take(MAX_IMAGE as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_IMAGE).then_some(bytes)
}
