//! Per-element SVG theming, ported from the Qt build's `svgTheme.ts`
//! (`adaptValidatedSvg`). Vector diagrams are recoloured paint by paint
//! instead of pixel-tinted: neutral paper/ink follow the theme, coloured
//! nodes stay coloured, and every label is contrasted against the shape it
//! actually sits on, so light text on a dark node stays light.
use std::collections::HashMap;
use std::str::FromStr;

type Rgb = [f64; 3];
type Matrix = [f64; 6];
type Bounds = [f64; 4];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const PAINTED: [&str; 10] = [
    "path", "rect", "circle", "ellipse", "polygon", "polyline", "line", "text", "tspan", "use",
];
const SKIPPED: [&str; 8] = [
    "defs", "clipPath", "mask", "pattern", "metadata", "style", "title", "desc",
];

fn hex(color: Rgb) -> String {
    let [r, g, b] = color.map(|value| value.clamp(0.0, 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn rgb(value: &str) -> Option<Rgb> {
    let value = value.trim();
    if value.is_empty() || value.starts_with("url(") || value.eq_ignore_ascii_case("none") {
        return None;
    }
    let color = svgtypes::Color::from_str(value).ok()?;
    (color.alpha > 0).then_some([f64::from(color.red), f64::from(color.green), f64::from(color.blue)])
}

fn neutral(color: Rgb) -> bool {
    let high = color.iter().copied().fold(f64::MIN, f64::max);
    let low = color.iter().copied().fold(f64::MAX, f64::min);
    high - low <= 12.0 || (high < 100.0 && high - low <= 32.0)
}

fn lowest(color: Rgb) -> f64 {
    color.iter().copied().fold(f64::MAX, f64::min)
}

fn highest(color: Rgb) -> f64 {
    color.iter().copied().fold(f64::MIN, f64::max)
}

fn luminance(color: Rgb) -> f64 {
    let channel = |value: f64| {
        let value = (value / 255.0).round_to_byte();
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    channel(color[0]) * 0.2126 + channel(color[1]) * 0.7152 + channel(color[2]) * 0.0722
}

trait RoundToByte {
    fn round_to_byte(self) -> f64;
}

impl RoundToByte for f64 {
    fn round_to_byte(self) -> f64 {
        (self.clamp(0.0, 1.0) * 255.0).round() / 255.0
    }
}

pub(super) fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Move only lightness until `color` reaches `minimum` contrast on `backdrop`.
fn readable(color: &str, backdrop: Rgb, minimum: f64) -> String {
    let target = if contrast([0.0; 3], backdrop) > contrast([255.0; 3], backdrop) { 0.0 } else { 255.0 };
    reach(color, [target; 3], backdrop, minimum)
}

/// Blend `color` towards `target` until it reaches `minimum` contrast.
fn reach(color: &str, target: Rgb, backdrop: Rgb, minimum: f64) -> String {
    let Some(source) = rgb(color) else { return color.to_owned() };
    if contrast(source, backdrop) >= minimum {
        return color.to_owned();
    }
    for step in 1..=40 {
        let next = mix(source, target, f64::from(step) / 40.0);
        if contrast(next, backdrop) >= minimum {
            return hex(next);
        }
    }
    hex(target)
}

fn mix(a: Rgb, b: Rgb, amount: f64) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * amount)
}

/// sRGB (0–255) to OKLab, for lightness changes that keep the hue.
fn oklab(color: Rgb) -> [f64; 3] {
    let linear = color.map(|v| {
        let v = (v / 255.0).clamp(0.0, 1.0);
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let [r, g, b] = linear;
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

/// OKLab to linear sRGB, unclamped (out of gamut when a channel leaves 0–1).
fn linear_from_oklab([lightness, a, b]: [f64; 3]) -> [f64; 3] {
    let l = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (lightness - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
}

/// A colour at OKLab lightness `lightness` with the same hue, its chroma
/// reduced only as far as the sRGB gamut needs.
fn with_lightness(color: Rgb, lightness: f64, saturation: f64) -> Rgb {
    let [_, a, b] = oklab(color);
    let (a, b) = (a * saturation, b * saturation);
    let lightness = lightness.clamp(0.0, 1.0);
    let mut scale = 1.0;
    let mut linear = linear_from_oklab([lightness, a, b]);
    for _ in 0..24 {
        if linear.iter().all(|v| (-1e-4..=1.0001).contains(v)) {
            break;
        }
        scale *= 0.85;
        linear = linear_from_oklab([lightness, a * scale, b * scale]);
    }
    linear.map(|v| {
        let v = v.clamp(0.0, 1.0);
        255.0 * if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    })
}

fn chroma(color: Rgb) -> f64 {
    let [_, a, b] = oklab(color);
    a.hypot(b)
}

/// A dark-theme diagram's colour on a light page: surfaces (fills) become
/// light tints of the same hue, and light ink becomes dark ink. Lightness is
/// mirrored in OKLab, so teal stays teal and orange stays orange.
fn flipped(color: Rgb, surface: bool) -> Rgb {
    let lightness = oklab(color)[0];
    if surface {
        // Light tints, a little softer than the dark original.
        with_lightness(color, 0.99 - 0.4 * lightness, 0.7)
    } else {
        with_lightness(color, (1.0 - lightness).clamp(0.3, 0.85), 1.0)
    }
}

/// Whether a fill is a bright accent (an orange "current" node, a yellow
/// highlight) that reads on light and dark pages alike and keeps its colour.
fn accent(color: Rgb) -> bool {
    oklab(color)[0] >= 0.68 && chroma(color) >= 0.09
}

/// A card tone just off the page: lighter on light paper, a step towards
/// the ink on dark paper (or on paper that is already white).
fn raised(paper: Rgb, ink: Rgb) -> Rgb {
    if luminance(paper) > 0.4 && luminance(paper) < 0.85 {
        mix(paper, [255.0; 3], 0.5)
    } else {
        mix(paper, ink, if luminance(paper) > 0.4 { 0.05 } else { 0.12 })
    }
}

fn multiply(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn point(m: Matrix, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn transform(value: Option<&str>) -> Matrix {
    value
        .and_then(|value| svgtypes::Transform::from_str(value).ok())
        .map_or(IDENTITY, |t| [t.a, t.b, t.c, t.d, t.e, t.f])
}

/// A filled outline flattened to polygons, for label hit tests on curved
/// shapes (pie slices, rounded silhouettes), like Qt's `Path2D` test.
struct Outline {
    rings: Vec<Vec<(f64, f64)>>,
    even_odd: bool,
}

impl Outline {
    fn contains(&self, x: f64, y: f64) -> bool {
        let mut winding = 0_i32;
        let mut crossings = 0_u32;
        for ring in &self.rings {
            for (index, &(x0, y0)) in ring.iter().enumerate() {
                let (x1, y1) = ring[(index + 1) % ring.len()];
                if (y0 <= y) != (y1 <= y) {
                    let cross = x0 + (y - y0) / (y1 - y0) * (x1 - x0);
                    if x < cross {
                        crossings += 1;
                        winding += if y1 > y0 { 1 } else { -1 };
                    }
                }
            }
        }
        if self.even_odd {
            crossings % 2 == 1
        } else {
            winding != 0
        }
    }
}

/// Points of a path when it only has straight segments, plus a flattened
/// outline when it is closed (curved or not).
fn path_geometry(d: &str) -> (Option<Vec<f64>>, Option<Vec<Vec<(f64, f64)>>>) {
    if d.len() > 20_000 {
        return (None, None);
    }
    let mut straight = true;
    let mut points = Vec::new();
    let mut rings: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut ring: Vec<(f64, f64)> = Vec::new();
    let mut closed = false;
    let mut last = (0.0, 0.0);
    for segment in svgtypes::SimplifyingPathParser::from(d) {
        let Ok(segment) = segment else { return (None, None) };
        match segment {
            svgtypes::SimplePathSegment::MoveTo { x, y } => {
                if ring.len() > 2 {
                    rings.push(std::mem::take(&mut ring));
                }
                ring.clear();
                ring.push((x, y));
                points.extend([x, y]);
                last = (x, y);
            }
            svgtypes::SimplePathSegment::LineTo { x, y } => {
                ring.push((x, y));
                points.extend([x, y]);
                last = (x, y);
            }
            svgtypes::SimplePathSegment::CurveTo { x1, y1, x2, y2, x, y } => {
                straight = false;
                for step in 1..=8 {
                    let t = f64::from(step) / 8.0;
                    let u = 1.0 - t;
                    let px = u * u * u * last.0 + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x;
                    let py = u * u * u * last.1 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y;
                    ring.push((px, py));
                }
                last = (x, y);
            }
            svgtypes::SimplePathSegment::Quadratic { x1, y1, x, y } => {
                straight = false;
                for step in 1..=8 {
                    let t = f64::from(step) / 8.0;
                    let u = 1.0 - t;
                    ring.push((u * u * last.0 + 2.0 * u * t * x1 + t * t * x, u * u * last.1 + 2.0 * u * t * y1 + t * t * y));
                }
                last = (x, y);
            }
            svgtypes::SimplePathSegment::ClosePath => {
                closed = true;
                if ring.len() > 2 {
                    rings.push(std::mem::take(&mut ring));
                }
            }
        }
    }
    if ring.len() > 2 {
        rings.push(ring);
    }
    let points = (straight && points.len() >= 6).then_some(points);
    let outline = (closed && !rings.is_empty()).then_some(rings);
    (points, outline)
}

fn number(node: roxmltree::Node, key: &str) -> f64 {
    node.attribute(key)
        .and_then(|value| value.trim().trim_end_matches("px").parse().ok())
        .unwrap_or(0.0)
}

fn bounds(node: roxmltree::Node, matrix: Matrix) -> Option<Bounds> {
    let name = node.tag_name().name();
    let points: Vec<f64> = match name {
        "rect" => {
            let (x, y) = (number(node, "x"), number(node, "y"));
            vec![x, y, x + number(node, "width"), y + number(node, "height")]
        }
        "circle" | "ellipse" => {
            let (x, y) = (number(node, "cx"), number(node, "cy"));
            let rx = number(node, if name == "circle" { "r" } else { "rx" });
            let ry = number(node, if name == "circle" { "r" } else { "ry" });
            vec![x - rx, y - ry, x + rx, y + ry]
        }
        "polygon" => node
            .attribute("points")
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().unwrap_or(f64::NAN))
            .collect(),
        "path" => path_geometry(node.attribute("d").unwrap_or("")).0.unwrap_or_default(),
        _ => Vec::new(),
    };
    if points.len() < 4 || points.len() > 20_000 || points.len() % 2 == 1 || points.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut result = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for pair in points.chunks_exact(2) {
        let (x, y) = point(matrix, pair[0], pair[1]);
        result = [result[0].min(x), result[1].min(y), result[2].max(x), result[3].max(y)];
    }
    Some(result)
}

/// `simplecss` selector matching over the inert XML tree.
#[derive(Clone, Copy)]
struct Element<'a, 'input>(roxmltree::Node<'a, 'input>);

impl simplecss::Element for Element<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Element)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Element)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, local_name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        self.0.attribute(local_name).is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild) && self.0.prev_sibling_element().is_none()
    }
}

const PAINT_KEYS: [&str; 6] = ["fill", "stroke", "stroke-width", "filter", "fill-opacity", "opacity"];

fn without_comments_and_keyframes(css: &str) -> Option<String> {
    let mut plain = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        plain.push_str(&rest[..start]);
        rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    plain.push_str(rest);
    let lower = plain.to_ascii_lowercase();
    if ["@media", "@supports", "@layer"].iter().any(|rule| lower.contains(rule)) {
        return None;
    }
    let mut result = String::with_capacity(plain.len());
    let mut offset = 0;
    while let Some(found) = lower[offset..].find("keyframes") {
        let at = lower[..offset + found].rfind('@')?;
        let open = offset + lower[offset + found..].find('{')? + found;
        result.push_str(&plain[offset..at]);
        let mut depth = 1;
        let mut index = open + 1;
        for (position, ch) in plain[open + 1..].char_indices() {
            index = open + 1 + position + ch.len_utf8();
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        if depth != 0 {
            return None;
        }
        offset = index;
    }
    result.push_str(&plain[offset..]);
    Some(result)
}

fn inline_style(node: roxmltree::Node) -> Vec<(String, String)> {
    node.attribute("style")
        .unwrap_or("")
        .split(';')
        .filter_map(|declaration| {
            let (key, value) = declaration.split_once(':')?;
            Some((key.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect()
}

struct Paint {
    node: roxmltree::NodeId,
    index: usize,
    fill: String,
    stroke: String,
    bounds: Option<Bounds>,
    /// Where it draws (lines and curved outlines too), for overlap tests.
    extent: Option<Bounds>,
    /// Its clip rectangle: a bar clipped to the axes is no label's backdrop.
    clip: Option<Bounds>,
    label: bool,
    paper: bool,
    new_fill: String,
    /// Fill opacity, group opacity included.
    alpha: f64,
    x: f64,
    y: f64,
}

struct Context<'a, 'input> {
    cascade: HashMap<roxmltree::NodeId, HashMap<&'static str, String>>,
    paints: Vec<Paint>,
    outlines: HashMap<roxmltree::NodeId, Outline>,
    paper: Rgb,
    ink: Rgb,
    monochrome: bool,
    view_area: f64,
    has_drawing: bool,
    document: &'a roxmltree::Document<'input>,
}

impl Context<'_, '_> {
    fn value(&self, node: roxmltree::Node, key: &str) -> Option<String> {
        self.cascade.get(&node.id()).and_then(|values| values.get(key)).cloned()
    }

    fn opacity(&self, node: roxmltree::Node, key: &str) -> Option<f64> {
        let value = self.value(node, key)?;
        let value = value.trim();
        let number = value.strip_suffix('%').map_or_else(|| value.parse().ok(), |v| v.parse::<f64>().ok().map(|v| v / 100.0))?;
        Some(f64::clamp(number, 0.0, 1.0))
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(
        &mut self,
        node: roxmltree::Node,
        mut fill: String,
        mut stroke: String,
        matrix: Matrix,
        mut label: bool,
        mut fill_opacity: f64,
        mut opacity: f64,
        mut clip: Option<Bounds>,
    ) {
        let name = node.tag_name().name();
        if SKIPPED.contains(&name) {
            return;
        }
        if let Some(own) = self.value(node, "fill").filter(|value| value != "inherit") {
            fill = own;
        }
        if let Some(own) = self.value(node, "stroke").filter(|value| value != "inherit") {
            stroke = own;
        }
        let matrix = multiply(matrix, transform(node.attribute("transform")));
        fill_opacity = self.opacity(node, "fill-opacity").unwrap_or(fill_opacity);
        let clipped = node
            .attribute("clip-path")
            .and_then(|url| url.trim().strip_prefix("url(#")?.strip_suffix(')'))
            .and_then(|id| self.document.descendants().find(|n| n.tag_name().name() == "clipPath" && n.attribute("id") == Some(id)))
            .and_then(|path| path.children().filter(roxmltree::Node::is_element).find_map(|shape| bounds(shape, matrix)));
        if let Some(b) = clipped {
            clip = Some(clip.map_or(b, |c| [c[0].max(b[0]), c[1].max(b[1]), c[2].min(b[2]), c[3].min(b[3])]));
        }
        opacity *= self.opacity(node, "opacity").unwrap_or(1.0);
        label = label
            || name == "text"
            || name == "tspan"
            || node.attribute("id").is_some_and(|id| id.starts_with("text_") || id.starts_with("text-"));
        if PAINTED.contains(&name) {
            let shape = if label { None } else { bounds(node, matrix) };
            let area = shape.map_or(0.0, |b| (b[2] - b[0]) * (b[3] - b[1]));
            let color = rgb(&fill);
            let is_paper = shape.is_some()
                && self.view_area > 0.0
                && area >= self.view_area * 0.65
                && color.is_some_and(|c| neutral(c) && (lowest(c) > 180.0 || self.has_drawing));
            let mut new_fill = fill.clone();
            if let (Some(c), false) = (color, label) {
                if is_paper {
                    new_fill = hex(self.paper);
                } else if self.monochrome {
                    new_fill = hex(if shape.is_some() { self.paper } else { self.ink });
                } else if neutral(c) && (shape.is_some() || (name == "path" && rgb(&stroke).is_some())) && lowest(c) <= 180.0 && contrast(c, self.paper) < 3.0 {
                    // A card tone close to the page (a dark-themed diagram's
                    // node on a dark page): a surface a step off the paper,
                    // never a solid ink slab behind dark-on-light labels.
                    new_fill = hex(raised(self.paper, self.ink));
                } else if neutral(c) {
                    new_fill = hex(if lowest(c) > 180.0 { self.paper } else { self.ink });
                } else if shape.is_some() && highest(c) < 180.0 && contrast(c, self.paper) < 1.6 {
                    new_fill = readable(&fill, self.paper, 3.0);
                }
            }
            // The filled area itself, not its bounding box: a diagonal band
            // must not count as the backdrop of labels beside it.
            if !label && color.is_some() && matches!(name, "path" | "polygon") {
                let rings = if name == "polygon" {
                    bounds(node, IDENTITY).and_then(|_| {
                        let values: Vec<f64> = node
                            .attribute("points")?
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .filter_map(|part| part.parse().ok())
                            .collect();
                        Some(vec![values.chunks_exact(2).map(|pair| (pair[0], pair[1])).collect::<Vec<_>>()])
                    })
                } else {
                    let d = node.attribute("d").unwrap_or("");
                    d.trim_end().ends_with(['z', 'Z']).then(|| path_geometry(d).1).flatten()
                };
                if let Some(rings) = rings {
                    let rings = rings
                        .into_iter()
                        .map(|ring| ring.into_iter().map(|(x, y)| point(matrix, x, y)).collect())
                        .collect();
                    let even_odd = self.value(node, "fill-rule").as_deref() == Some("evenodd");
                    self.outlines.insert(node.id(), Outline { rings, even_odd });
                }
            }
            let extent = shape.or_else(|| {
                let ring = self.outlines.get(&node.id()).map(|o| o.rings.concat());
                let line = (name == "line").then(|| {
                    let (a, b) = (point(matrix, number(node, "x1"), number(node, "y1")), point(matrix, number(node, "x2"), number(node, "y2")));
                    vec![a, b]
                });
                let points = ring.or(line).filter(|points| !points.is_empty())?;
                Some(points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, &(x, y)| {
                    [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
                }))
            });
            // Where its backdrop is sampled: a shape's centre, a label's
            // anchor, and the middle of a line (an edge between two nodes
            // sits on the page, not at the origin).
            let (x, y) = match (shape, extent, label) {
                (Some(b), _, _) | (None, Some(b), false) => ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0),
                _ => point(matrix, number(node, "x"), number(node, "y")),
            };
            self.paints.push(Paint {
                node: node.id(),
                index: self.paints.len(),
                fill: fill.clone(),
                stroke: stroke.clone(),
                bounds: shape,
                extent: extent.map(|e| clip.map_or(e, |c| [e[0].max(c[0]), e[1].max(c[1]), e[2].min(c[2]), e[3].min(c[3])])),
                clip,
                label,
                paper: is_paper,
                new_fill,
                alpha: fill_opacity * opacity,
                x,
                y,
            });
        }
        for child in node.children().filter(roxmltree::Node::is_element) {
            self.visit(child, fill.clone(), stroke.clone(), matrix, label, fill_opacity, opacity, clip);
        }
    }
}

/// Recolour a validated SVG for the theme. `None` keeps the source as is
/// (too large, unsupported stylesheet, or not SVG).
pub(super) fn adapt(source: &str, paper: [u8; 3], ink: [u8; 3], monochrome: bool) -> Option<String> {
    adapt_report(source, paper, ink, monochrome).map(|(svg, _)| svg)
}

/// A themed text or line colour against the backdrop it sits on.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct Check {
    pub(super) what: &'static str,
    pub(super) color: String,
    pub(super) background: String,
    pub(super) contrast: f64,
    pub(super) minimum: f64,
}

impl Check {
    fn new(what: &'static str, color: &str, background: Rgb, minimum: f64) -> Self {
        let contrast = rgb(color).map_or(21.0, |c| contrast(c, background));
        Self { what, color: color.to_owned(), background: hex(background), contrast, minimum }
    }
}

/// `adapt`, plus the contrast each text and line ended up with.
pub(super) fn adapt_report(source: &str, paper: [u8; 3], ink: [u8; 3], monochrome: bool) -> Option<(String, Vec<Check>)> {
    if source.len() > 1_000_000 {
        return None;
    }
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let document = roxmltree::Document::parse_with_options(source, options).ok()?;
    let root = document.root_element();
    if root.tag_name().name() != "svg" {
        return None;
    }
    let nodes: Vec<roxmltree::Node> = root.descendants().filter(roxmltree::Node::is_element).collect();
    if nodes.len() > 6000 {
        return None;
    }
    // Resolve ordinary embedded paint rules (Mermaid, Matplotlib, Graphviz).
    let mut css = String::new();
    for style in nodes.iter().filter(|node| node.tag_name().name() == "style") {
        let text: String = style.children().filter_map(|child| child.text()).collect();
        css.push_str(&without_comments_and_keyframes(&text)?);
        css.push('\n');
    }
    let sheet = simplecss::StyleSheet::parse(&css);
    if sheet.rules.len() > 256 {
        return None;
    }
    let mut cascade: HashMap<roxmltree::NodeId, HashMap<&'static str, String>> = HashMap::new();
    for &node in &nodes {
        let mut values: HashMap<&'static str, String> = HashMap::new();
        for key in ["fill", "stroke", "stroke-width", "filter", "fill-rule", "fill-opacity", "opacity"] {
            if let Some(value) = node.attribute(key) {
                values.insert(key, value.trim().to_owned());
            }
        }
        let mut chosen: HashMap<&'static str, (u32, bool)> = HashMap::new();
        for rule in &sheet.rules {
            if !rule.selector.matches(&Element(node)) {
                continue;
            }
            let [a, b, c] = rule.selector.specificity();
            let weight = u32::from(a) * 10_000 + u32::from(b) * 100 + u32::from(c);
            for declaration in &rule.declarations {
                let Some(&key) = PAINT_KEYS.iter().find(|&&key| key == declaration.name) else { continue };
                let prior = chosen.get(key).copied();
                let wins = match prior {
                    None => true,
                    Some((w, important)) => (declaration.important && !important) || (declaration.important == important && weight >= w),
                };
                if wins {
                    chosen.insert(key, (weight, declaration.important));
                    values.insert(key, declaration.value.trim().to_owned());
                }
            }
        }
        for (key, value) in inline_style(node) {
            if let Some(&key) = ["fill", "stroke", "stroke-width", "filter", "fill-rule", "fill-opacity", "opacity"].iter().find(|&&k| k == key) {
                if chosen.get(key).is_some_and(|&(_, important)| important) {
                    continue;
                }
                values.insert(key, value.trim_end_matches("!important").trim().to_owned());
            }
        }
        if !values.is_empty() {
            cascade.insert(node.id(), values);
        }
    }
    let to_rgb = |c: [u8; 3]| c.map(f64::from);
    let view: Vec<f64> = root
        .attribute("viewBox")
        .map(|v| v.split(|c: char| c.is_whitespace() || c == ',').filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect())
        .unwrap_or_else(|| vec![0.0, 0.0, number(root, "width"), number(root, "height")]);
    let view_area = if view.len() == 4 { view[2] * view[3] } else { 0.0 };
    let has_drawing = nodes
        .iter()
        .filter(|node| {
            ["path", "rect", "circle", "ellipse", "polygon", "line", "text", "use"].contains(&node.tag_name().name())
                && !node.ancestors().any(|a| a.tag_name().name() == "defs")
        })
        .count()
        > 1;
    let mut context = Context {
        cascade,
        paints: Vec::new(),
        outlines: HashMap::new(),
        paper: to_rgb(paper),
        ink: to_rgb(ink),
        monochrome,
        view_area,
        has_drawing,
        document: &document,
    };
    context.visit(root, "#000000".into(), "none".into(), IDENTITY, false, 1.0, 1.0, None);
    let (paper, ink) = (context.paper, context.ink);
    let mut edits: HashMap<roxmltree::NodeId, Vec<(&'static str, String)>> = HashMap::new();
    // Keep pie slices and similar categories apart in monochrome.
    if monochrome {
        let tones: HashMap<String, f64> = context
            .paints
            .iter()
            .filter(|p| !p.label && context.outlines.contains_key(&p.node))
            .filter_map(|p| rgb(&p.fill).map(|c| (hex(c), (c[0] + c[1] + c[2]) / 765.0)))
            .collect();
        let low = tones.values().copied().fold(f64::MAX, f64::min);
        let high = tones.values().copied().fold(f64::MIN, f64::max);
        if high - low > 0.02 {
            for paint in context.paints.iter_mut().filter(|p| !p.label && !p.paper) {
                if let Some(&tone) = rgb(&paint.fill).and_then(|c| tones.get(&hex(c))) {
                    let t = 0.15 + 0.65 * (tone - low) / (high - low);
                    paint.new_fill = hex([0, 1, 2].map(|i| ink[i] * (1.0 - t) + paper[i] * t));
                }
            }
        }
    }
    let shapes: Vec<usize> = (0..context.paints.len())
        .filter(|&i| {
            let p = &context.paints[i];
            (p.bounds.is_some() || context.outlines.contains_key(&p.node)) && rgb(&p.fill).is_some()
        })
        .collect();
    let inside = |b: Bounds, x: f64, y: f64| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3];
    let contains = |p: &Paint, x: f64, y: f64| {
        p.clip.is_none_or(|c| inside(c, x, y))
            && match context.outlines.get(&p.node) {
                Some(outline) => outline.contains(x, y),
                None => p.bounds.is_some_and(|b| inside(b, x, y)),
            }
    };
    let card_tone = hex(raised(paper, ink));
    // On a light page the figure keeps its own palette: only its plain
    // light background clears to the page, and only neutral (black, grey,
    // white) text is re-inked for contrast. Fills, coloured labels and
    // strokes are the author's and stay as drawn, at full opacity.
    let light_page = !monochrome && luminance(paper) > 0.45;
    let dark_authored = light_page && authored_for_dark(&context);
    // What each painted fill finally became, for the labels drawn on it.
    let mut painted: HashMap<usize, Rgb> = HashMap::new();
    let mut report = Vec::new();
    for paint in &context.paints {
        let node = context.document.get_node(paint.node).unwrap();
        let mut set: Vec<(&'static str, String)> = Vec::new();
        if context.value(node, "filter").is_some_and(|f| f.contains("drop-shadow(")) {
            set.push(("filter", "none".into()));
        }
        let local = shapes
            .iter()
            .rev()
            .map(|&i| &context.paints[i])
            .find(|p| p.index < paint.index && painted.contains_key(&p.index) && contains(p, paint.x, paint.y));
        // A translucent fill (Matplotlib's shaded bands) tints the paper.
        let background = local
            .and_then(|p| painted.get(&p.index).map(|&c| mix(paper, c, p.alpha)))
            .unwrap_or(paper);
        // Whether a panel hides anything drawn before it.
        let hides = || {
            let Some(b) = paint.extent else { return true };
            context.paints[..paint.index].iter().any(|p| {
                let visible = painted.contains_key(&p.index) || (!p.label && rgb(&p.stroke).is_some()) || p.label;
                let overlaps = match p.extent {
                    Some(e) => e[0] < b[2] && e[2] > b[0] && e[1] < b[3] && e[3] > b[1],
                    None => p.label && p.x > b[0] && p.x < b[2] && p.y > b[1] && p.y < b[3],
                };
                visible && overlaps
            })
        };
        if dark_authored {
            // A diagram drawn for a dark page, on a light one: its dark
            // backdrop goes, dark surfaces become light tints and light ink
            // becomes dark ink of the same hue. Bright accents stay.
            if let Some(c) = rgb(&paint.fill) {
                let fill = if paint.label {
                    let on_accent = local.is_some_and(|p| rgb(&p.fill).is_some_and(|f| accent(f) && painted.get(&p.index) == Some(&f)));
                    let intended = if on_accent { paint.fill.clone() } else { hex(flipped(c, false)) };
                    let fill = readable(&intended, background, 4.5);
                    report.push(Check::new("text", &fill, background, 4.5));
                    fill
                } else if backdrop(paint, context.view_area) {
                    "none".to_owned()
                } else if accent(c) {
                    paint.fill.clone()
                } else {
                    hex(flipped(c, true))
                };
                if !paint.label {
                    if let Some(color) = rgb(&fill) {
                        painted.insert(paint.index, color);
                    }
                }
                set.push(("fill", fill));
            }
            if let Some(edge) = rgb(&paint.stroke) {
                let stroke = if !paint.label && backdrop(paint, context.view_area) {
                    "none".to_owned()
                } else {
                    let stroke = readable(&hex(flipped(edge, false)), background, 3.0);
                    if !paint.label {
                        report.push(Check::new("stroke", &stroke, background, 3.0));
                    }
                    stroke
                };
                set.push(("stroke", stroke));
            }
            if !set.is_empty() {
                edits.entry(paint.node).or_default().extend(set);
            }
            continue;
        }
        if light_page {
            if let Some(c) = rgb(&paint.fill) {
                let closed = paint.bounds.is_some() || context.outlines.contains_key(&paint.node);
                let fill = if paint.label {
                    // Neutral text is re-inked; coloured text keeps its hue
                    // and is only deepened as far as it must be to read.
                    let minimum = if neutral(c) { 7.0 } else { 3.0 };
                    let fill = readable(&paint.fill, background, minimum);
                    report.push(Check::new("text", &fill, background, minimum.min(4.5)));
                    fill
                } else if (paint.paper || covers_view(paint, context.view_area)) && neutral(c) && lowest(c) >= 235.0 {
                    "none".to_owned()
                } else if closed && neutral(c) && lowest(c) >= 235.0 && paint.stroke == "none" && !hides() {
                    // A borderless near-white panel over nothing (Matplotlib's
                    // axes face): backdrop, not content, so the page shows.
                    "none".to_owned()
                } else {
                    paint.fill.clone()
                };
                if !paint.label {
                    if let Some(color) = rgb(&fill) {
                        painted.insert(paint.index, color);
                    }
                }
                set.push(("fill", fill));
            }
            if let Some(edge) = rgb(&paint.stroke) {
                // Only a pale frame around the whole figure goes: the reader
                // frames the picture itself.
                let frame = paint.paper && covers_view(paint, context.view_area) && lowest(edge) >= 180.0;
                let pale = !paint.label && lowest(edge) >= 180.0 && highest(edge) - lowest(edge) <= 40.0;
                // An outline that already stands out from its own shape's fill
                // (white gaps between bars, a bright ring on a dark node).
                let closed = paint.bounds.is_some() || context.outlines.contains_key(&paint.node);
                let separated = !paint.label && closed && painted.get(&paint.index).is_some_and(|&f| contrast(edge, f) >= 3.0);
                let stroke = if frame {
                    "none".to_owned()
                } else if separated {
                    paint.stroke.clone()
                } else if pale {
                    // Pale dividers and grid lines stay quiet, in the page's
                    // own ink, but never vanish into it.
                    let stroke = reach(&hex(mix(paper, ink, 0.16)), ink, background, DIVIDER);
                    report.push(Check::new("divider", &stroke, background, DIVIDER));
                    stroke
                } else {
                    let stroke = readable(&paint.stroke, background, 3.0);
                    if !paint.label {
                        report.push(Check::new("stroke", &stroke, background, 3.0));
                    }
                    stroke
                };
                set.push(("stroke", stroke));
            }
            if !set.is_empty() {
                edits.entry(paint.node).or_default().extend(set);
            }
            continue;
        }
        if let Some(c) = rgb(&paint.fill) {
            let intended = if paint.label {
                if monochrome || neutral(c) { hex(ink) } else { paint.fill.clone() }
            } else {
                paint.new_fill.clone()
            };
            let closed = paint.bounds.is_some() || context.outlines.contains_key(&paint.node);
            // A light neutral panel (Matplotlib's axes face) deliberately
            // becomes paper, as in the Qt reader; only other faint shapes
            // are lifted off their backdrop.
            let faint = !paint.label
                && paint.bounds.is_some()
                && !paint.paper
                && intended != hex(paper)
                && rgb(&intended) == Some(c)
                && paint.stroke == "none"
                && rgb(&intended).is_some_and(|i| contrast(i, background) < 1.6);
            let paperish = !paint.label && closed && (paint.paper || intended == hex(paper));
            let fill = if paperish && (paint.paper || covers_view(paint, context.view_area) || (paint.stroke == "none" && !hides())) {
                // The picture's own background or a borderless panel is just
                // backdrop: leave it clear, so the note's own surface
                // (translucent windows included) shows through rather than
                // a slightly different shaded slab.
                "none".to_owned()
            } else if paperish && paint.stroke != "none" {
                // A node or box with an outline: a card tone just off the page.
                card_tone.clone()
            } else if paint.label {
                let minimum = if neutral(c) { 7.0 } else { 4.5 };
                let fill = readable(&intended, background, minimum);
                report.push(Check::new("text", &fill, background, 4.5));
                fill
            } else if faint {
                readable(&intended, background, 1.6)
            } else {
                intended
            };
            if !paint.label {
                if let Some(color) = rgb(&fill) {
                    painted.insert(paint.index, color);
                }
            }
            set.push(("fill", fill));
        }
        if let Some(edge) = rgb(&paint.stroke) {
            let width: f64 = context
                .value(node, "stroke-width")
                .and_then(|w| w.trim_end_matches("px").trim().parse().ok())
                .unwrap_or(1.0);
            let halo = neutral(edge) && lowest(edge) > 230.0 && width >= 4.0;
            // Pale grey-blue card borders and dividers (#e2e8f0, #cbd5e1)
            // stay quiet next to the drawing, but never fade out.
            let pale = !paint.label
                && lowest(edge) >= 180.0
                && highest(edge) - lowest(edge) <= 40.0;
            let stroke = if halo {
                hex(paper)
            } else if pale && paint.paper && covers_view(paint, context.view_area) {
                // The reader frames the picture; a second outer box is noise.
                "none".to_owned()
            } else if pale {
                let stroke = reach(&hex(mix(paper, ink, 0.16)), ink, background, 2.2);
                report.push(Check::new("divider", &stroke, background, 2.2));
                stroke
            } else {
                let intended = if monochrome || neutral(edge) { hex(ink) } else { paint.stroke.clone() };
                let stroke = readable(&intended, background, 3.0);
                if !paint.label {
                    report.push(Check::new("stroke", &stroke, background, 3.0));
                }
                stroke
            };
            set.push(("stroke", stroke));
        }
        if !set.is_empty() {
            edits.entry(paint.node).or_default().extend(set);
        }
    }
    // Arrowheads live in <defs>; give them the same legible edge colour.
    for marker in nodes.iter().filter(|n| n.tag_name().name() == "marker") {
        for node in marker.descendants().filter(roxmltree::Node::is_element) {
            for key in ["fill", "stroke"] {
                let value = context.value(node, key);
                let value = match (value, node == *marker && key == "fill") {
                    (Some(value), _) => value,
                    (None, true) => hex(ink),
                    (None, false) => continue,
                };
                if let Some(c) = rgb(&value) {
                    if dark_authored {
                        let flipped = readable(&hex(flipped(c, false)), paper, 3.0);
                        edits.entry(node.id()).or_default().push((key, flipped));
                        continue;
                    }
                    if light_page {
                        if contrast(c, paper) < 3.0 {
                            edits.entry(node.id()).or_default().push((key, readable(&value, paper, 3.0)));
                        }
                        continue;
                    }
                    let intended = if monochrome || neutral(c) { hex(ink) } else { value };
                    edits.entry(node.id()).or_default().push((key, readable(&intended, paper, 3.0)));
                }
            }
        }
    }
    edits.entry(root.id()).or_default().push(("color", hex(ink)));
    Some((rewrite(source, &document, edits), report))
}

/// Lowest contrast for pale dividers and grid lines on the page.
const DIVIDER: f64 = 2.2;

/// Whether a shape is the picture's own background (most of the view).
fn covers_view(paint: &Paint, view_area: f64) -> bool {
    paint.bounds.is_some_and(|b| view_area > 0.0 && (b[2] - b[0]) * (b[3] - b[1]) >= 0.85 * view_area)
}

/// A filled shape under most of the picture: its backdrop.
fn backdrop(paint: &Paint, view_area: f64) -> bool {
    !paint.label && (paint.paper || paint.bounds.is_some_and(|b| view_area > 0.0 && (b[2] - b[0]) * (b[3] - b[1]) >= 0.65 * view_area))
}

/// Whether a diagram was drawn for a dark page: a dark backdrop under the
/// whole picture, or (with no backdrop) mostly light lines and labels on
/// mostly dark shapes, like light-on-navy nodes with pale-blue edges.
fn authored_for_dark(context: &Context) -> bool {
    let area = |b: Bounds| (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    if context.paints.iter().any(|p| backdrop(p, context.view_area) && p.alpha > 0.5 && rgb(&p.fill).is_some_and(|c| luminance(c) < 0.06)) {
        return true;
    }
    let (mut light_ink, mut dark_ink) = (0_usize, 0_usize);
    let (mut light_area, mut dark_area) = (0.0, 0.0);
    for p in &context.paints {
        let ink = if p.label { rgb(&p.fill) } else { rgb(&p.stroke) };
        if let Some(c) = ink {
            let l = luminance(c);
            if l >= 0.4 {
                light_ink += 1;
            } else if l <= 0.2 {
                dark_ink += 1;
            }
        }
        if p.label {
            continue;
        }
        let extent = p.bounds.or_else(|| context.outlines.contains_key(&p.node).then_some(p.extent).flatten());
        if let (Some(c), Some(b)) = (rgb(&p.fill), extent) {
            let l = luminance(c);
            if l < 0.16 {
                dark_area += area(b) * p.alpha;
            } else if l > 0.45 && !accent(c) {
                light_area += area(b) * p.alpha;
            }
        }
    }
    light_ink >= 2 && light_ink >= 2 * dark_ink && dark_area > 0.0 && dark_area >= light_area
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

/// Splice the new paints into each element's `style` (inline style with
/// `!important` wins over presentation attributes and class rules).
fn rewrite(
    source: &str,
    document: &roxmltree::Document,
    edits: HashMap<roxmltree::NodeId, Vec<(&'static str, String)>>,
) -> String {
    let mut splices: Vec<(std::ops::Range<usize>, String)> = Vec::with_capacity(edits.len());
    for (id, values) in edits {
        let node = document.get_node(id).unwrap();
        let mut declarations: Vec<String> = node
            .attribute("style")
            .unwrap_or("")
            .split(';')
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .filter(|d| {
                let key = d.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
                !values.iter().any(|(k, _)| *k == key)
            })
            .map(str::to_owned)
            .collect();
        declarations.extend(values.iter().map(|(key, value)| format!("{key}:{value} !important")));
        let style = escape(&declarations.join(";"));
        if let Some(attribute) = node.attributes().find(|a| a.name() == "style" && a.namespace().is_none()) {
            splices.push((attribute.range_value(), style));
        } else {
            let start = node.range().start;
            let name_end = source[start + 1..]
                .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .map_or(start + 1, |offset| start + 1 + offset);
            splices.push((name_end..name_end, format!(" style=\"{style}\"")));
        }
    }
    splices.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut result = source.to_owned();
    for (range, text) in splices {
        result.replace_range(range, &text);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_label_on_dark_node_stays_light() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><circle cx="50" cy="50" r="30" fill="#153d4b"/><text x="50" y="55" fill="#e9f3f9">35</text></svg>"##;
        let out = adapt(svg, [18, 18, 20], [220, 200, 240], false).unwrap();
        let text_style = out.split("<text").nth(1).unwrap();
        let fill = text_style.split("fill:").nth(1).unwrap().split(' ').next().unwrap();
        let color = rgb(fill).unwrap();
        assert!(luminance(color) > 0.6, "label became {fill}");
        assert!(roxmltree::Document::parse(&out).is_ok());
    }

    /// `SMD_SVG_IN=file SMD_SVG_OUT=file [SMD_SVG_PAPER=#hex SMD_SVG_INK=#hex] cargo test adapt_file -- --ignored`
    #[test]
    #[ignore]
    fn adapt_file() {
        let source = std::fs::read_to_string(std::env::var("SMD_SVG_IN").unwrap()).unwrap();
        let color = |key: &str, fallback: [u8; 3]| {
            std::env::var(key).ok().and_then(|v| rgb(&v)).map_or(fallback, |c| c.map(|v| v as u8))
        };
        let (paper, ink) = (color("SMD_SVG_PAPER", [0x17, 0x13, 0x1b]), color("SMD_SVG_INK", [0xd9, 0xc4, 0xf2]));
        let out = adapt(&source, paper, ink, false).unwrap();
        std::fs::write(std::env::var("SMD_SVG_OUT").unwrap(), out).unwrap();
    }

    /// Real figures from the user's notes (Matplotlib plots with clipped
    /// bars and translucent bands, a node diagram, and a hand-written SVG
    /// with pale dividers): after theming, every text and line keeps a
    /// legible contrast on the backdrop it actually sits on, in light,
    /// dark and tinted themes.
    #[test]
    fn real_figures_stay_legible_in_every_theme() {
        let figures = [
            ("xor", include_str!("testdata/xor-hidden.svg")),
            ("neuron", include_str!("testdata/neuron.svg")),
            ("bars", include_str!("testdata/ensemble-var.svg")),
            ("units", include_str!("testdata/ece-units.svg")),
        ];
        // (paper, ink) as the reader passes them: blue light/dark, the
        // default cream, and amber light.
        let themes = [
            ([0xd4, 0xe0, 0xfb], [0x3f, 0x5f, 0x90]),
            ([0x11, 0x13, 0x18], [0xa8, 0xc8, 0xff]),
            ([0xfd, 0xf7, 0xee], [0x65, 0x44, 0x83]),
            ([0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a]),
            ([0x17, 0x12, 0x0e], [0xf4, 0xe8, 0xdb]),
        ];
        for (name, svg) in figures {
            for (paper, ink) in themes {
                let (out, report) = adapt_report(svg, paper, ink, false).unwrap();
                assert!(roxmltree::Document::parse_with_options(&out, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).is_ok());
                assert!(report.iter().any(|check| check.what == "text"), "{name}: no labels checked");
                let page = paper.map(f64::from);
                for check in &report {
                    assert!(check.contrast >= check.minimum, "{name} on {paper:?}: {check:?}");
                    // Labels on the page or a pale tint must read against
                    // the page itself (no inverted, near-paper text).
                    let backdrop = rgb(&check.background).unwrap();
                    if check.what == "text" && contrast(backdrop, page) < 1.5 && luminance(page) < 0.45 {
                        let color = rgb(&check.color).unwrap();
                        assert!(contrast(color, page) >= 4.5, "{name} on {paper:?}: {check:?}");
                    }
                }
                // No cream or white slab survives on a dark page (a light
                // page keeps the figure's own fills; see below).
                if luminance(page) < 0.45 {
                    for slab in ["#fbfaf6", "#ffffff"] {
                        assert!(!out.contains(&format!("fill:{slab} !important")), "{name} on {paper:?} kept {slab}");
                    }
                }
            }
        }
        // The XOR band is a translucent tint, so its neighbours keep dark
        // ink in a light theme instead of being lifted to white.
        let (_, report) = adapt_report(figures[0].1, [0xd4, 0xe0, 0xfb], [0x3f, 0x5f, 0x90], false).unwrap();
        assert!(report.iter().filter(|c| c.what == "text").all(|c| luminance(rgb(&c.color).unwrap()) < 0.3), "{report:?}");
    }

    /// The IML bias/variance bullseye on a light peach page: its panel
    /// background clears to the page, but the white rings, the peach
    /// targets, the coloured titles and the ring strokes stay as drawn.
    #[test]
    fn a_light_page_keeps_the_figures_own_palette() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300"><g id="patch_1"><path d="M 0 300 L 400 300 L 400 0 L 0 0 z" style="fill: #fbfaf6"/></g><circle cx="200" cy="160" r="110" style="fill: #ffffff; stroke: #7a8594; stroke-width: 1.5"/><circle cx="200" cy="160" r="70" style="fill: #e6e9ed; stroke: #7a8594; stroke-width: 1.5"/><circle cx="200" cy="160" r="30" style="fill: #f6dada; stroke: #7a8594; stroke-width: 1.5"/><circle cx="230" cy="150" r="4" style="fill: #2f6db5"/><text x="200" y="30" style="font-size: 15px; fill: #c93c3c">High bias, high variance</text><text x="200" y="290" style="font-size: 12px; fill: #7a8594">bullseye = true f(x)</text></svg>"##;
        for (paper, ink) in [([0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a]), ([0xfd, 0xf7, 0xee], [0x65, 0x44, 0x83])] {
            let out = adapt(svg, paper, ink, false).unwrap();
            let fills = |text: &str| text.matches("fill:").count();
            // The figure background (patch_1, #fbfaf6) clears.
            let background = out.split("id=\"patch_1\"").nth(1).unwrap().split("</g>").next().unwrap();
            assert!(background.contains("fill:none"), "{background}");
            // Every other source colour survives unchanged.
            for color in ["#ffffff", "#e6e9ed", "#f6dada", "#2f6db5", "#c93c3c"] {
                assert!(out.to_lowercase().contains(&format!("fill:{color}")), "{color} lost on {paper:?}");
            }
            assert!(fills(&out) >= 7);
            assert!(out.contains("stroke:#7a8594"), "ring strokes changed on {paper:?}");
            assert!(!out.contains("opacity:0."), "faded on {paper:?}");
        }
    }

    /// On a dark page only neutral greys, black and white are inverted:
    /// a pastel target keeps its own tint and the coloured title stays.
    #[test]
    fn a_dark_page_inverts_only_neutrals() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300"><rect width="400" height="300" fill="#ffffff"/><circle cx="200" cy="160" r="110" fill="#ffffff" stroke="#7a8594"/><circle cx="200" cy="160" r="30" fill="#f6dada" stroke="#7a8594"/><circle cx="230" cy="150" r="4" fill="#2f6db5"/><text x="200" y="30" fill="#c93c3c">High bias</text></svg>"##;
        let out = adapt(svg, [0x17, 0x12, 0x0e], [0xf4, 0xe8, 0xdb], false).unwrap();
        assert!(out.contains("fill:#f6dada"), "{out}");
        assert!(out.contains("fill:#2f6db5"), "{out}");
        assert!(!out.contains("opacity:0."), "{out}");
    }

    fn hue(color: Rgb) -> f64 {
        let [_, a, b] = oklab(color);
        b.atan2(a).to_degrees()
    }

    fn style_of<'a>(out: &'a str, tag: &str, nth: usize, key: &str) -> &'a str {
        let element = out.split(&format!("<{tag}")).nth(nth).unwrap();
        element.split(&format!("{key}:")).nth(1).unwrap().split([' ', ';', '"']).next().unwrap()
    }

    /// Matplotlib's axes faces (borderless near-white panels under the
    /// curves) clear to the page on a light theme, as the figure's own
    /// background does, so no white plot areas remain.
    #[test]
    fn a_light_page_clears_matplotlib_axes_faces() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 200"><g id="patch_1"><path d="M 0 200 L 400 200 L 400 0 L 0 0 z" style="fill: #fbfaf6"/></g><g id="patch_2"><path d="M 10 190 L 190 190 L 190 40 L 10 40 z" style="fill: #fbfaf6"/></g><path d="M 10 190 L 10 40" style="fill: none; stroke: #1f2d3d; stroke-width: 1.6"/><path d="M 20 100 C 60 20 120 180 180 60" style="fill: none; stroke: #e67e22; stroke-width: 2"/><g id="patch_3"><path d="M 210 190 L 390 190 L 390 40 L 210 40 z" style="fill: #ffffff"/></g></svg>"##;
        let out = adapt(svg, [0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a], false).unwrap();
        for id in ["patch_1", "patch_2", "patch_3"] {
            let panel = out.split(&format!("id=\"{id}\"")).nth(1).unwrap().split("</g>").next().unwrap();
            assert!(panel.contains("fill:none"), "{id} stayed: {panel}");
        }
    }

    /// The DSA notes' BFS card was drawn for a dark page (navy backdrop,
    /// light labels, teal edges). On a light page it is adapted like the Qt
    /// build did: the backdrop goes, nodes become light tints, labels and
    /// edges become dark with their hue kept, and the orange "current" node
    /// keeps its colour.
    #[test]
    fn a_dark_diagram_adapts_to_a_light_page() {
        let svg = include_str!("testdata/dsa-bfs.svg");
        for (paper, ink) in [([0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a]), ([0xfd, 0xf7, 0xee], [0x65, 0x44, 0x83]), ([0xd4, 0xe0, 0xfb], [0x3f, 0x5f, 0x90])] {
            let (out, report) = adapt_report(svg, paper, ink, false).unwrap();
            let page = paper.map(f64::from);
            assert_eq!(style_of(&out, "rect", 1, "fill"), "none", "backdrop kept on {paper:?}");
            let node = rgb(style_of(&out, "circle", 1, "fill")).unwrap();
            assert!(luminance(node) > 0.5, "node stayed dark: {node:?}");
            assert!((hue(node) - hue([0x15 as f64, 0x3d as f64, 0x4b as f64])).abs() < 25.0, "node hue lost: {node:?}");
            let edge = rgb(style_of(&out, "line", 1, "stroke")).unwrap();
            assert!(contrast(edge, page) >= 3.0, "edge {edge:?} on {paper:?}");
            assert!((hue(edge) - hue([0x73 as f64, 0xe3 as f64, 0xe0 as f64])).abs() < 25.0, "edge hue lost: {edge:?}");
            assert_eq!(style_of(&out, "circle", 3, "fill"), "#ffb66b", "accent node recoloured");
            for check in &report {
                assert!(check.contrast >= check.minimum, "{check:?}");
            }
            assert!(report.iter().filter(|c| c.what == "text").count() >= 8);
        }
        // A dark page keeps it dark: only the backdrop clears.
        let out = adapt(svg, [0x17, 0x12, 0x0e], [0xf4, 0xe8, 0xdb], false).unwrap();
        assert!(luminance(rgb(style_of(&out, "circle", 1, "fill")).unwrap()) < 0.3);
    }

    /// Light-on-navy nodes with pale edges and no backdrop (the A–D graph)
    /// count as drawn for dark too; an ordinary light diagram does not.
    #[test]
    fn dark_authorship_is_detected_from_ink_and_surfaces() {
        let graph = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 359 284"><line x1="80" y1="130" x2="150" y2="75" stroke="#a0bad8" stroke-width="2.8"/><line x1="81" y1="168" x2="149" y2="216" stroke="#a0bad8" stroke-width="2.8"/><circle cx="55" cy="150" r="32" fill="#153d4b" stroke="#73e3e0"/><text x="55" y="157" fill="#e9f3f9">A</text><circle cx="175" cy="55" r="32" fill="#153d4b" stroke="#73e3e0"/><text x="175" y="62" fill="#e9f3f9">B</text></svg>"##;
        let out = adapt(graph, [0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a], false).unwrap();
        assert!(luminance(rgb(style_of(&out, "circle", 1, "fill")).unwrap()) > 0.5, "{out}");
        let edge = rgb(style_of(&out, "line", 1, "stroke")).unwrap();
        assert!(contrast(edge, [251.0, 219.0, 181.0]) >= 3.0, "{edge:?}");
        let light = include_str!("testdata/ece-units.svg");
        let out = adapt(light, [0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a], false).unwrap();
        assert!(out.contains("fill:#1d4ed8"), "a light diagram was flipped");
    }

    /// Pale dividers (ECE's 2x2 figure) and other lines keep a minimum
    /// contrast on a light page instead of fading into it.
    #[test]
    fn lines_keep_a_minimum_contrast_on_light_pages() {
        let svg = include_str!("testdata/ece-units.svg");
        for (paper, ink) in [([0xfb, 0xdb, 0xb5], [0x6b, 0x47, 0x1a]), ([0xfd, 0xf7, 0xee], [0x65, 0x44, 0x83])] {
            let (_, report) = adapt_report(svg, paper, ink, false).unwrap();
            let dividers: Vec<_> = report.iter().filter(|c| c.what == "divider").collect();
            assert_eq!(dividers.len(), 2, "{report:?}");
            for check in report.iter().filter(|c| c.what != "text") {
                assert!(check.contrast >= check.minimum, "{check:?}");
            }
        }
    }

    #[test]
    fn card_borders_stay_quiet_and_backdrops_clear() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"><rect x="2" y="2" width="96" height="46" fill="#F8FAFC" stroke="#CBD5E1" stroke-width="2"/><rect x="6" y="6" width="40" height="38" fill="#FFFFFF" stroke="#E2E8F0" stroke-width="2"/><text x="10" y="20" fill="#0F172A">Label</text></svg>"##;
        let out = adapt(svg, [23, 18, 14], [244, 232, 219], false).unwrap();
        let rects: Vec<&str> = out.split("<rect").skip(1).collect();
        assert!(rects[0].contains("fill:none") && rects[0].contains("stroke:none"), "{out}");
        // The inner panel keeps its outline, so it becomes a card tone just
        // off the page rather than a white slab.
        let fill = rects[1].split("fill:").nth(1).unwrap().split(' ').next().unwrap();
        assert!(contrast(rgb(fill).unwrap(), [23.0, 18.0, 14.0]) < 1.5, "panel fill became {fill}");
        let stroke = rects[1].split("stroke:").nth(1).unwrap().split(' ').next().unwrap();
        assert!(luminance(rgb(stroke).unwrap()) < 0.15, "panel border became {stroke}");
    }

    #[test]
    fn neutral_paper_and_ink_follow_theme() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><style>.a{fill:#ffffff}</style><rect class="a" width="10" height="10"/><path d="M1 1L9 9" stroke="#000"/></svg>"##;
        let out = adapt(svg, [10, 10, 10], [240, 240, 240], false).unwrap();
        // The full-size white background clears to the note's surface.
        assert!(out.contains("fill:none !important"), "{out}");
        assert!(out.contains("stroke:#f0f0f0 !important"), "{out}");
    }
}
