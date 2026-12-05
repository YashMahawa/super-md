//! Source ranges for native document surfaces. Hosts use UTF-16 for selections.
use anyhow::{bail, Result};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use serde::Serialize;
use smd_document::{FormulaImage, MathSnippet};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Debug, Serialize)]
pub struct ReaderBlock {
    start: usize,
    end: usize,
    heading: u8,
}

pub fn reader_blocks(source: &str) -> Result<Vec<ReaderBlock>> {
    if source.len() > 1_048_576 {
        bail!("Native document layout exceeds 1 MiB");
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH;
    let mut blocks = Vec::new();
    let mut active = None;
    let mut depth = 0;
    let mut previous_end = 0;
    let mut previous_end_utf16 = 0;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        let (start, end, heading) = match event {
            Event::Start(tag) => {
                if depth == 0 {
                    let heading = match tag {
                        Tag::Heading { level, .. } => match level {
                            HeadingLevel::H1 => 1,
                            HeadingLevel::H2 => 2,
                            HeadingLevel::H3 => 3,
                            HeadingLevel::H4 => 4,
                            HeadingLevel::H5 => 5,
                            HeadingLevel::H6 => 6,
                        },
                        _ => 0,
                    };
                    active = Some((range.start, heading));
                }
                depth += 1;
                continue;
            }
            Event::End(_) => {
                depth -= 1;
                if depth != 0 {
                    continue;
                }
                let Some((start, heading)) = active.take() else {
                    continue;
                };
                (start, range.end, heading)
            }
            Event::Rule if depth == 0 => (range.start, range.end, 0),
            Event::DisplayMath(_) if depth == 0 => (range.start, range.end, 0),
            _ => continue,
        };
        if start < previous_end || end <= start {
            continue;
        }
        let start_utf16 = previous_end_utf16 + source[previous_end..start].encode_utf16().count();
        let text = &source[start..end];
        let trimmed = text.trim_end_matches(['\r', '\n']);
        let end_utf16 = start_utf16 + trimmed.encode_utf16().count();
        if end_utf16 > start_utf16 {
            blocks.push(ReaderBlock {
                start: start_utf16,
                end: end_utf16,
                heading,
            });
        }
        if blocks.len() > 10_000 {
            bail!("Native document layout exceeds 10,000 blocks");
        }
        previous_end = end;
        previous_end_utf16 = end_utf16 + (text.len() - trimmed.len());
    }
    Ok(blocks)
}

#[derive(Serialize)]
pub struct FormulaSpan {
    start: usize,
    end: usize,
    token: String,
    original: String,
    image: usize,
    display: bool,
}

#[derive(Serialize)]
pub struct FormulaDocument {
    markdown: String,
    spans: Vec<FormulaSpan>,
    images: Vec<FormulaImage>,
}

pub fn reader_formulas(source: &str) -> Result<FormulaDocument> {
    if source.len() > 524_288 {
        bail!("Native formula source exceeds 512 KiB");
    }
    let mut hash = DefaultHasher::new();
    source.hash(&mut hash);
    let mut prefix = format!("SMDNativeFormula{:x}At", hash.finish());
    while source.contains(&prefix) {
        prefix.insert(0, 'X');
    }
    let mut markdown = String::new();
    let mut spans = Vec::new();
    let mut expressions = Vec::new();
    let mut seen = HashMap::new();
    let mut end = 0;
    let mut end_utf16 = 0;
    let options = Options::ENABLE_MATH | Options::ENABLE_STRIKETHROUGH;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        let (formula, display) = match event {
            Event::InlineMath(formula) => (formula, false),
            Event::DisplayMath(formula) => (formula, true),
            _ => continue,
        };
        if spans.len() >= 500 || formula.len() > 8_192 {
            bail!("Native formula complexity exceeds the preview budget");
        }
        let key = MathSnippet {
            tex: formula.to_string(),
            display,
        };
        let image = if let Some(index) = seen.get(&key) {
            *index
        } else {
            let index = expressions.len();
            expressions.push(key.clone());
            seen.insert(key, index);
            index
        };
        let token = format!("{prefix}{}End", spans.len());
        markdown.push_str(&source[end..range.start]);
        if display {
            markdown.push_str("\n\n");
        }
        markdown.push_str(&token);
        if display {
            markdown.push_str("\n\n");
        }
        let original = &source[range.clone()];
        let start_utf16 = end_utf16 + source[end..range.start].encode_utf16().count();
        end_utf16 = start_utf16 + original.encode_utf16().count();
        spans.push(FormulaSpan {
            start: start_utf16,
            end: end_utf16,
            token,
            original: original.to_owned(),
            image,
            display,
        });
        end = range.end;
    }
    if expressions.is_empty() {
        bail!("No typesettable LaTeX found");
    }
    markdown.push_str(&source[end..]);
    let images = formula_images(&expressions)?;
    Ok(FormulaDocument {
        markdown,
        spans,
        images,
    })
}

