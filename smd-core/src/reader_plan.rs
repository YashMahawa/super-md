//! Source ranges for native document surfaces. Hosts use UTF-16 for selections.
use anyhow::{bail, Result};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use serde::Serialize;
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
                let Some((start, heading)) = active.take() else { continue };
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
pub struct FormulaImage {
    width: f64,
    height: f64,
    svg: String,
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
        let key = (formula.to_string(), display);
        let image = if let Some(index) = seen.get(&key) {
            *index
        } else {
            let index = expressions.len();
            let math = mitex::convert_math(&formula, None)
                .map_err(|error| anyhow::anyhow!("LaTeX conversion failed: {error}"))?;
            let expression = format!("${}{}{}$", if display { " " } else { "" },
                crate::compatible_math(&math), if display { " " } else { "" });
            expressions.push(format!("#eval({}, scope: smd-math-scope)",
                serde_json::to_string(&expression)?));
            seen.insert(key, index);
            index
        };
        let token = format!("{prefix}{}End", spans.len());
        markdown.push_str(&source[end..range.start]);
        if display { markdown.push_str("\n\n"); }
        markdown.push_str(&token);
        if display { markdown.push_str("\n\n"); }
        let original = &source[range.clone()];
        let start_utf16 = end_utf16 + source[end..range.start].encode_utf16().count();
        end_utf16 = start_utf16 + original.encode_utf16().count();
        spans.push(FormulaSpan { start: start_utf16, end: end_utf16, token, original: original.to_owned(), image, display });
        end = range.end;
    }
    if expressions.is_empty() {
        bail!("No typesettable LaTeX found");
    }
    markdown.push_str(&source[end..]);
    let document = format!(
        "#import \"/mitex/standard.typ\": scope as mitex-scope\n#let smd-math-scope = mitex-scope + (sect: sym.inter,)\n#set page(width: auto, height: auto, margin: 0pt)\n#set text(size: 18pt)\n{}",
        expressions.join("\n#pagebreak()\n"),
    );
    let images: Vec<_> = crate::typesetter::math_svg_pages(document)?.into_iter()
        .map(|(width, height, svg)| FormulaImage { width, height, svg }).collect();
    if images.len() != expressions.len()
        || images.iter().map(|image| image.svg.len()).sum::<usize>() > 10_000_000
    {
        bail!("Native formula image output exceeds the preview budget");
    }
    Ok(FormulaDocument { markdown, spans, images })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_keep_complete_nested_blocks_and_utf16_prefixes() {
        let source = "# 🎧 Notes\r\n\r\n- first\r\n  - nested\r\n\r\nAfter **the list**.";
        let blocks = reader_blocks(source).unwrap();
        let utf16: Vec<u16> = source.encode_utf16().collect();
        let slices: Vec<String> = blocks
            .iter()
            .map(|b| String::from_utf16(&utf16[b.start..b.end]).unwrap())
            .collect();
        assert_eq!(slices, ["# 🎧 Notes", "- first\r\n  - nested", "After **the list**."]);
        assert_eq!(blocks[0].heading, 1);
    }
}
