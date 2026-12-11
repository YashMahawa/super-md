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
    /// A YouTube thumbnail drawn as a card: the cached thumbnail, a play
    /// badge and the title, or an offline placeholder.
    YouTube { id: Arc<str>, title: Arc<str> },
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
            Self::YouTube { .. } => false,
        }
    }

    /// `resolve`, plus YouTube thumbnails (`![title](https://img.youtube.com/vi/…)`)
    /// as cards when that setting is on.
    pub(super) fn resolve_titled(
        file: &gio::File,
        format: &crate::note::Format,
        target: &str,
        title: &str,
    ) -> Option<Self> {
        if let Some(id) = smd_document::editing::youtube_thumbnail_id(target) {
            return crate::editing::youtube_cards().then(|| Self::YouTube { id: id.into(), title: title.into() });
        }
        Self::resolve(file, format, target)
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
        let texture = self.texture(width, height, budget)?;
        // A GIF's frames are drawn as they are; its first frame matches them.
        Some(if matches!(self, Self::YouTube { .. }) || self.is_gif() { texture } else { look.apply(texture) })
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

    pub(super) fn svg_source(&self) -> Option<String> {
        match self {
            Self::Svg(svg) => Some(svg.to_string()),
            Self::Embedded(data) => {
                let (mime, bytes) = image_bytes(data).ok()?;
                (mime == "image/svg+xml").then(|| String::from_utf8(bytes).ok()).flatten()
            }
            Self::Local(path) => String::from_utf8(read_image(path)?).ok(),
            Self::YouTube { .. } => None,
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
        // `//host/…` is a web address without its scheme, not a path.
        if target.starts_with("//") {
            return None;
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

    /// The file's own bytes and MIME type (not for YouTube cards).
    pub(super) fn raw_bytes(&self) -> Option<(String, Vec<u8>)> {
        match self {
            Self::Svg(svg) => Some(("image/svg+xml".into(), svg.as_bytes().to_vec())),
            Self::Embedded(data) => image_bytes(data).ok().map(|(mime, bytes)| (mime.to_string(), bytes)),
            Self::Local(path) => Some((asset_mime(path.extension()?.to_str()?)?.to_string(), read_image(path)?)),
            Self::YouTube { .. } => None,
        }
    }

    /// A GIF picture (which may animate).
    pub(super) fn is_gif(&self) -> bool {
        match self {
            Self::Embedded(data) => data.starts_with("data:image/gif;"),
            Self::Local(path) => path.extension().is_some_and(|suffix| suffix.eq_ignore_ascii_case("gif")),
            _ => false,
        }
    }

    /// A GIF's own bytes, for animating it.
    pub(super) fn gif_bytes(&self) -> Option<Vec<u8>> {
        let bytes = match self {
            Self::Embedded(data) => image_bytes(data).ok()?.1,
            Self::Local(path) => read_image(path)?,
            _ => return None,
        };
        bytes.starts_with(b"GIF8").then_some(bytes)
    }

    pub(super) fn texture(&self, width: f64, height: f64, budget: u32) -> Option<gdk::Texture> {
        let (mime, bytes) = match self {
            Self::Svg(svg) => {
                return crate::graphics::raster_texture(svg, width, height, true, budget)
            }
            Self::Embedded(data) => image_bytes(data).ok()?,
            Self::Local(path) => (asset_mime(path.extension()?.to_str()?)?, read_image(path)?),
            Self::YouTube { id, title } => {
                // No request at all with web previews off: the card says so.
                let previews = crate::editing::web_previews();
                let jpeg = if previews { thumbnail(id) } else { None };
                let card = youtube_card(id, title, jpeg.as_deref(), previews);
                return crate::graphics::raster_texture(&card, width.min(1280.0), height, true, budget);
            }
        };
        if mime == "image/svg+xml" {
            let svg = std::str::from_utf8(&bytes).ok()?;
            return crate::graphics::raster_texture(svg, width, height, true, budget);
        }
        if budget < 4 {
            return None;
        }
        // Decode at the size asked for (zoom density included), but never
        // past the file's own pixels (a zoomed photo shows every pixel it
        // has, none invented) nor past the byte budget.
        let loader = gdk_pixbuf::PixbufLoader::new();
        loader.connect_size_prepared(move |loader, source_width, source_height| {
            let (source_width, source_height) = (f64::from(source_width.max(1)), f64::from(source_height.max(1)));
            let fit = (width / source_width).min(height / source_height).min(1.0);
            let fit = fit.min((f64::from(budget) / (source_width * source_height * 4.0)).sqrt());
            loader.set_size((source_width * fit).round().max(1.0) as i32, (source_height * fit).round().max(1.0) as i32);
        });
        loader.write(&bytes).ok()?;
        loader.close().ok()?;
        let pixbuf = loader.pixbuf()?;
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
        // Auto recolours diagrams only: photos and screenshots keep their
        // own colours (SVGs are drawings, so they always adapt).
        if self.mode == MediaMode::Auto
            && !self.vector
            && !diagram_like(&bytes, texture.width() as usize, texture.height() as usize, stride)
        {
            return texture;
        }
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

/// Whether RGBA pixels read as a diagram: mostly flat paper (light, dark or
/// transparent), a handful of colours, and almost no grey haze at thumbnail
/// size, where a screenshot's small text and a photo's detail turn grey.
fn diagram_like(data: &[u8], width: usize, height: usize, stride: usize) -> bool {
    if width == 0 || height == 0 || data.len() < (height - 1) * stride + width * 4 {
        return false;
    }
    let lum = |p: &[u8]| (u32::from(p[0]) * 54 + u32::from(p[1]) * 183 + u32::from(p[2]) * 19) / 256;
    let spread = |p: &[u8]| p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
    // Paper and colours from a sparse grid.
    let (mut samples, mut light, mut dark, mut opaque) = (0_usize, 0_usize, 0_usize, 0_usize);
    let mut bins = vec![0_u32; 4096];
    for y in (0..height).step_by((height / 120).max(1)) {
        for x in (0..width).step_by((width / 120).max(1)) {
            let p = &data[y * stride + x * 4..][..4];
            samples += 1;
            if p[3] < 128 {
                light += 1;
                dark += 1;
                continue;
            }
            opaque += 1;
            if spread(p) <= 24 {
                let tone = lum(p);
                light += usize::from(tone >= 225);
                dark += usize::from(tone < 40);
            }
            bins[usize::from(p[0] >> 4) << 8 | usize::from(p[1] >> 4) << 4 | usize::from(p[2] >> 4)] += 1;
        }
    }
    if (light.max(dark) as f64) < 0.6 * samples as f64 {
        return false;
    }
    bins.sort_unstable_by(|a, b| b.cmp(a));
    if f64::from(bins[..8].iter().sum::<u32>()) < 0.85 * opaque as f64 {
        return false;
    }
    // Box-filter to 160 columns over the paper and measure the grey.
    let columns = width.min(160);
    let rows = (height * columns / width).max(1);
    let backdrop = if light >= dark { 255 } else { 0 };
    let mut cells = vec![[0_u32; 4]; columns * rows];
    for y in 0..height {
        let row = y * rows / height * columns;
        for x in 0..width {
            let p = &data[y * stride + x * 4..][..4];
            let cell = &mut cells[row + x * columns / width];
            let alpha = u32::from(p[3]);
            for channel in 0..3 {
                cell[channel] += (u32::from(p[channel]) * alpha + backdrop * (255 - alpha)) / 255;
            }
            cell[3] += 1;
        }
    }
    let grey = cells
        .iter()
        .filter(|cell| cell[3] > 0)
        .map(|cell| [0, 1, 2, 3].map(|i| (cell[i] / cell[3].max(1)).min(255) as u8))
        .filter(|p| (60..=215).contains(&lum(p)) && spread(p) <= 30)
        .count();
    (grey as f64) < 0.066 * (columns * rows) as f64
}

/// A video's thumbnail from the disk cache (`~/.cache/super-md/youtube`),
/// downloading it once when missing. Runs on a worker thread; offline, a
/// failure is remembered for a minute so later renders do not wait again.
fn thumbnail(id: &str) -> Option<Vec<u8>> {
    use std::{collections::HashMap, sync::Mutex, time::Instant};
    static FAILED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let folder = crate::remote::cache_dir("youtube");
    let path = folder.join(format!("{id}.jpg"));
    if let Some(bytes) = read_image(&path) {
        return Some(bytes);
    }
    if FAILED
        .lock()
        .ok()?
        .get_or_insert_with(HashMap::new)
        .get(id)
        .is_some_and(|when| when.elapsed().as_secs() < 60)
    {
        return None;
    }
    let url = smd_document::editing::youtube_thumbnail(id);
    let Some(bytes) = crate::remote::get(&url, 2_000_000).filter(|bytes| bytes.starts_with(&[0xff, 0xd8])) else {
        if let Ok(mut failed) = FAILED.lock() {
            failed.get_or_insert_with(HashMap::new).insert(id.to_owned(), Instant::now());
        }
        return None;
    };
    let _ = std::fs::create_dir_all(&folder);
    let partial = path.with_extension("part");
    if std::fs::write(&partial, &bytes).is_ok() {
        let _ = std::fs::rename(&partial, &path);
    }
    Some(bytes)
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The card as SVG: the thumbnail cropped to 16:9 with rounded corners, a
/// shade under the title and YouTube's play badge; without a thumbnail,
/// a dark placeholder that says it is offline (or that web previews are off).
fn youtube_card(id: &str, title: &str, jpeg: Option<&[u8]>, previews: bool) -> String {
    use base64::Engine;
    let (width, height) = (640.0, 360.0);
    // One line across the card: about 44 characters at this size.
    let title: String = if title.chars().count() > 44 {
        title.chars().take(43).collect::<String>().trim_end().to_owned() + "…"
    } else {
        title.to_owned()
    };
    let title = escape_xml(if title.trim().is_empty() || title == "YouTube video" { "YouTube" } else { title.trim() });
    let picture = match jpeg {
        Some(bytes) => format!(
            r#"<image x="0" y="0" width="{width}" height="{height}" preserveAspectRatio="xMidYMid slice" href="data:image/jpeg;base64,{}"/>"#,
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ),
        None => format!(
            r##"<rect width="{width}" height="{height}" fill="#1f2229"/><text x="24" y="{}" font-family="Manrope, sans-serif" font-size="17" fill="#aab0bd">{}</text>"##,
            height - 22.0,
            escape_xml(&format!("{} · youtu.be/{id}", if previews { crate::i18n::tr("Offline") } else { crate::i18n::tr("Web previews off") }))
        ),
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">
<defs><clipPath id="c"><rect width="{width}" height="{height}" rx="18"/></clipPath>
<linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#000" stop-opacity=".62"/><stop offset="1" stop-color="#000" stop-opacity="0"/></linearGradient></defs>
<g clip-path="url(#c)">{picture}<rect width="{width}" height="92" fill="url(#g)"/>
<text x="24" y="44" font-family="Manrope, sans-serif" font-size="24" font-weight="700" fill="#fff">{title}</text></g>
<g transform="translate({} {})"><rect x="-34" y="-24" width="68" height="48" rx="13" fill="#ff0033"/><path d="M-9 -12 L13 0 L-9 12 Z" fill="#fff"/></g>
</svg>"##,
        width / 2.0,
        height / 2.0
    )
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

#[cfg(test)]
mod tests {
    use super::{diagram_like, youtube_card};

    #[test]
    fn youtube_card_without_web_previews_is_a_local_placeholder() {
        let card = youtube_card("dQw4w9WgXcQ", "Song", None, false);
        assert!(card.contains("Web previews off · youtu.be/dQw4w9WgXcQ"));
        assert!(!card.contains("<image"));
        assert!(youtube_card("dQw4w9WgXcQ", "Song", None, true).contains("Offline"));
        assert!(youtube_card("dQw4w9WgXcQ", "Song", Some(&[0xff, 0xd8]), true).contains("<image"));
    }

    fn picture(width: usize, height: usize, paint: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        let paint = &paint;
        (0..height).flat_map(|y| (0..width).flat_map(move |x| paint(x, y))).collect()
    }

    #[test]
    fn auto_recolours_drawings_but_not_photos_or_text_screenshots() {
        // A chart: white paper, a dark axis and one coloured curve.
        let chart = picture(400, 300, |x, y| match () {
            _ if x == 40 || y == 260 => [20, 20, 20, 255],
            _ if (y as f64 - 150.0 - 80.0 * (x as f64 / 40.0).sin()).abs() < 2.0 => [200, 40, 40, 255],
            _ => [255, 255, 255, 255],
        });
        assert!(diagram_like(&chart, 400, 300, 1600));
        // Lines on a transparent sheet.
        let sheet = picture(200, 200, |x, _| if x % 50 < 3 { [0, 0, 0, 255] } else { [0, 0, 0, 0] });
        assert!(diagram_like(&sheet, 200, 200, 800));
        // A photo: smooth colour everywhere.
        let photo = picture(300, 200, |x, y| [(x % 256) as u8, (y % 256) as u8, ((x + y) / 3 % 256) as u8, 255]);
        assert!(!diagram_like(&photo, 300, 200, 1200));
        // A page of small text on white: grey haze when shrunk.
        let page = picture(1200, 800, |x, y| {
            if y % 14 < 9 && x % 7 < 3 && (x / 40 + y / 14) % 5 != 0 { [30, 30, 30, 255] } else { [255, 255, 255, 255] }
        });
        assert!(!diagram_like(&page, 1200, 800, 4800));
    }
}