pub fn formula_images(snippets: &[MathSnippet]) -> Result<Vec<FormulaImage>> {
    if snippets.is_empty()
        || snippets.len() > 500
        || snippets.iter().any(|part| part.tex.len() > 8_192)
    {
        bail!("Native formula complexity exceeds the preview budget");
    }
    let expressions = snippets
        .iter()
        .map(|part| {
            let tex = crate::math_compatibility::operator_spacing(&crate::math_compatibility::spaced_cases(&crate::math_compatibility::centred_asterisks(&crate::math_compatibility::ordinary_bars(&crate::math_compatibility::script_primes(&crate::math_compatibility::grouped_commas(&crate::math_compatibility::text_edge_spaces(&part.tex))))))).into_owned();
            let math = mitex::convert_math(&tex, None)
                .map_err(|error| anyhow::anyhow!("LaTeX conversion failed: {error}"))?;
            let gap = if part.display { " " } else { "" };
            let expression = format!("${gap}{}{gap}$", crate::compatible_math(&math));
            let marker = if part.display {
                ""
            } else {
                crate::typesetter::FORMULA_BASELINE_MARKER
            };
            Ok(format!(
                "{marker}#eval({}, scope: smd-math-scope)",
                serde_json::to_string(&expression)?
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let document = format!(
        "#import \"/mitex/standard.typ\": scope as mitex-scope\n#let smd-math-scope = mitex-scope + (sect: sym.inter,)\n#set page(width: auto, height: auto, margin: (x: 0.5pt, y: 1pt), fill: none)\n#set text(font: (\"New Computer Modern\", \"Libertinus Serif\"), size: 18pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n#show math.equation.where(block: false): set text(top-edge: \"bounds\", bottom-edge: \"bounds\")\n{}",
        expressions.join("\n#pagebreak()\n"),
    );
    let images = crate::typesetter::math_svg_pages(document)?;
    if images.len() != expressions.len()
        || images.iter().map(|image| image.svg.len()).sum::<usize>() > 10_000_000
    {
        bail!("Native formula image output exceeds the preview budget");
    }
    Ok(images)
}

pub fn formula_images_partial(snippets: &[MathSnippet]) -> Result<Vec<Option<FormulaImage>>> {
    if snippets.is_empty() || snippets.len() > 128 {
        bail!("Partial formula batch must contain between 1 and 128 formulas");
    }
    fn render(
        snippets: &[MathSnippet],
        output: &mut Vec<Option<FormulaImage>>,
        remaining_svg: &mut usize,
    ) {
        match formula_images(snippets) {
            Ok(images) => {
                output.extend(images.into_iter().map(|image| {
                    let remaining = remaining_svg.checked_sub(image.svg.len())?;
                    *remaining_svg = remaining;
                    Some(image)
                }));
            }
            Err(_) if snippets.len() == 1 => output.push(None),
            Err(_) => {
                let (left, right) = snippets.split_at(snippets.len() / 2);
                render(left, output, remaining_svg);
                render(right, output, remaining_svg);
            }
        }
    }
    let mut output = Vec::with_capacity(snippets.len());
    let mut remaining_svg = 10_000_000;
    render(snippets, &mut output, &mut remaining_svg);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsupported_formula_does_not_suppress_valid_neighbors() {
        let snippets = ["f(t)", r"\notARealSmdCommandXYZ", r"\frac{a}{b}"].map(|tex| MathSnippet {
            tex: tex.into(),
            display: false,
        });
        let images = formula_images_partial(&snippets).unwrap();
        assert!(images[0].is_some());
        assert!(images[1].is_none());
        assert!(images[2].is_some());
    }

    #[test]
    fn ranges_keep_complete_nested_blocks_and_utf16_prefixes() {
        let source = "# 🎧 Notes\r\n\r\n- first\r\n  - nested\r\n\r\nAfter **the list**.";
        let blocks = reader_blocks(source).unwrap();
        let utf16: Vec<u16> = source.encode_utf16().collect();
        let slices: Vec<String> = blocks
            .iter()
            .map(|b| String::from_utf16(&utf16[b.start..b.end]).unwrap())
            .collect();
        assert_eq!(
            slices,
            ["# 🎧 Notes", "- first\r\n  - nested", "After **the list**."]
        );
        assert_eq!(blocks[0].heading, 1);
    }

    #[test]
    fn formula_images_have_visible_glyphs_and_a_transparent_background() {
        let batch = [
            MathSnippet {
                tex: "x".into(),
                display: false,
            },
            MathSnippet {
                tex: "\\frac{a}{b}".into(),
                display: false,
            },
            MathSnippet {
                tex: "\\frac{1 + \\frac{a}{b}}{1 + \\frac{c}{d}}".into(),
                display: false,
            },
        ];
        let rendered = formula_images(&batch).unwrap();
        assert_eq!(rendered.len(), 3);
        assert!(rendered[0].height > 0. && rendered[0].width > 0.);
        assert!(
            rendered[2].height > 30.,
            "the nested fraction needs its full ascent and descent"
        );
        let descents: Vec<_> = rendered
            .iter()
            .map(|image| {
                let baseline = image.baseline.expect("inline math has a text baseline");
                assert!(baseline > 0.0 && baseline < image.height);
                image.height - baseline
            })
            .collect();
        assert!(descents[1] > descents[0] + 2.0);
        assert!(descents[2] > descents[1] + 3.0);
        assert!(rendered
            .iter()
            .all(|image| image.svg.contains("#000000") && !image.svg.contains("fill=\"#ffffff\"")));
    }
}
