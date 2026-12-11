use crate::formulas::Picture;
use resvg::{tiny_skia, usvg};
use smd_document::{mermaid, Block, BlockKind, RunKind};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use smd_portable::{Note, MAX_IMAGE};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
pub struct Source {
    pub path: PathBuf,
    pub note: Arc<Note>,
}

#[derive(Default)]
pub struct Media {
    pub images: HashMap<String, Picture>,
    pub diagrams: HashMap<usize, Picture>,
}

pub fn render(
    source: Option<&Source>,
    blocks: &[Block],
    colors: &mermaid::Palette,
    svg: &mut Option<usvg::Options<'static>>,
    obsolete: impl Fn() -> bool,
) -> Media {
    let mut rendered = Media::default();
    let mut remaining = 16 * 1024 * 1024;
    for (index, block) in blocks.iter().enumerate() {
        if obsolete() || remaining == 0 {
            break;
        }
        if block.kind == BlockKind::Code && matches!(block.language.as_str(), "mermaid" | "svg") {
            let content: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            let diagram = match block.language.as_str() {
                "mermaid" if content.len() <= 64 * 1024 => mermaid::render_with(&content, colors)
                    .and_then(|output| svg_picture(output.as_bytes(), svg)),
                "svg" if content.len() <= 1024 * 1024 => {
                    themed_svg(content.as_bytes(), colors, svg)
                }
                _ => None,
            };
            if let Some(diagram) = diagram.filter(|picture| picture.png.len() <= remaining) {
                remaining -= diagram.png.len();
                rendered.diagrams.insert(index, diagram);
            }
        }
        for target in block
            .runs
            .iter()
            .filter(|run| run.kind == RunKind::Image)
            .filter_map(|run| run.target.as_deref())
        {
            if remaining == 0 || obsolete() {
                return rendered;
            }
            if rendered.images.contains_key(target) {
                continue;
            }
            if let Some((mime, bytes)) = asset(source, target) {
                let picture = if mime == "image/svg+xml" {
                    themed_svg(&bytes, colors, svg)
                } else {
                    raster_picture(&bytes, colors)
                };
                if let Some(mut picture) = picture.filter(|picture| picture.png.len() <= remaining)
                {
                    remaining -= picture.png.len();
                    if mime == "image/gif" && bytes.len() <= remaining {
                        remaining -= bytes.len();
                        picture.gif = Some(bytes.into());
                    }
                    rendered.images.insert(target.to_owned(), picture);
                }
            }
        }
    }
    rendered
}

/// One picture by its Markdown target, as Read draws it (Live's inline
/// pictures).
pub fn image(
    source: Option<&Source>,
    target: &str,
    colors: &mermaid::Palette,
    svg: &mut Option<usvg::Options<'static>>,
) -> Option<Picture> {
    let (mime, bytes) = asset(source, target)?;
    if mime == "image/svg+xml" {
        themed_svg(&bytes, colors, svg)
    } else {
        raster_picture(&bytes, colors)
    }
}

