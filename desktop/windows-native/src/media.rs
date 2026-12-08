use crate::formulas::Picture;
use resvg::{tiny_skia, usvg};
use smd_document::{mermaid, Block, BlockKind, RunKind};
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
                    raster_picture(&bytes)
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
    if target.contains(':') || target.starts_with(['/', '\\']) {
        return None;
    }
    let target = target.split(['#', '?']).next()?;
    let path = percent_encoding::percent_decode_str(target)
        .decode_utf8()
        .ok()?;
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
    let themed = rgb(&colors.background)
        .zip(rgb(&colors.foreground))
        .and_then(|(paper, ink)| {
            crate::svg_theme::adapt(std::str::from_utf8(bytes).ok()?, paper, ink, false)
        });
    svg_picture(themed.as_ref().map_or(bytes, |text| text.as_bytes()), svg)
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

fn raster_picture(bytes: &[u8]) -> Option<Picture> {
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
