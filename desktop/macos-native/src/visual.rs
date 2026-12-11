//! Fenced blocks Read draws as pictures, as the other Reze apps do: `svg`
//! as written, `mermaid` through the shared Mermaid renderer in the page's
//! colours, and `smd-chart`, `smd-tree` and `smd-diagram` through the
//! engine's own renderer (`smd_core::render_visual_block`, the code behind
//! `smd-engine visual-blocks-json`). SVGs are recoloured for the page with
//! the GTK app's `svg_theme`, as GTK and Windows do in their default Auto
//! mode. Step decks (`smd-steps`, `smd-step-grid`) are parsed by
//! `smd_document::parse_steps`.

/// What a fenced block's language asks Read to draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Svg,
    Mermaid,
    /// A chart, tree or diagram rendered by the engine.
    Engine,
    Steps,
}

/// The kind for a block's language (already through `fence_language`, so
/// `reze-chart` reads as `smd-chart`).
pub fn kind(language: &str) -> Option<Kind> {
    match language.to_ascii_lowercase().as_str() {
        "svg" => Some(Kind::Svg),
        "mermaid" => Some(Kind::Mermaid),
        "smd-chart" | "smd-tree" | "smd-diagram" => Some(Kind::Engine),
        "smd-steps" | "smd-step-grid" => Some(Kind::Steps),
        _ => None,
    }
}

/// The page a figure sits on: its paper and an ink with 4.5:1 contrast,
/// as GTK's `Skin::media_look`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Look {
    pub paper: [u8; 3],
    pub ink: [u8; 3],
    pub dark: bool,
}

impl Look {
    pub fn new(paper: [u8; 3], accent: [u8; 3], dark: bool) -> Self {
        Self { paper, ink: media_ink(paper, accent), dark }
    }

    /// GTK's `Look::mermaid`: greys stepped from the paper toward the text.
    fn mermaid(&self) -> smd_document::mermaid::Palette {
        let text = if self.dark { [255.0; 3] } else { [0.0; 3] };
        let mix = |amount: f64| {
            let c: Vec<u8> = (0..3)
                .map(|i| (f64::from(self.paper[i]) * (1.0 - amount) + text[i] * amount).round() as u8)
                .collect();
            format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
        };
        smd_document::mermaid::Palette {
            background: mix(0.0),
            foreground: mix(0.82),
            surface: mix(0.08),
            alternate: mix(0.16),
            accent: format!("#{:02x}{:02x}{:02x}", self.ink[0], self.ink[1], self.ink[2]),
        }
    }
}

/// GTK's `media_ink`: the accent, moved toward black or white until it
/// reads at 4.5:1 on the paper.
fn media_ink(paper: [u8; 3], accent: [u8; 3]) -> [u8; 3] {
    let to_rgb = |c: [u8; 3]| c.map(f64::from);
    let paper_rgb = to_rgb(paper);
    let contrast = crate::svg_theme::contrast;
    let target = if contrast([0.0; 3], paper_rgb) > contrast([255.0; 3], paper_rgb) { [0.0; 3] } else { [255.0; 3] };
    let mut ink = accent;
    let mut step = 1;
    while contrast(to_rgb(ink), paper_rgb) < 4.5 && step <= 20 {
        let t = f64::from(step) / 20.0;
        ink = [0, 1, 2].map(|i| (f64::from(accent[i]) * (1.0 - t) + target[i] * t).round() as u8);
        step += 1;
    }
    ink
}

/// An SVG recoloured for the page; the source as is when the themer
/// declines it (too large, unsupported stylesheet).
pub fn themed(svg: &str, look: &Look) -> String {
    crate::svg_theme::adapt(svg, look.paper, look.ink, false).unwrap_or_else(|| svg.to_owned())
}