pub fn render_engine_visuals(
    engine: &Path,
    blocks: &[Block],
    colors: &mermaid::Palette,
    svg: &mut Option<usvg::Options<'static>>,
    obsolete: impl Fn() -> bool,
) -> HashMap<usize, Picture> {
    use std::time::{Duration, Instant};
    let mut entries = Vec::new();
    let mut positions = Vec::new();
    let mut input = 2;
    for (index, block) in blocks.iter().enumerate() {
        if entries.len() == 48 || obsolete() {
            break;
        }
        if block.kind != BlockKind::Code
            || !matches!(
                block.language.as_str(),
                "smd-chart" | "smd-diagram" | "smd-tree"
            )
        {
            continue;
        }
        let body: String = block.runs.iter().map(|run| run.text.as_str()).collect();
        let entry = (block.language.as_str(), body);
        let size = serde_json::to_vec(&entry).map_or(500_000, |text| text.len() + 1);
        if input + size <= 500_000 {
            input += size;
            entries.push(entry);
            positions.push(index);
        }
    }
    if entries.is_empty() {
        return HashMap::new();
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let images: Option<Vec<Option<String>>> =
        crate::formulas::run(engine, "visual-blocks-json", &entries, &obsolete, deadline);
    positions
        .into_iter()
        .zip(images.unwrap_or_default())
        .take_while(|_| !obsolete())
        .filter_map(|(index, image)| Some((index, themed_svg(image?.as_bytes(), colors, svg)?)))
        .collect()
}

fn asset(source: Option<&Source>, target: &str) -> Option<(String, Vec<u8>)> {
    if target.starts_with("data:") {
        return smd_portable::image_bytes(target)
            .ok()
            .map(|(mime, bytes)| (mime.to_owned(), bytes));
    }
    let source = source?;
    if let Note::Portable { document, .. } = source.note.as_ref() {
        if let Some(data) = document.assets.get(target) {
            return smd_portable::image_bytes(data)
                .ok()
                .map(|(mime, bytes)| (mime.to_owned(), bytes));
        }
    }
    if let Some(id) = smd_document::editing::youtube_thumbnail_id(target) {
        if !WEB_PREVIEWS.load(Ordering::Relaxed) {
            return Some(("image/svg+xml".to_owned(), youtube_placeholder(id).into_bytes()));
        }
        return youtube_thumbnail(id).map(|bytes| ("image/jpeg".to_owned(), bytes));
    }
    if target.contains(':') || target.starts_with(['/', '\\']) {
        return None;
    }
    let target = target.split(['#', '?']).next()?;
    let path = percent_encoding::percent_decode_str(target)
        .decode_utf8()
        .ok()?;
    // Decoding can reveal `\\host\share` or a drive: never touch either
    // (Windows would send the person's credentials to the host).
    if smd_document::links::is_network_path(&path) || path.contains(':') || Path::new(path.as_ref()).has_root() {
        return None;
    }
    let parent = source.path.parent()?;
    let local = parent.join(Path::new(path.as_ref())).canonicalize().ok()?;
    if !local.starts_with(parent) {
        return None;
    }
    let mime = smd_portable::asset_mime(local.to_str()?)?.to_owned();
    let mut file = std::fs::File::open(local).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take((MAX_IMAGE + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_IMAGE).then_some((mime, bytes))
}

/// Settings › Reading › Load web previews (YouTube thumbnails).
pub static WEB_PREVIEWS: AtomicBool = AtomicBool::new(true);

/// A YouTube card with web previews off, drawn here without any request:
/// GTK's dark card with the play badge and a note that previews are off.
fn youtube_placeholder(id: &str) -> String {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    let note = crate::i18n::tr("Web previews off").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360" viewBox="0 0 640 360"><rect width="640" height="360" rx="18" fill="#1f2229"/><text x="24" y="44" font-family="Manrope, sans-serif" font-size="24" font-weight="700" fill="#ffffff">YouTube</text><text x="24" y="338" font-family="Manrope, sans-serif" font-size="17" fill="#aab0bd">{note} · youtu.be/{id}</text><g transform="translate(320 180)"><rect x="-34" y="-24" width="68" height="48" rx="13" fill="#ff0033"/><path d="M-9 -12 L13 0 L-9 12 Z" fill="#ffffff"/></g></svg>"##
    )
}

/// A YouTube card's thumbnail, as GTK fetches it: from the disk cache
/// (%LOCALAPPDATA%\\Reze\\cache\\youtube), else downloaded once with the
/// curl.exe Windows ships. Runs on the render worker; a failure is
/// remembered for a minute so later renders offline do not wait again.
fn youtube_thumbnail(id: &str) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;
    static FAILED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)?
        .join("Reze")
        .join("cache")
        .join("youtube");
    let path = folder.join(format!("{id}.jpg"));
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.starts_with(&[0xff, 0xd8]) {
            return Some(bytes);
        }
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
    let curl = crate::system::system_tool("curl.exe")?;
    let url = smd_document::editing::youtube_thumbnail(id);
    let mut command = std::process::Command::new(curl);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command
        .args(["--silent", "--fail", "--location", "--proto", "=https", "--connect-timeout", "4", "--max-time", "10"])
        .args(["--max-filesize", "2000000", "--", &url])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success() && output.stdout.starts_with(&[0xff, 0xd8]));
    let Some(output) = output else {
        if let Ok(mut failed) = FAILED.lock() {
            failed.get_or_insert_with(HashMap::new).insert(id.to_owned(), Instant::now());
        }
        return None;
    };
    let _ = std::fs::create_dir_all(&folder);
    let partial = path.with_extension("part");
    if std::fs::write(&partial, &output.stdout).is_ok() {
        let _ = std::fs::rename(&partial, &path);
    }
    Some(output.stdout)
}

