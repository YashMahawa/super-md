use gtk::{gdk, gdk_pixbuf, gio, glib, prelude::*};
use crate::i18n::n_;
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MediaMode {
    Original,
    Invert,
    Auto,
    Monochrome,
    Contrast,
}

impl MediaMode {
    pub(super) const CHOICES: [(&'static str, &'static str); 5] = [
        (n_("Original"), "original"),
        (n_("Invert in dark themes"), "invert"),
        (n_("Auto adapt to theme"), "auto"),
        (n_("Theme monochrome"), "monochrome"),
        (n_("Separate from theme"), "contrast"),
    ];

    pub(super) fn read(value: &str) -> Self {
        match value {
            "original" => Self::Original,
            "invert" => Self::Invert,
            "monochrome" => Self::Monochrome,
            "contrast" => Self::Contrast,
            _ => Self::Auto,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Look {
    pub mode: MediaMode,
    pub dark: bool,
    pub vector: bool,
    pub paper: [u8; 3],
    pub ink: [u8; 3],
}

impl Look {
    /// Mermaid is drawn straight in the theme's colours (page, text, a
    /// card tone a step off the page, the readable accent), so it needs no
    /// recolouring afterwards and matches any theme.
    pub(super) fn mermaid(mut self) -> (Self, smd_document::mermaid::Palette) {
        let text = if self.dark { [255.0; 3] } else { [0.0; 3] };
        let mix = |to: [f64; 3], amount: f64| {
            let c: Vec<u8> = (0..3)
                .map(|i| (f64::from(self.paper[i]) * (1.0 - amount) + to[i] * amount).round() as u8)
                .collect();
            format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
        };
        let palette = smd_document::mermaid::Palette {
            background: mix(text, 0.0),
            foreground: mix(text, 0.82),
            surface: mix(text, 0.08),
            alternate: mix(text, 0.16),
            accent: format!("#{:02x}{:02x}{:02x}", self.ink[0], self.ink[1], self.ink[2]),
        };
        self.mode = MediaMode::Original;
        (self, palette)
    }
}

impl Image {
    pub(super) fn is_vector(&self) -> bool {
        match self {
            Self::Svg(_) => true,
            Self::Embedded(data) => data.starts_with("data:image/svg+xml;"),
            Self::Local(path) => path
                .extension()
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("svg")),
        }
    }

    pub(super) fn themed(
        &self,
        width: f64,
        height: f64,
        budget: u32,
        look: Look,
    ) -> Option<gdk::Texture> {
        let adaptive = matches!(look.mode, MediaMode::Auto | MediaMode::Monochrome);
        if adaptive && self.is_vector() {
            // Recolour paint by paint like the Qt build, so labels keep
            // their contrast against the node they sit on.
            if let Some(svg) = self.svg_source() {
                let monochrome = look.mode == MediaMode::Monochrome;
                if let Some(themed) = crate::svg_theme::adapt(&svg, look.paper, look.ink, monochrome) {
                    return crate::graphics::raster_texture(&themed, width, height, true, budget);
                }
            }
        }
        self.texture(width, height, budget)
            .map(|texture| look.apply(texture))
    }

    /// The themed SVG as a vector tree, when its look needs no pixel
    /// processing (Original, Auto and Monochrome are per-element).
    pub(super) fn vector_tree(&self, look: Look) -> Option<resvg::usvg::Tree> {
        if !self.is_vector() {
            return None;
        }
        let svg = self.svg_source()?;
        let svg = match look.mode {
            MediaMode::Auto | MediaMode::Monochrome => {
                crate::svg_theme::adapt(&svg, look.paper, look.ink, look.mode == MediaMode::Monochrome)?
            }
            MediaMode::Original => svg,
            MediaMode::Invert if !look.dark => svg,
            _ => return None,
        };
        crate::graphics::diagram_tree(&svg)
    }

    /// Words a reader can see in an SVG diagram, for Find: `<text>` content
    /// and the labels Matplotlib keeps as comments beside glyph paths.
    pub(super) fn search_text(&self) -> String {
        use std::sync::LazyLock;
        static TEXT: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"(?s)<text\b[^>]*>(.*?)</text>").unwrap());
        static COMMENT: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"(?s)<!--(.*?)-->").unwrap());
        static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<[^>]+>").unwrap());
        let Some(svg) = self.svg_source() else { return String::new() };
        let mut words = Vec::new();
        for capture in TEXT.captures_iter(&svg).chain(COMMENT.captures_iter(&svg)) {
            let text = TAG.replace_all(&capture[1], " ");
            let text = text
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&");
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() && text.len() < 400 {
                words.push(text);
            }
        }
        words.join("\n")
    }

    fn svg_source(&self) -> Option<String> {
        match self {
            Self::Svg(svg) => Some(svg.to_string()),
            Self::Embedded(data) => {
                let (mime, bytes) = image_bytes(data).ok()?;
                (mime == "image/svg+xml").then(|| String::from_utf8(bytes).ok()).flatten()
            }
            Self::Local(path) => String::from_utf8(read_image(path)?).ok(),
        }
    }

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