/// The picture a fenced block draws, as SVG, or `None` when it does not
/// render (Read then shows the block as code, as the GTK app does).
pub fn svg(language: &str, source: &str, look: &Look) -> Option<String> {
    match kind(language)? {
        Kind::Svg => source.contains("<svg").then(|| themed(source, look)),
        Kind::Mermaid => smd_document::mermaid::render_with(source, &look.mermaid()),
        Kind::Engine => smd_core::render_visual_block(&language.to_ascii_lowercase(), source)
            .ok()
            .map(|svg| titled(svg, source))
            .map(|svg| themed(&svg, look)),
        Kind::Steps => None,
    }
}

/// A tree's or diagram's `title`, drawn above it as a chart draws its own
/// (17-point bold, centred); the engine keeps it only as a label.
fn titled(svg: String, source: &str) -> String {
    let Some(title) = serde_json::from_str::<serde_json::Value>(source)
        .ok()
        .and_then(|value| value.get("title")?.as_str().map(str::trim).filter(|title| !title.is_empty()).map(str::to_owned))
    else {
        return svg;
    };
    // Charts draw their title already.
    if svg.contains("font-weight=\"700\"") && svg.contains(&format!(">{}</text>", escape(&title))) {
        return svg;
    }
    let Some(view) = svg.split_once("viewBox=\"0 0 ").and_then(|(_, rest)| rest.split_once('"')).map(|(view, _)| view.to_owned()) else {
        return svg;
    };
    let mut numbers = view.split_whitespace().filter_map(|number| number.parse::<f64>().ok());
    let (Some(width), Some(height)) = (numbers.next(), numbers.next()) else { return svg };
    let top = 40.0;
    let inner = svg.replacen("<svg ", &format!("<svg x=\"0\" y=\"{top}\" width=\"{width}\" height=\"{height}\" "), 1);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {}"><text x="{}" y="26" text-anchor="middle" font-size="17" font-weight="700" fill="#1d1b20">{}</text>{inner}</svg>"##,
        height + top,
        width / 2.0,
        escape(&title)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A figure's size in the column, as GTK sizes SVG diagrams: landscape ones
/// fill the column, portrait ones stop at their own width, and none is
/// taller than `max_height`.
pub fn fit(natural: (f64, f64), width: f64, max_height: f64) -> (f64, f64) {
    let (w, h) = natural;
    if w <= 0.0 || h <= 0.0 || width <= 0.0 {
        return (w.max(0.0), h.max(0.0));
    }
    let wide = if h > w { w.min(width) } else { width };
    let mut size = (wide, h * wide / w);
    if size.1 > max_height {
        size = (size.0 * max_height / size.1, max_height);
    }
    size
}

/// `fit` for a block's figure: an SVG or Mermaid drawing never grows past
/// 1.25 times its own width at the reading size (a portrait one past its
/// own width), as GTK caps vector diagrams, so its labels never dwarf the
/// note's text; charts, trees and diagrams fill the width.
pub fn fit_block(language: &str, natural: (f64, f64), width: f64, max_height: f64) -> (f64, f64) {
    let room = match kind(language) {
        Some(Kind::Svg | Kind::Mermaid) if natural.0 > 0.0 => {
            #[cfg(target_os = "macos")]
            let scale = crate::style::body() / 18.0;
            // Off macOS (unit tests) the reading size is GTK's 18 pt.
            #[cfg(not(target_os = "macos"))]
            let scale = 1.0;
            let mut cap = (natural.0 * 1.25 * scale).max(100.0);
            if natural.0 < natural.1 {
                cap = cap.min(natural.0.max(100.0));
            }
            width.min(cap)
        }
        _ => width,
    };
    fit(natural, room, max_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: Look = Look { paper: [255, 255, 255], ink: [56, 106, 175], dark: false };

    fn dark() -> Look {
        Look::new([28, 22, 18], [242, 196, 146], true)
    }

    #[test]
    fn languages_map_to_kinds() {
        assert_eq!(kind("SVG"), Some(Kind::Svg));
        assert_eq!(kind("mermaid"), Some(Kind::Mermaid));
        for name in ["smd-chart", "smd-tree", "smd-diagram"] {
            assert_eq!(kind(name), Some(Kind::Engine));
        }
        assert_eq!(kind(&smd_document::fence_language("reze-steps")), Some(Kind::Steps));
        assert_eq!(kind("smd-step-grid"), Some(Kind::Steps));
        assert_eq!(kind("rust"), None);
    }

    #[test]
    fn engine_blocks_render_and_follow_the_page() {
        let chart = r#"{"title":"Modes","x":{"min":0,"max":6.28},"series":[{"name":"slow","expression":"sin(x)"}]}"#;
        let light = svg("smd-chart", chart, &LIGHT).expect("chart");
        assert!(light.contains("<svg") && light.contains("Modes"));
        let night = svg("smd-chart", chart, &dark()).expect("dark chart");
        assert_ne!(light, night, "the chart is recoloured for a dark page");
        let tree = r#"{"title":"Heap","values":["9","5","7","1"]}"#;
        assert!(svg("smd-tree", tree, &LIGHT).is_some_and(|svg| svg.contains("<svg")));
        assert!(svg("smd-chart", "not json", &LIGHT).is_none());
    }

    #[test]
    fn trees_and_diagrams_show_their_title() {
        let tree = svg("smd-tree", r#"{"title":"Max <heap>","values":["9","7"]}"#, &LIGHT).unwrap();
        assert!(tree.contains(">Max &lt;heap&gt;</text>"));
        let tree = resvg::usvg::Tree::from_str(&tree, &resvg::usvg::Options::default()).unwrap();
        assert!(tree.size().height() > 40.0);
        let untitled = svg("smd-tree", r#"{"values":["9","7"]}"#, &LIGHT).unwrap();
        assert!(!untitled.contains("font-size=\"17\""));
        let chart = svg("smd-chart", r#"{"title":"Modes","x":{"min":0,"max":6},"series":[{"expression":"x"}]}"#, &LIGHT).unwrap();
        assert_eq!(chart.matches(">Modes</text>").count(), 1);
    }

    #[test]
    fn mermaid_and_svg_fences_render() {
        assert!(svg("mermaid", "flowchart LR\nA[Start] --> B[Done]", &dark()).is_some_and(|svg| svg.contains("<svg")));
        let drawn = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="#ffffff"/><text x="5" y="30" fill="#000000">Hi</text></svg>"##;
        assert!(svg("svg", drawn, &LIGHT).is_some());
        assert!(svg("svg", "no picture here", &LIGHT).is_none());
    }

    #[test]
    fn dark_ink_is_readable() {
        let look = dark();
        assert!(crate::svg_theme::contrast(look.ink.map(f64::from), look.paper.map(f64::from)) >= 4.5);
    }

    #[test]
    fn figures_fill_landscape_and_cap_portrait() {
        assert_eq!(fit((400.0, 200.0), 800.0, 950.0), (800.0, 400.0));
        assert_eq!(fit((200.0, 400.0), 800.0, 950.0), (200.0, 400.0));
        assert_eq!(fit((300.0, 1200.0), 800.0, 600.0), (150.0, 600.0));
        assert_eq!(fit((1600.0, 1600.0), 800.0, 360.0), (360.0, 360.0));
    }

    /// The probe's fixture: every figure renders, both decks parse, and only
    /// the broken chart falls back to code.
    #[test]
    fn probe_fixture_renders() {
        let note = include_str!("../probe/diagrams.md");
        let mut drawn = Vec::new();
        for block in smd_document::rich_presentation(note) {
            let Some(kind) = (block.kind == smd_document::BlockKind::Code).then(|| kind(&block.language)).flatten() else { continue };
            let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            let ok = match kind {
                Kind::Steps => smd_document::parse_steps(&source).is_some(),
                _ => svg(&block.language, &source, &LIGHT).is_some(),
            };
            drawn.push((block.language.clone(), ok));
        }
        let names: Vec<_> = drawn.iter().map(|(name, ok)| format!("{name}:{ok}")).collect();
        assert_eq!(
            names,
            ["smd-chart:true", "smd-tree:true", "smd-diagram:true", "mermaid:true", "svg:true", "smd-steps:true", "smd-step-grid:true", "smd-chart:false"]
        );
    }
}
