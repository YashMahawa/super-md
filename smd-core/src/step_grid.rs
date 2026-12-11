use anyhow::{bail, Result};
use serde::Deserialize;
use std::collections::HashMap;
use crate::{string, text};

#[derive(Deserialize)]
struct Deck { title: String, steps: Vec<Step> }
#[derive(Deserialize)]
struct Step { label: String, image: Option<String>, description: Option<String>, markdown: Option<String>, diagram: Option<serde_json::Value>, chart: Option<serde_json::Value> }

pub fn render(source: &str, assets: &HashMap<String, Vec<u8>>) -> Result<String> {
    if source.len() > 480_000 { bail!("Step cards exceed the export size limit"); }
    if !source.trim_start().starts_with('{') {
        return render_markdown(source, assets);
    }
    let deck: Deck = serde_json::from_str(source)?;
    if deck.title.trim().is_empty() || deck.title.len() > 480 || !(2..=40).contains(&deck.steps.len()) { bail!("Invalid step cards title or number of steps"); }
    let wide = deck.steps.iter().filter_map(|s| s.image.as_ref()).filter_map(|name| assets.get(name)).any(|bytes| {
        if let Ok(svg) = std::str::from_utf8(bytes) { if let Ok(doc) = roxmltree::Document::parse(&svg[svg.find("<svg").unwrap_or(0)..]) {
            let view: Vec<f64> = doc.root_element().attribute("viewBox").unwrap_or("").split(|c: char| c.is_whitespace() || c == ',').filter_map(|v| v.parse().ok()).collect();
            if view.len()==4 && view[3]>0. { return view[2]/view[3]>1.8; }
        }}
        imagesize::blob_size(bytes).is_ok_and(|size| size.width as f64 / size.height.max(1) as f64 > 1.8)
    });
    let count = if wide || deck.steps.iter().any(|s| s.markdown.is_some()) { 1 } else if deck.steps.len() > 3 { 2 } else { deck.steps.len() };
    let columns = "1fr,".repeat(count);
    let mut out = format!("\n#block(above: .7em, below: 4pt, sticky: true)[#strong[{}]]\n", text(&deck.title));
    for row in deck.steps.chunks(count) {
        // Each row can move intact to the next page. The deck itself can span
        // pages, and its final partial row retains the same diagram scale.
        out.push_str(&format!("#block(width: 100%, breakable: false, above: 3pt, below: 7pt)[#grid(columns: ({columns}), column-gutter: 6pt, align: top,\n"));
        for step in row {
            if step.label.trim().is_empty() || step.label.len() > 400 || step.description.as_ref().is_some_and(|s| s.len() > 6000) { bail!("Invalid step card label or description"); }
            if step.image.is_none() && step.description.is_none() && step.markdown.is_none() && step.diagram.is_none() && step.chart.is_none() { bail!("Step card has no image or description"); }
            out.push_str(&format!("[#set text(size: .94em)\n#set par(spacing: 3pt, leading: .28em)\n#block(below: 3pt)[#strong[{}]]\n", text(&step.label)));
            if step.markdown.is_some() && step.image.is_some() { out.push_str("#grid(columns: (1fr, 1fr), gutter: 10pt, ["); }
            if let Some(image) = &step.image {
                crate::validate_asset_path(image)?;
                if crate::is_font_asset(image) || !assets.contains_key(image) { bail!("Image unavailable for PDF step: {image}"); }
                out.push_str(&format!("#smd-step-image({})\n", string(image)));
            }
            if let Some(chart) = &step.chart {
                // A static snapshot, sliders at their starting values.
                let svg = crate::diagram::validate_svg(&crate::chart::render_svg(&chart.to_string())?)?;
                out.push_str(&format!("#smd-image(bytes({}), format: \"svg\")\n", string(&svg)));
            }
            if let Some(diagram) = &step.diagram {
                let kind = if diagram.get("values").is_some() { "smd-tree" } else { "smd-diagram" };
                let svg = crate::diagram::render_vector_block(kind, &diagram.to_string())?;
                out.push_str(&format!("#smd-image(bytes({}), format: \"svg\")\n", string(&svg)));
            }
            if let Some(markdown) = &step.markdown {
                if markdown.len() > 100_000 { bail!("Step Markdown exceeds the export size limit"); }
                if step.image.is_some() { out.push_str("], ["); }
                out.push_str(&crate::render_fragment(markdown, assets)?);
                if step.image.is_some() { out.push_str("])"); }
            }
            // Descriptions are Markdown too ($maths$, **emphasis**), as on screen.
            if let Some(description) = &step.description { out.push_str(&format!("\n{}\n", crate::render_fragment(description, assets)?)); }
            out.push_str("],\n");
        }
        out.push_str(")]\n");
    }
    out.push('\n');
    Ok(out)
}