impl Look {
    fn apply(self, texture: gdk::Texture) -> gdk::Texture {
        if self.mode == MediaMode::Original || self.mode == MediaMode::Invert && !self.dark {
            return texture;
        }
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = downloader.download_bytes();
        let mut data = bytes.to_vec();
        let lum = |pixel: &[u8]| {
            (u32::from(pixel[0]) * 54 + u32::from(pixel[1]) * 183 + u32::from(pixel[2]) * 19) / 256
        };
        let (mut light, mut dark) = (0_usize, 0_usize);
        for pixel in data
            .chunks_exact(4)
            .step_by(67)
            .filter(|pixel| pixel[3] > 200)
        {
            let grayscale = lum(pixel);
            light += usize::from(grayscale > 180);
            dark += usize::from(grayscale < 76);
        }
        let source_is_dark_paper = dark > light * 4 && dark > data.len() / (4 * 67 * 2);
        let light_diagram = self.vector
            && self.dark
            && self.mode == MediaMode::Auto
            && light > dark * 4
            && light > data.len() / (4 * 67 * 2);
        let minimum_ink = (lum(&self.paper) + 100).min(180);
        for pixel in data.chunks_exact_mut(4) {
            if self.mode == MediaMode::Contrast {
                for channel in 0..3 {
                    let alpha = u32::from(pixel[3]);
                    let backdrop = if self.dark { 235 } else { 246 };
                    pixel[channel] = ((u32::from(pixel[channel]) * alpha
                        + backdrop * (255 - alpha))
                        / 255) as u8;
                }
                pixel[3] = 255;
                continue;
            }
            if pixel[3] == 0 {
                continue;
            }
            if self.mode == MediaMode::Invert {
                for channel in &mut pixel[..3] {
                    *channel = !*channel;
                }
                continue;
            }
            let maximum = *pixel[..3].iter().max().unwrap();
            let range = maximum - pixel[..3].iter().min().unwrap();
            let original_ink = light_diagram && lum(pixel) < 135;
            let blend = if self.mode == MediaMode::Monochrome
                || original_ink && maximum < 105 && range <= 42
            {
                255
            } else {
                u32::from(34_u8.saturating_sub(range)) * 255 / 34
            };
            if blend != 0 {
                let tone = if source_is_dark_paper {
                    lum(pixel)
                } else {
                    255 - lum(pixel)
                };
                for (channel, value) in pixel[..3].iter_mut().enumerate() {
                    let tinted = (u32::from(self.ink[channel]) * tone
                        + u32::from(self.paper[channel]) * (255 - tone))
                        / 255;
                    *value = ((tinted * blend + u32::from(*value) * (255 - blend)) / 255) as u8;
                }
            }
            if original_ink {
                let current = lum(pixel);
                if current < minimum_ink {
                    let amount = minimum_ink - current;
                    for value in &mut pixel[..3] {
                        let channel = u32::from(*value);
                        *value = (channel + (255 - channel) * amount / (255 - current)) as u8;
                    }
                }
            }
        }
        gdk::MemoryTexture::new(
            texture.width(),
            texture.height(),
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(data),
            stride,
        )
        .upcast()
    }
}

pub(super) fn read_image(path: &Path) -> Option<Vec<u8>> {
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
