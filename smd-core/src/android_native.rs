//! Data for the native Android reader: the shared block model as JSON, and
//! maths and diagrams drawn to premultiplied RGBA pixels with resvg, so the
//! app needs no web engine. Platform-free so it is tested on the host; the
//! JNI wrappers live in `lib.rs`.
use resvg::{tiny_skia, usvg};
use smd_document::{rich_presentation, MathSnippet};
use std::sync::OnceLock;

/// One bitmap never exceeds this, whatever the zoom (16 MiB).
pub const MAX_BITMAP_BYTES: usize = 16 * 1024 * 1024;

/// Blocks of `source`, including the callout and table-header fields the
/// desktop JSON leaves out.
pub fn document_json(source: &str) -> String {
    let blocks: Vec<_> = rich_presentation(source)
        .iter()
        .map(|block| {
            let mut value = serde_json::to_value(block).unwrap_or_default();
            value["callout"] = serde_json::json!(block.callout_start);
            value["calloutEnd"] = block.callout_end.into();
            value["tableHeader"] = block.table_header.into();
            value
        })
        .collect();
    serde_json::to_string(&blocks).unwrap_or_default()
}

/// Live-mode layout with UTF-16 offsets (Java strings): `spans` are
/// `[start, end, style, a, b]`, `decorations` `[start, end, kind, arg]` and
/// `elements` `[start, end, kind, …]` for formulas, images and diagrams the
/// editor draws over their source when the caret is elsewhere.
pub fn live_json(source: &str) -> String {
    use serde_json::json;
    use smd_document::{live_elements, live_layout, LiveDecoration, LiveElement, LiveStyle};
    // UTF-16 offset of every byte and every character.
    let mut by_byte = vec![0u32; source.len() + 1];
    let mut by_char = Vec::with_capacity(source.len() + 1);
    let mut unit = 0u32;
    for (byte, character) in source.char_indices() {
        by_char.push(unit);
        by_byte[byte..byte + character.len_utf8()].fill(unit);
        unit += character.len_utf16() as u32;
    }
    by_byte[source.len()] = unit;
    by_char.push(unit);
    let bytes = |range: &std::ops::Range<usize>| (by_byte[range.start], by_byte[range.end.min(source.len())]);
    let (spans, decorations) = live_layout(source, true);
    let spans: Vec<_> = spans.iter().map(|span| {
        let (start, end) = bytes(&span.bytes);
        let (name, a, b) = match span.style {
            LiveStyle::Marker => ("marker", 0, 0),
            LiveStyle::Heading(level) => ("heading", level, 0),
            LiveStyle::Bold => ("bold", 0, 0),
            LiveStyle::Italic => ("italic", 0, 0),
            LiveStyle::Strike => ("strike", 0, 0),
            LiveStyle::Code => ("code", 0, 0),
            LiveStyle::Math | LiveStyle::MathCommand => ("math", 0, 0),
            LiveStyle::Link => ("link", 0, 0),
            LiveStyle::Quote => ("quote", 0, 0),
            LiveStyle::CalloutTitle => ("calloutTitle", 0, 0),
            LiveStyle::CalloutTop | LiveStyle::CalloutBottom => ("calloutEdge", 0, 0),
            LiveStyle::ListItem(depth, marker) => ("list", depth, marker),
            LiveStyle::Blank => ("blank", 0, 0),
        };
        json!([start, end, name, a, b])
    }).collect();
    let decorations: Vec<_> = decorations.iter().map(|decoration| {
        let (start, end) = bytes(decoration.range());
        match decoration {
            LiveDecoration::Rule(_) => json!([start, end, "rule", ""]),
            LiveDecoration::HeadingRule(_) => json!([start, end, "headingRule", ""]),
            LiveDecoration::Callout(_, kind) => json!([start, end, "callout", kind]),
            LiveDecoration::Bullet(_, depth) => json!([start, end, "bullet", depth.to_string()]),
        }
    }).collect();
    let chars = |index: i32| by_char[(index.max(0) as usize).min(by_char.len() - 1)];
    let elements: Vec<_> = live_elements(source).into_iter().map(|(range, element)| {
        let (start, end) = (chars(range.start), chars(range.end));
        match element {
            LiveElement::Formula(math) => json!([start, end, "formula", math.tex, math.display]),
            LiveElement::Image { target, title, display } => json!([start, end, "image", &*target, &*title, display]),
            LiveElement::Diagram { source, mermaid } => json!([start, end, "diagram", &*source, mermaid]),
            LiveElement::Table(_) => json!([start, end, "table"]),
        }
    }).collect();
    json!({ "spans": spans, "decorations": decorations, "elements": elements }).to_string()
}

/// A drawn picture: size in pixels, baseline from the top in pixels (maths
/// only) and premultiplied RGBA rows.
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub baseline: f32,
    pub pixels: Vec<u8>,
}

impl Raster {
    /// `[width, height, baseline]` as big-endian 32-bit values, then pixels:
    /// one buffer per picture keeps the JNI surface to a single byte array.
    pub fn pack(items: &[Option<Raster>]) -> Vec<u8> {
        let mut out = Vec::new();
        for item in items {
            let (w, h, b, pixels) = item
                .as_ref()
                .map_or((0, 0, 0.0, &[][..]), |r| (r.width, r.height, r.baseline, &r.pixels[..]));
            out.extend_from_slice(&w.to_be_bytes());
            out.extend_from_slice(&h.to_be_bytes());
            out.extend_from_slice(&b.to_bits().to_be_bytes());
            out.extend_from_slice(pixels);
        }
        out
    }
}