/// A Markdown deck: every step in turn, full width, each labelled with its
/// number, so nothing that slides on screen is lost on paper.
fn render_markdown(source: &str, assets: &HashMap<String, Vec<u8>>) -> Result<String> {
    let Some(deck) = smd_document::parse_steps(source) else { bail!("Invalid step cards: start each step with a \"## Label\" line") };
    let count = deck.steps.len();
    let mut out = String::from("\n");
    if !deck.title.is_empty() {
        out.push_str(&format!("#block(above: .8em, below: 5pt, sticky: true)[#strong[{}]]\n", text(&deck.title)));
    }
    if !deck.intro.is_empty() {
        out.push_str(&format!("#block(below: 6pt)[{}]\n", crate::render_fragment(&deck.intro, assets)?));
    }
    for (index, step) in deck.steps.iter().enumerate() {
        if step.body.len() > 100_000 { bail!("Step Markdown exceeds the export size limit"); }
        let label = text(&format!("Step {} of {count} · {}", index + 1, deck.label(index)));
        out.push_str(&format!(
            "#block(width: 100%, breakable: true, above: 6pt, below: 8pt, inset: (left: 10pt, y: 2pt), stroke: (left: 1.5pt + luma(190)))[#block(below: 5pt, sticky: true)[#text(size: .92em)[#strong[{label}]]]\n{}\n]\n",
            crate::render_fragment(&step.body, assets)?
        ));
    }
    out.push('\n');
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{export, image_sources, source, PdfOptions};
    /// A note whose step decks nest `depth` levels deep, each fence one
    /// backtick longer than the deck inside it.
    fn nested_decks(depth: usize) -> String {
        let mut inner = String::from("## Leaf\n\nDone ![leaf](leaf.svg)\n");
        for level in 0..depth {
            let fence = "`".repeat(level + 3);
            inner = format!("## Step {level}\n\nText\n\n{fence}smd-steps\n{inner}{fence}\n");
        }
        let fence = "`".repeat(depth + 3);
        format!("Intro\n\n{fence}smd-steps\n{inner}{fence}\n")
    }

    fn small_stack<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new().stack_size(512 * 1024).spawn(run).unwrap().join().expect("must not overflow the stack")
    }

    fn fixture(count: usize) -> (String, HashMap<String, Vec<u8>>) {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="210"><rect x="4" y="4" width="312" height="142" rx="8" fill="#e8f0ff"/><path d="M25 115L125 45L290 100" stroke="#2463b3" stroke-width="4" fill="none"/></svg>"##.to_vec();
        let steps: Vec<_> = (1..=count).map(|i| serde_json::json!({"label":format!("FRAME-{i:02}"),"image":"frame.svg","description":format!("CAPTION-{i:02}")})).collect();
        (format!("# Before\n\n```smd-steps\n{}\n```\n\nEND-SEQUENCE",serde_json::json!({"title":"All stages", "steps":steps})), HashMap::from([("frame.svg".into(),svg)]))
    }
    #[test]
    fn discovers_hidden_frames_and_preserves_code_examples() {
        let (md, _) = fixture(7);
        assert_eq!(image_sources(&md), vec!["frame.svg";7]);
        assert!(image_sources(&format!("````text\n{md}\n````")).is_empty());
    }
    #[test]
    fn rows_have_at_most_three_cells_and_no_interactive_chrome() {
        for n in [2,3,4,5,7,40] {
            let (md, assets) = fixture(n);
            let out = source(&md,&PdfOptions::default(),&assets).unwrap();
            assert_eq!(out.matches("#grid(columns:").count(), n.div_ceil(if n>3 {2} else {n}));
            assert!(out.contains(&format!("columns: ({})","1fr,".repeat(if n>3 {2} else {n}))));
            assert_eq!(out.matches("#smd-step-image(\"frame.svg\")").count(),n);
            assert!(!out.contains("raw(\"{\\\""));
        }
    }
    #[test]
    fn forty_frames_paginate_without_losing_labels_or_captions() {
        let (md, assets) = fixture(40);
        let bytes = export(&md,&PdfOptions::default(),&assets).unwrap();
        let path = std::env::temp_dir().join(format!("supermd-step-grid-{}.pdf",std::process::id()));
        std::fs::write(&path,bytes).unwrap();
        if let Ok(output) = std::process::Command::new("pdftotext").args([path.to_str().unwrap(),"-"]).output() {
            assert!(output.status.success());
            let text=String::from_utf8_lossy(&output.stdout);
            for i in 1..=40 { assert!(text.contains(&format!("FRAME-{i:02}"))); assert!(text.contains(&format!("CAPTION-{i:02}"))); }
            assert!(text.contains("END-SEQUENCE"));
        }
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn matplotlib_doctype_keeps_wide_figures_full_width() {
        let (md,mut assets)=fixture(5);
        assets.insert("frame.svg".into(),br##"<?xml version="1.0"?><!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 720 260"><path d="M1 1L700 240" stroke="black"/></svg>"##.to_vec());
        let rendered=source(&md,&PdfOptions::default(),&assets).unwrap();
        assert_eq!(rendered.matches("#grid(columns: (1fr,)").count(),5);
        assert!(export(&md,&PdfOptions::default(),&assets).unwrap().starts_with(b"%PDF-"));
    }
    #[test]
    fn rich_steps_typeset_math_and_markdown_beside_the_image() {
        let (_, assets)=fixture(2);
        let md=format!("```smd-step-grid\n{}\n```",serde_json::json!({"title":"Calculation","steps":[{"label":"Mean","image":"frame.svg","markdown":"**Mean**\n\n$x=3$\n\n- One\n- Two"},{"label":"Result","markdown":"The result is **three**."}]}));
        let generated=source(&md,&PdfOptions::default(),&assets).unwrap();
        assert!(generated.contains("#strong["));
        assert!(generated.contains("#grid(columns: (1fr, 1fr)"));
        assert!(export(&md,&PdfOptions::default(),&assets).unwrap().starts_with(b"%PDF-"));
    }
    #[test]
    fn markdown_decks_stack_every_labelled_step() {
        let (_, assets) = fixture(2);
        let md = "Before\n\n````smd-steps\n# Sorting\n\nIntro text.\n\n## Pick pivot\n\n![p](frame.svg)\n\nPivot $p = 3$.\n\n## Partition\n\n```python\nx = 1\n```\n\n## Done\n\n- sorted\n````\n\nEND";
        let generated = source(md, &PdfOptions::default(), &assets).unwrap();
        for label in ["Step 1 of 3 · Pick pivot", "Step 2 of 3 · Partition", "Step 3 of 3 · Done"] {
            assert!(generated.contains(label), "{label}");
        }
        assert!(generated.contains("Sorting"));
        assert!(generated.contains("Intro text."));
        assert_eq!(image_sources(md), vec!["frame.svg"]);
        let bytes = export(md, &PdfOptions::default(), &assets).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }
    #[test]
    fn missing_frames_or_unprepared_diagrams_fail_visibly() {
        let (md, _) = fixture(3);
        assert!(source(&md,&PdfOptions::default(),&HashMap::new()).unwrap_err().to_string().contains("Image unavailable"));
        assert!(render(r#"{"title":"X","steps":[{"label":"A","diagram":{}},{"label":"B","description":"Text"}]}"#,&HashMap::new()).is_err());
        assert!(render(r#"{"title":"X","steps":[{"label":"A","chart":{}},{"label":"B","description":"Text"}]}"#,&HashMap::new()).is_err());
        let charted = render(r#"{"title":"X","steps":[{"label":"A","chart":{"series":[{"expression":"x^2"}]}},{"label":"B","description":"Text"}]}"#,&HashMap::new()).unwrap();
        assert!(charted.contains("format: \"svg\""));
    }

    #[test]
    fn deeply_nested_decks_fail_cleanly_instead_of_overflowing() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#.to_vec();
        let assets = HashMap::from([("leaf.svg".to_string(), svg)]);
        let shallow = nested_decks(3);
        let ok_assets = assets.clone();
        small_stack(move || assert!(source(&shallow, &PdfOptions::default(), &ok_assets).is_ok()));
        for depth in [crate::MAX_STEP_NESTING_DEPTH + 1, 200] {
            let md = nested_decks(depth);
            let assets = assets.clone();
            let err = small_stack(move || source(&md, &PdfOptions::default(), &assets).unwrap_err().to_string());
            assert!(err.contains("Step cards nest deeper"), "{err}");
        }
        // A failed export leaves the depth counter balanced for the next one.
        let again = nested_decks(3);
        small_stack(move || {
            let _ = source(&nested_decks(40), &PdfOptions::default(), &assets);
            assert!(source(&again, &PdfOptions::default(), &assets).is_ok());
        });
    }

    #[test]
    fn image_discovery_stops_at_the_nesting_limit() {
        let shallow = nested_decks(2);
        assert_eq!(small_stack(move || image_sources(&shallow)), vec!["leaf.svg"]);
        let deep = nested_decks(300);
        assert!(small_stack(move || image_sources(&deep)).is_empty());
        let deep = nested_decks(300);
        assert!(small_stack(move || smd_document::step_images(&deep)).is_empty());
    }
}