fn themed_svg(
    bytes: &[u8],
    colors: &mermaid::Palette,
    svg: &mut Option<usvg::Options<'static>>,
) -> Option<Picture> {
    fn rgb(color: &str) -> Option<[u8; 3]> {
        let color = svgtypes::Color::from_str(color).ok()?;
        Some([color.red, color.green, color.blue])
    }
    use std::str::FromStr;
    let mode = SVG_MODE.load(Ordering::Relaxed);
    let pair = rgb(&colors.background).zip(rgb(&colors.foreground));
    // Auto and Monochrome recolour paint by paint, as GTK does, so labels
    // keep their contrast; the other modes work on the drawn pixels.
    if matches!(mode, AUTO | MONOCHROME) {
        let themed = pair.and_then(|(paper, ink)| {
            crate::svg_theme::adapt(std::str::from_utf8(bytes).ok()?, paper, ink, mode == MONOCHROME)
        });
        return svg_picture(themed.as_ref().map_or(bytes, |text| text.as_bytes()), svg);
    }
    let mut picture = svg_picture(bytes, svg)?;
    if let Some((paper, ink)) = pair {
        if let Some(png) = adapt_png(&picture.png, mode, true, paper, ink) {
            picture.png = png;
        }
    }
    Some(picture)
}

/// Settings › Reading › Images and Diagrams, as GTK's choices.
pub const ORIGINAL: u8 = 0;
pub const INVERT: u8 = 1;
pub const AUTO: u8 = 2;
pub const MONOCHROME: u8 = 3;
pub const CONTRAST: u8 = 4;
pub static IMAGE_MODE: AtomicU8 = AtomicU8::new(AUTO);
pub static SVG_MODE: AtomicU8 = AtomicU8::new(AUTO);