/// Typeset formulas in one engine run. `px_per_pt` is the device size of
/// one typesetting point; `ink` is the `#rrggbb` text colour.
pub fn formulas(snippets: &[MathSnippet], px_per_pt: f32, ink: &str) -> Vec<Option<Raster>> {
    let Ok(images) = crate::reader_plan::formula_images_partial(snippets) else {
        return snippets.iter().map(|_| None).collect();
    };
    images
        .into_iter()
        .map(|image| {
            let image = image?;
            let svg = image.svg.replace("#000000", ink);
            let mut raster = rasterize(&svg, px_per_pt, false)?;
            raster.baseline = image.baseline.map_or(raster.height as f32, |b| {
                (b / image.height) as f32 * raster.height as f32
            });
            Some(raster)
        })
        .collect()
}

/// A Mermaid diagram fitted to `width` pixels.
pub fn diagram(source: &str, dark: bool, width: f32, density: f32) -> Option<Raster> {
    let svg = smd_document::mermaid::render(source, dark)?;
    svg_fitted(&svg, width, density)
}

/// Any SVG (a note's picture) at its natural size (`density` pixels per CSS
/// pixel), shrunk to fit `width` pixels: a small diagram is never blown up.
pub fn svg_fitted(svg: &str, width: f32, density: f32) -> Option<Raster> {
    let tree = tree(svg, true)?;
    let scale = (width / tree.size().width()).min(density.max(1.0));
    draw(&tree, scale)
}

fn rasterize(svg: &str, scale: f32, fonts: bool) -> Option<Raster> {
    draw(&tree(svg, fonts)?, scale)
}

fn tree(svg: &str, fonts: bool) -> Option<usvg::Tree> {
    if svg.len() > 2_000_000 {
        return None;
    }
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if fonts {
        options.fontdb = font_database().clone();
    }
    usvg::Tree::from_str(svg, &options).ok()
}

fn draw(tree: &usvg::Tree, scale: f32) -> Option<Raster> {
    let size = tree.size();
    // Shrink rather than refuse a picture that would pass the budget.
    let fit = ((MAX_BITMAP_BYTES as f32 / (4.0 * size.width() * size.height())).sqrt() * 0.98).min(scale);
    let (width, height) = ((size.width() * fit).ceil() as u32, (size.height() * fit).ceil() as u32);
    let mut pixmap = tiny_skia::Pixmap::new(width.max(1), height.max(1))?;
    resvg::render(tree, tiny_skia::Transform::from_scale(fit, fit), &mut pixmap.as_mut());
    Some(Raster { width: pixmap.width(), height: pixmap.height(), baseline: 0.0, pixels: pixmap.take() })
}

fn font_database() -> &'static std::sync::Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<std::sync::Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut fonts = usvg::fontdb::Database::new();
        if cfg!(target_os = "android") {
            fonts.load_fonts_dir("/system/fonts");
            fonts.set_monospace_family("Droid Sans Mono");
            fonts.set_serif_family("Noto Serif");
        } else {
            fonts.load_system_fonts();
        }
        fonts.set_sans_serif_family("Roboto");
        std::sync::Arc::new(fonts)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_carry_callouts_and_table_headers() {
        let json = document_json("> [!note] Title\n> body\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert!(json.contains("\"tableHeader\":true"), "{json}");
        assert!(json.contains("\"callout\""), "{json}");
    }

    #[test]
    fn live_offsets_count_utf16_units() {
        // "😀" is two UTF-16 units and four bytes; "b" sits after its markers.
        let json: serde_json::Value = serde_json::from_str(&live_json("😀 **b** $x$")).unwrap();
        let bold = json["spans"].as_array().unwrap().iter().find(|s| s[2] == "bold").unwrap();
        assert_eq!(bold[0], 5);
        let formula = &json["elements"][0];
        assert_eq!((formula[0].as_u64(), formula[1].as_u64()), (Some(9), Some(12)));
    }

    #[test]
    fn formulas_draw_with_a_baseline_inside_the_picture() {
        let snippets = [MathSnippet { tex: r"\frac{a}{b}".into(), display: false }];
        let raster = formulas(&snippets, 3.0, "#112233").pop().flatten().expect("drawn");
        assert!(raster.width > 10 && raster.height > 10);
        assert!(raster.baseline > 0.0 && raster.baseline <= raster.height as f32);
        assert_eq!(raster.pixels.len(), (raster.width * raster.height * 4) as usize);
    }

    #[test]
    fn huge_scales_stay_inside_the_bitmap_budget() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="2000"><rect width="2000" height="2000"/></svg>"#;
        let raster = rasterize(svg, 50.0, false).unwrap();
        assert!(raster.pixels.len() <= MAX_BITMAP_BYTES);
    }

    #[test]
    fn packing_keeps_failed_pictures_as_empty_slots() {
        let packed = Raster::pack(&[None, Some(Raster { width: 1, height: 1, baseline: 1.0, pixels: vec![9; 4] })]);
        assert_eq!(packed.len(), 12 + 12 + 4);
    }
}
