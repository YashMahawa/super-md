//! Data for the native Android reader: the shared block model as JSON, and
//! maths and diagrams drawn to premultiplied RGBA pixels with resvg, so the
//! app needs no web engine. Platform-free so it is tested on the host; the
//! JNI wrappers live in `lib.rs`.
use resvg::{tiny_skia, usvg};
use smd_document::{rich_presentation_html, MathSnippet};
use std::sync::OnceLock;

/// One bitmap never exceeds this, whatever the zoom (16 MiB).
pub const MAX_BITMAP_BYTES: usize = 16 * 1024 * 1024;

/// Blocks of `source`, including the callout and table-header fields the
/// desktop JSON leaves out.
pub fn document_json(source: &str) -> String {
    // UTF-16 offset of a byte, for Java strings, by walking forward once.
    let (mut byte, mut unit) = (0usize, 0u32);
    let mut utf16 = |target: usize| {
        let target = target.min(source.len());
        if target < byte {
            (byte, unit) = (0, 0);
        }
        for (at, character) in source[byte..].char_indices() {
            if byte + at >= target {
                break;
            }
            unit += character.len_utf16() as u32;
        }
        // Land on a character boundary at or after `target`.
        let mut end = target;
        while end < source.len() && !source.is_char_boundary(end) {
            end += 1;
        }
        byte = end;
        unit
    };
    // Raw HTML in notes (a README's centred logo, links, `<details>`) reads
    // as on GTK: `align`, `details` and `imageSizes` ride along when set.
    let blocks: Vec<_> = rich_presentation_html(source)
        .iter()
        .map(|block| {
            let mut value = serde_json::to_value(block).unwrap_or_default();
            // Where the block starts in the note, so every mode can keep its
            // place on the same text (Read rows and Live/Source lines).
            value["source"] = block.source_start.map_or(serde_json::Value::Null, |start| utf16(start).into());
            value["callout"] = serde_json::json!(block.callout_start);
            value["calloutEnd"] = block.callout_end.into();
            if let Some(open) = block.callout_fold {
                value["calloutFold"] = (if open { "open" } else { "folded" }).into();
            }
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
            LiveStyle::Properties => ("properties", 0, 0),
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
    let elements: Vec<_> = live_elements(source).into_iter().filter_map(|(range, element)| {
        let (start, end) = (chars(range.start), chars(range.end));
        Some(match element {
            LiveElement::Formula(math) => json!([start, end, "formula", math.tex, math.display]),
            LiveElement::Image { target, title, display } => json!([start, end, "image", &*target, &*title, display]),
            LiveElement::Diagram { source, mermaid } => json!([start, end, "diagram", &*source, mermaid]),
            LiveElement::Table(_) => json!([start, end, "table"]),
            LiveElement::Steps(source) => json!([start, end, "steps", steps_json(&source)]),
        })
    }).collect();
    json!({ "spans": spans, "decorations": decorations, "elements": elements }).to_string()
}

fn steps_json(source: &str) -> serde_json::Value {
    use serde_json::{json, Value};
    let Some(deck) = smd_document::parse_steps(source) else { return Value::Null };
    let steps: Vec<_> = deck.steps.into_iter().map(|step| json!({
        "label": step.label,
        "body": step.body,
    })).collect();
    json!({ "title": deck.title, "intro": deck.intro, "steps": steps })
}

/// UTF-16 offset (Java) → character offset, clamped.
fn to_chars(text: &str, units: usize) -> usize {
    let mut count = 0;
    for (chars, character) in text.chars().enumerate() {
        if count >= units {
            return chars;
        }
        count += character.len_utf16();
    }
    text.chars().count()
}

/// Character offset → UTF-16 offset.
fn to_units(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

fn edit_value(text: &str, edit: smd_document::editing::Edit) -> serde_json::Value {
    let result: String = {
        let chars: Vec<char> = text.chars().collect();
        let mut out: String = chars[..edit.start].iter().collect();
        out.push_str(&edit.text);
        out
    };
    let after = result.clone() + &text.chars().skip(edit.end).collect::<String>();
    serde_json::json!({
        "start": to_units(text, edit.start),
        "end": to_units(text, edit.end),
        "text": edit.text,
        "select": [to_units(&after, edit.select.0), to_units(&after, edit.select.1)],
    })
}

/// The editing transforms of `smd_document::editing` for the Android
/// editors, as one JSON call: `{"op": …}` in, a JSON result out. Offsets in
/// and out are UTF-16 units, as Java strings count them.
pub fn edit_json(request: &str) -> String {
    use serde_json::{json, Value};
    use smd_document::editing as edit;
    let Ok(request) = serde_json::from_str::<Value>(request) else { return "null".into() };
    let text = |name: &str| request[name].as_str().unwrap_or_default().to_owned();
    let number = |name: &str| request[name].as_u64().unwrap_or(0) as usize;
    let character = |name: &str| request[name].as_str().and_then(|s| s.chars().next());
    let result = match request["op"].as_str().unwrap_or_default() {
        "enter" => {
            let line = text("line");
            match edit::enter(&line, to_chars(&line, number("caret"))) {
                edit::Enter::Insert(insert) => json!({ "insert": insert }),
                edit::Enter::Replace { len, with } => json!({ "replace": to_units(&line, len), "with": with }),
                edit::Enter::Default => Value::Null,
            }
        }
        "backspace" => {
            let line = text("line");
            let caret = to_chars(&line, number("caret"));
            edit::backspace_marker(&line, caret)
                .map_or(Value::Null, |count| json!(to_units(&line, caret) - to_units(&line, caret - count)))
        }
        "indent" => {
            let line = text("line");
            let (width, indent) = edit::shift_indent(&line, request["outdent"].as_bool().unwrap_or(false));
            json!({ "width": to_units(&line, width), "indent": indent })
        }
        "listed" => json!(!edit::line_prefix(&text("line")).marker.is_empty()),
        "toggle" => {
            let body = text("text");
            let change = edit::toggle_inline(&body, to_chars(&body, number("start")), to_chars(&body, number("end")), &text("marker"));
            edit_value(&body, change)
        }
        "link" => {
            let body = text("text");
            edit_value(&body, edit::make_link(&body, to_chars(&body, number("start")), to_chars(&body, number("end"))))
        }
        "heading" => json!(edit::set_heading(&text("line"), number("level"))),
        "task" => json!(edit::toggle_task(&text("line"))),
        "pair" => {
            let open = character("typed");
            let close = open.and_then(edit::pair);
            let pairs = open.is_some_and(|open| edit::should_pair(open, character("before"), character("after")));
            json!({ "close": close.map(String::from), "pairs": pairs,
                    "stepsOver": open.is_some_and(|open| edit::steps_over(open, character("after"))) })
        }
        // Auto-pairing as the desktop editors do it: what typing `typed`
        // between `before` and `after` replaces around the caret.
        "typePair" => {
            let (before, after) = (text("before"), text("after"));
            character("typed").and_then(|typed| edit::type_pair(typed, &before, &after)).map_or(Value::Null, |change| {
                let back: String = before.chars().rev().take(change.delete_before).collect();
                let forward: String = after.chars().take(change.delete_after).collect();
                json!({ "deleteBefore": back.encode_utf16().count(), "deleteAfter": forward.encode_utf16().count(),
                        "insert": change.insert, "caret": to_units(&change.insert, change.caret) })
            })
        }
        "backspacePair" => {
            let (before, after) = (text("before"), text("after"));
            edit::backspace_pair(&before, &after).map_or(Value::Null, |(back, forward)| {
                let back: String = before.chars().rev().take(back).collect();
                let forward: String = after.chars().take(forward).collect();
                json!([back.encode_utf16().count(), forward.encode_utf16().count()])
            })
        }
        "paste" => edit::paste_text(&text("clip"), &text("selection"), &text("before"), request["cards"].as_bool().unwrap_or(true))
            .map_or(Value::Null, Value::from),
        "inCode" => json!(edit::in_code(&text("before"))),
        "html" => json!(edit::html_to_markdown(&text("html"))),
        "youtube" => edit::youtube(&text("url")).map_or(Value::Null, |video| {
            json!({ "id": video.id, "start": video.start, "thumbnail": edit::youtube_thumbnail(&video.id),
                    "markdown": edit::youtube_markdown(&text("url"), &text("title")) })
        }),
        "youtubeThumbnail" => edit::youtube_thumbnail_id(&text("target")).map_or(Value::Null, Value::from),
        "isUrl" => json!(edit::is_url(text("text").trim())),
        "noteKey" => json!(edit::note_key(&text("name"))),
        "fuzzy" => {
            let query = text("query");
            let scores: Vec<Value> = request["candidates"].as_array().map(|list| {
                list.iter().map(|candidate| edit::fuzzy_score(&query, candidate.as_str().unwrap_or_default()).map_or(Value::Null, Value::from)).collect()
            }).unwrap_or_default();
            json!(scores)
        }
        "blockOffset" => {
            let body = text("text");
            edit::block_offset(&body, &text("id")).map_or(Value::Null, |at| json!(to_units(&body, at)))
        }
        "assetName" => json!(edit::asset_file_name(&text("stem"), &text("stamp"), &text("extension"))),
        "repairPaste" => json!(smd_document::repair::repair_pasted(&text("text"), &text("before"))),
        "steps" => steps_json(&text("text")),
        "diagramSvg" => {
            let kind = text("kind");
            if matches!(kind.as_str(), "svg" | "smd-tree" | "smd-diagram") {
                json!(crate::diagram::render_vector_block(&kind, &text("text")).ok())
            } else {
                Value::Null
            }
        }
        _ => Value::Null,
    };
    result.to_string()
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
            // Size by the engine's own measure (points), as Linux does: the
            // SVG's pt units become 4/3 as many CSS pixels in usvg, which set
            // Android's maths a third larger than the text around it.
            let tree = tree(&svg, false)?;
            let scale = px_per_pt * (image.width as f32) / tree.size().width().max(f32::EPSILON);
            let mut raster = draw(&tree, scale)?;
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

#[cfg(test)]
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
    fn live_properties_keep_the_yaml_source_range() {
        let source = "---\ntitle: Revision\ntags: [math]\n---\n\n# Body";
        let json: serde_json::Value = serde_json::from_str(&live_json(source)).unwrap();
        let properties = json["spans"].as_array().unwrap().iter().find(|span| span[2] == "properties").unwrap();
        let start = properties[0].as_u64().unwrap() as usize;
        let end = properties[1].as_u64().unwrap() as usize;
        assert_eq!(&source[start..end], "---\ntitle: Revision\ntags: [math]\n---");
    }

    #[test]
    fn step_decks_reach_android_read_and_live_with_shared_markdown() {
        let body = "# Deck\n\nIntro\n\n## First\n$z$ ![a](assets/a.gif)\n\n## Last\n```mermaid\ngraph TD\n```";
        let source = format!("😀\n\n\x60\x60\x60\x60smd-steps\n{body}\n\x60\x60\x60\x60\n");
        let live: serde_json::Value = serde_json::from_str(&live_json(&source)).unwrap();
        let deck = live["elements"].as_array().unwrap().iter().find(|item| item[2] == "steps").unwrap();
        assert_eq!(deck[0], 4);
        assert_eq!(deck[3], steps_json(body));
        assert_eq!(deck[3]["steps"][0]["body"], "$z$ ![a](assets/a.gif)");
        let legacy = r#"{"title":"Old","steps":[{"label":"A","image":"assets/a.png"},{"label":"B","description":"$x$"}]}"#;
        let edit: serde_json::Value = serde_json::from_str(&edit_json(&serde_json::json!({"op":"steps", "text":legacy}).to_string())).unwrap();
        assert_eq!(edit["steps"][0]["body"], "![A](<assets/a.png>)");
        assert_eq!(edit["steps"][1]["body"], "$x$");
        assert!(steps_json("missing step headings").is_null());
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
    fn formulas_are_sized_by_the_engines_points_like_linux() {
        // The SVG is in pt; usvg would read it 4/3 larger. Linux sizes a formula
        // by the engine's width times the scale, and so must Android.
        let snippets = [MathSnippet { tex: "x".into(), display: false }];
        let image = crate::reader_plan::formula_images_partial(&snippets).unwrap().pop().flatten().unwrap();
        let raster = formulas(&snippets, 2.0, "#000000").pop().flatten().unwrap();
        assert!((raster.width as f64 - image.width * 2.0).abs() <= 1.5, "{} vs {}", raster.width, image.width * 2.0);
    }

    #[test]
    fn huge_scales_stay_inside_the_bitmap_budget() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="2000"><rect width="2000" height="2000"/></svg>"#;
        let raster = rasterize(svg, 50.0, false).unwrap();
        assert!(raster.pixels.len() <= MAX_BITMAP_BYTES);
    }

    #[test]
    fn edits_count_java_units() {
        // "😀" is two UTF-16 units: the toggle's offsets must count them so.
        let out: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"toggle","text":"😀 word","start":4,"end":4,"marker":"**"}"#)).unwrap();
        assert_eq!(out["start"], 3);
        assert_eq!(out["end"], 7);
        assert_eq!(out["text"], "**word**");
        assert_eq!(out["select"], serde_json::json!([6, 6]));
        let enter: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"enter","line":"- [x] done","caret":10}"#)).unwrap();
        assert_eq!(enter["insert"], "\n- [ ] ");
        let paste: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"paste","clip":"https://example.com/a","selection":"site","before":"","cards":true}"#)).unwrap();
        assert_eq!(paste, "[site](https://example.com/a)");
        let video: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"youtube","url":"https://youtu.be/dQw4w9WgXcQ?t=42","title":""}"#)).unwrap();
        assert_eq!(video["id"], "dQw4w9WgXcQ");
        assert_eq!(video["start"], 42);
        // Auto-pairing: the second `*` after "😀 *" makes `**|**`.
        let bold: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"typePair","typed":"*","before":"😀 *","after":""}"#)).unwrap();
        assert_eq!(bold, serde_json::json!({ "deleteBefore": 0, "deleteAfter": 0, "insert": "***", "caret": 1 }));
        let step: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"typePair","typed":"$","before":"$x","after":"$"}"#)).unwrap();
        assert_eq!(step["deleteAfter"], 1);
        let back: serde_json::Value = serde_json::from_str(&edit_json(r#"{"op":"backspacePair","before":"😀 $$","after":"$$"}"#)).unwrap();
        assert_eq!(back, serde_json::json!([1, 1]));
        assert_eq!(edit_json(r#"{"op":"typePair","typed":"*","before":"a","after":""}"#), "null");
    }

    #[test]
    fn blocks_carry_raw_html_alignment_details_and_sizes() {
        let note = "<p align=\"center\"><a href=\"https://x.org\"><img src=\"logo.png\" width=\"120\"></a></p>\n\n<details><summary>More</summary>\n\nBody x<sup>2</sup>\n\n</details>\n";
        let json: serde_json::Value = serde_json::from_str(&document_json(note)).unwrap();
        assert_eq!(json[0]["align"], "center");
        assert_eq!(json[0]["imageSizes"][0]["width"], 120);
        assert_eq!(json[0]["runs"][0]["link"], "https://x.org");
        assert_eq!(json[1]["details"]["open"], false);
        assert_eq!(json[1]["details"]["body"], 1);
        let sup = json[2]["runs"].as_array().unwrap().iter().find(|run| run["text"] == "2").unwrap();
        assert_eq!(sup["marks"], smd_document::SUP);
        // Plain Markdown is unchanged: none of the new fields appear.
        let plain = document_json("# Head\n\nText\n");
        assert!(!plain.contains("align") && !plain.contains("details") && !plain.contains("imageSizes"), "{plain}");
    }

    #[test]
    fn blocks_know_their_utf16_source_offset() {
        let json: serde_json::Value = serde_json::from_str(&document_json("😀 a\n\n# Head\n")).unwrap();
        assert_eq!(json[0]["source"], 0);
        assert_eq!(json[1]["source"], 8);
    }

    #[test]
    fn packing_keeps_failed_pictures_as_empty_slots() {
        let packed = Raster::pack(&[None, Some(Raster { width: 1, height: 1, baseline: 1.0, pixels: vec![9; 4] })]);
        assert_eq!(packed.len(), 12 + 12 + 4);
    }
}