fn adapt_png(png: &[u8], mode: u8, vector: bool, paper: [u8; 3], ink: [u8; 3]) -> Option<Vec<u8>> {
    let dark = u32::from(paper[0]) * 54 + u32::from(paper[1]) * 183 + u32::from(paper[2]) * 19 < 128 * 256;
    if mode == ORIGINAL || mode == INVERT && !dark {
        return None;
    }
    let mut image = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_rgba8();
    adapt_pixels(&mut image, mode, dark, vector, paper, ink);
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// GTK's picture look (assets.rs `Look::apply`), on straight RGBA.
fn adapt_pixels(data: &mut [u8], mode: u8, dark: bool, vector: bool, paper: [u8; 3], ink: [u8; 3]) {
    let lum = |pixel: &[u8]| (u32::from(pixel[0]) * 54 + u32::from(pixel[1]) * 183 + u32::from(pixel[2]) * 19) / 256;
    let (mut light, mut darkish) = (0_usize, 0_usize);
    for pixel in data.chunks_exact(4).step_by(67).filter(|pixel| pixel[3] > 200) {
        let grayscale = lum(pixel);
        light += usize::from(grayscale > 180);
        darkish += usize::from(grayscale < 76);
    }
    let source_is_dark_paper = darkish > light * 4 && darkish > data.len() / (4 * 67 * 2);
    let light_diagram = vector && dark && mode == AUTO && light > darkish * 4 && light > data.len() / (4 * 67 * 2);
    let minimum_ink = (lum(&paper) + 100).min(180);
    for pixel in data.chunks_exact_mut(4) {
        if mode == CONTRAST {
            for channel in 0..3 {
                let alpha = u32::from(pixel[3]);
                let backdrop = if dark { 235 } else { 246 };
                pixel[channel] = ((u32::from(pixel[channel]) * alpha + backdrop * (255 - alpha)) / 255) as u8;
            }
            pixel[3] = 255;
            continue;
        }
        if pixel[3] == 0 {
            continue;
        }
        if mode == INVERT {
            for channel in &mut pixel[..3] {
                *channel = !*channel;
            }
            continue;
        }
        let maximum = *pixel[..3].iter().max().unwrap();
        let range = maximum - pixel[..3].iter().min().unwrap();
        let original_ink = light_diagram && lum(pixel) < 135;
        let blend = if mode == MONOCHROME || original_ink && maximum < 105 && range <= 42 {
            255
        } else {
            u32::from(34_u8.saturating_sub(range)) * 255 / 34
        };
        if blend != 0 {
            let tone = if source_is_dark_paper { lum(pixel) } else { 255 - lum(pixel) };
            for (channel, value) in pixel[..3].iter_mut().enumerate() {
                let tinted = (u32::from(ink[channel]) * tone + u32::from(paper[channel]) * (255 - tone)) / 255;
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
}

fn svg_picture(bytes: &[u8], options: &mut Option<usvg::Options<'static>>) -> Option<Picture> {
    let options = options.get_or_insert_with(|| {
        let mut options = usvg::Options::default();
        let fonts = options.fontdb_mut();
        for bytes in [
            include_bytes!("../../../smd-core/fonts/Manrope.ttf").as_slice(),
            include_bytes!("../../../smd-core/fonts/NotoSans-Regular.ttf").as_slice(),
            include_bytes!("../../../smd-core/fonts/NotoSans-Bold.ttf").as_slice(),
            include_bytes!("../../../smd-core/fonts/NotoSans-Italic.ttf").as_slice(),
            include_bytes!("../../../smd-core/fonts/NotoSans-BoldItalic.ttf").as_slice(),
            include_bytes!("../../../smd-core/fonts/NotoSerif.ttf").as_slice(),
            crate::fonts::JETBRAINS_MONO,
        ] {
            fonts.load_font_data(bytes.to_vec());
        }
        fonts.set_sans_serif_family("Noto Sans");
        fonts.set_serif_family("Noto Serif");
        fonts.set_monospace_family("JetBrains Mono");
        options.font_family = "Noto Sans".into();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        options
    });
    let tree = usvg::Tree::from_data(bytes, options).ok()?;
    let width = tree.size().width();
    let height = tree.size().height();
    let density = 2.0_f32.min(2400.0 / width.max(height));
    let size = tree.size().scale_by(density)?.to_int_size();
    let mut bitmap = tiny_skia::Pixmap::new(size.width(), size.height())?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(density, density),
        &mut bitmap.as_mut(),
    );
    picture(bitmap.encode_png().ok()?, width, height, 1120.0)
}

fn raster_picture(bytes: &[u8], colors: &mermaid::Palette) -> Option<Picture> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8_192);
    limits.max_image_height = Some(8_192);
    limits.max_alloc = Some(40 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let (width, height) = (decoded.width(), decoded.height());
    let sized = if width > 2400 || height > 2400 {
        decoded.thumbnail(2400, 2400)
    } else {
        decoded
    };
    let mode = IMAGE_MODE.load(Ordering::Relaxed);
    let sized = {
        let rgb = |color: &str| {
            use std::str::FromStr;
            svgtypes::Color::from_str(color).ok().map(|c| [c.red, c.green, c.blue])
        };
        match rgb(&colors.background).zip(rgb(&colors.foreground)) {
            Some((paper, ink)) if mode != ORIGINAL => {
                let dark = u32::from(paper[0]) * 54 + u32::from(paper[1]) * 183 + u32::from(paper[2]) * 19 < 128 * 256;
                if mode == INVERT && !dark {
                    sized
                } else {
                    let mut pixels = sized.to_rgba8();
                    adapt_pixels(&mut pixels, mode, dark, false, paper, ink);
                    image::DynamicImage::ImageRgba8(pixels)
                }
            }
            _ => sized,
        }
    };
    let mut png = Cursor::new(Vec::new());
    sized.write_to(&mut png, image::ImageFormat::Png).ok()?;
    picture(png.into_inner(), width as f32, height as f32, 900.0)
}

fn picture(png: Vec<u8>, dip_width: f32, dip_height: f32, max_width: f32) -> Option<Picture> {
    if dip_width <= 0.0 || dip_height <= 0.0 {
        return None;
    }
    let scale = 1.0_f32.min(max_width / dip_width).min(640.0 / dip_height);
    Some(Picture {
        png,
        size: [dip_width * scale, dip_height * scale, 0.0],
        gif: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_cards_without_web_previews_are_drawn_locally() {
        let svg = youtube_placeholder("dQw4w9WgXcQ\"><script>");
        assert!(svg.contains("youtu.be/dQw4w9WgXcQscript"));
        assert!(!svg.contains("<image") && !svg.contains("youtube.com"));
        assert!(usvg::Tree::from_str(&svg, &usvg::Options::default()).is_ok());
        WEB_PREVIEWS.store(false, Ordering::Relaxed);
        let note = Arc::new(Note::Markdown { text: String::new(), utf8_bom: false });
        let source = Source { path: PathBuf::from("note.md"), note };
        let (mime, bytes) = asset(Some(&source), "https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg").unwrap();
        WEB_PREVIEWS.store(true, Ordering::Relaxed);
        assert_eq!(mime, "image/svg+xml");
        assert!(String::from_utf8(bytes).unwrap().contains("youtu.be/dQw4w9WgXcQ"));
    }
}
