use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveStyle {
    Marker,
    Heading(u8),
    Bold,
    Italic,
    Strike,
    Code,
    Math,
    MathCommand,
    Link,
    Quote,
    CalloutTitle,
    CalloutTop,
    CalloutBottom,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LiveSpan {
    pub bytes: Range<usize>,
    pub style: LiveStyle,
}

pub enum LiveDecoration {
    Rule(Range<usize>),
    HeadingRule(Range<usize>),
    Callout(Range<usize>, String),
}

impl LiveDecoration {
    pub fn range(&self) -> &Range<usize> {
        match self {
            Self::Rule(range) | Self::HeadingRule(range) | Self::Callout(range, _) => range,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum LiveElement {
    Formula(crate::MathSnippet),
    Table(Arc<[crate::Block]>),
    Diagram {
        source: Arc<str>,
        mermaid: bool,
    },
    Image {
        target: Arc<str>,
        title: Arc<str>,
        display: bool,
    },
}

impl LiveElement {
    pub fn display(&self) -> bool {
        match self {
            Self::Formula(formula) => formula.display,
            Self::Diagram { .. } | Self::Table(_) => true,
            Self::Image { display, .. } => *display,
        }
    }
}

/// Positions use Unicode character offsets in the untouched Markdown.
pub fn live_elements(source: &str) -> Vec<(Range<i32>, LiveElement)> {
    let mut events = Parser::new_ext(source, crate::markdown_options()).into_offset_iter();
    let mut elements = Vec::new();
    let mut previous = 0;
    let mut previous_end = 0;
    let mut offset = 0;
    while let Some((event, range)) = events.next() {
        if range.start < previous_end {
            continue;
        }
        let display = matches!(event, Event::DisplayMath(_));
        let element = match event {
            Event::InlineMath(tex) | Event::DisplayMath(tex) if tex.len() <= 8192 => {
                LiveElement::Formula(crate::MathSnippet {
                    tex: tex.into_string(),
                    display,
                })
            }
            Event::Start(Tag::Table(_)) => {
                let mut reader = crate::Reader::default();
                let mut cells = 0;
                for (event, span) in events.by_ref() {
                    if event == Event::End(TagEnd::Table) {
                        break;
                    }
                    cells += usize::from(matches!(event, Event::Start(Tag::TableCell)));
                    if range.len() <= 64_000 && cells <= 512 {
                        reader.event(event, Some(&source[span]));
                    }
                }
                if cells > 512 || reader.output.is_empty() {
                    continue;
                }
                LiveElement::Table(reader.output.into())
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                let language = info.split_whitespace().next().unwrap_or_default();
                let mermaid = language.eq_ignore_ascii_case("mermaid");
                if (!mermaid && !language.eq_ignore_ascii_case("svg")) || range.len() > 1_000_000 {
                    continue;
                }
                let body = element_text(&mut events, TagEnd::CodeBlock);
                LiveElement::Diagram {
                    source: body.into(),
                    mermaid,
                }
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let before = source[..range.start]
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default();
                let after = source[range.end..].split('\n').next().unwrap_or_default();
                let description = element_text(&mut events, TagEnd::Image);
                LiveElement::Image {
                    target: dest_url.into_string().into(),
                    title: if description.is_empty() {
                        title.into_string().into()
                    } else {
                        description.into()
                    },
                    display: before.trim().is_empty() && after.trim().is_empty(),
                }
            }
            _ => continue,
        };
        offset += source[previous..range.start].chars().count() as i32;
        previous = range.start;
        previous_end = range.end;
        let end = offset + source[range].trim_end_matches(['\r', '\n']).chars().count() as i32;
        elements.push((offset..end, element));
    }
    elements
}

fn element_text<'a>(
    events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
    terminator: TagEnd,
) -> String {
    let mut text = String::new();
    for (event, _) in events {
        match event {
            Event::End(end) if end == terminator => break,
            Event::Text(value) => text.push_str(&value),
            _ => {}
        }
    }
    text
}

/// Byte ranges refer to the original note, so native editors can decorate a
/// single editable buffer and keep selections and undo on the source text.
pub fn live_spans(source: &str) -> Vec<LiveSpan> {
    live_layout(source, false).0
}

pub fn live_layout(source: &str, rich: bool) -> (Vec<LiveSpan>, Vec<LiveDecoration>) {
    let mut spans = Vec::new();
    let mut decorations = Vec::new();
    let mut quotes = 0;
    for (event, range) in Parser::new_ext(source, crate::markdown_options()).into_offset_iter() {
        let text = &source[range.clone()];
        let line_range = range.start..range.start + text.trim_end_matches(['\r', '\n']).len();
        let delimiter = match event {
            Event::Start(Tag::BlockQuote(_)) if rich => {
                if quotes == 0 {
                    decorate_quote(text, range.start, &mut spans);
                    if let Some(kind) = crate::callout_kind(text) {
                        decorations.push(LiveDecoration::Callout(line_range, kind));
                    }
                }
                quotes += 1;
                None
            }
            Event::End(TagEnd::BlockQuote(_)) if rich => {
                quotes -= 1;
                None
            }
            Event::Rule if rich => {
                spans.push(LiveSpan {
                    bytes: line_range.clone(),
                    style: LiveStyle::Marker,
                });
                decorations.push(LiveDecoration::Rule(line_range));
                None
            }
            Event::Start(Tag::Strong) => Some((2, LiveStyle::Bold)),
            Event::Start(Tag::Emphasis) => Some((1, LiveStyle::Italic)),
            Event::Start(Tag::Strikethrough) => Some((
                if text.starts_with("~~") { 2 } else { 1 },
                LiveStyle::Strike,
            )),
            Event::Code(_) => Some((
                text.bytes().take_while(|byte| *byte == b'`').count(),
                LiveStyle::Code,
            )),
            Event::InlineMath(_) | Event::DisplayMath(_) => {
                spans.push(LiveSpan {
                    bytes: range.clone(),
                    style: LiveStyle::Math,
                });
                let mut bytes = text.bytes().enumerate().peekable();
                while let Some((index, byte)) = bytes.next() {
                    if byte != b'\\' {
                        continue;
                    }
                    let mut end = index + 1;
                    while bytes
                        .peek()
                        .is_some_and(|(_, byte)| byte.is_ascii_alphabetic())
                    {
                        end = bytes.next().unwrap().0 + 1;
                    }
                    if end > index + 1 {
                        spans.push(LiveSpan {
                            bytes: (range.start + index)..(range.start + end),
                            style: LiveStyle::MathCommand,
                        });
                    }
                }
                None
            }
            Event::Start(Tag::CodeBlock(_)) => {
                spans.push(LiveSpan {
                    bytes: range.clone(),
                    style: LiveStyle::Code,
                });
                None
            }
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                spans.push(LiveSpan {
                    bytes: range.clone(),
                    style: LiveStyle::Link,
                });
                None
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let text_without_indent = text.trim_start_matches([' ', '\t']);
                let marks = text_without_indent
                    .bytes()
                    .take_while(|byte| *byte == b'#')
                    .count();
                let lead = text.len() - text_without_indent.len();
                if marks > 0
                    && text_without_indent
                        .as_bytes()
                        .get(marks)
                        .is_some_and(u8::is_ascii_whitespace)
                {
                    let gap = text_without_indent[marks..]
                        .bytes()
                        .take_while(|byte| matches!(*byte, b' ' | b'\t'))
                        .count();
                    let body = lead + marks + gap;
                    spans.push(LiveSpan {
                        bytes: range.start..range.start + body,
                        style: LiveStyle::Marker,
                    });
                    spans.push(LiveSpan {
                        bytes: range.start + body..range.end,
                        style: LiveStyle::Heading(level as u8),
                    });
                    if rich && level == pulldown_cmark::HeadingLevel::H2 {
                        decorations.push(LiveDecoration::HeadingRule(line_range));
                    }
                }
                None
            }
            _ => None,
        };
        if let Some((length, style)) = delimiter {
            if length == 0 || range.len() <= length * 2 {
                continue;
            }
            let start = range.start + length;
            let end = range.end - length;
            spans.extend([
                LiveSpan {
                    bytes: range.start..start,
                    style: LiveStyle::Marker,
                },
                LiveSpan {
                    bytes: start..end,
                    style,
                },
                LiveSpan {
                    bytes: end..range.end,
                    style: LiveStyle::Marker,
                },
            ]);
        }
    }
    (spans, decorations)
}

fn decorate_quote(text: &str, offset: usize, spans: &mut Vec<LiveSpan>) {
    spans.push(LiveSpan {
        bytes: offset..offset + text.len(),
        style: LiveStyle::Quote,
    });
    let callout = crate::callout_kind(text).is_some();
    if callout {
        let body = text.trim_end_matches(['\r', '\n']);
        let first_end = body.find('\n').unwrap_or(body.len());
        let last_start = body.rfind('\n').map_or(0, |index| index + 1);
        spans.extend([
            LiveSpan {
                bytes: offset..offset + first_end,
                style: LiveStyle::CalloutTop,
            },
            LiveSpan {
                bytes: offset + last_start..offset + body.len(),
                style: LiveStyle::CalloutBottom,
            },
        ]);
    }
    let mut start = offset;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if let Some(body) = trimmed.strip_prefix('>') {
            let body = body.trim_start_matches([' ', '\t']);
            let content = start + line.len() - body.len();
            spans.push(LiveSpan {
                bytes: start..content,
                style: LiveStyle::Marker,
            });
            if index == 0 && callout {
                if let Some(close) = body.find(']') {
                    let title = &body[close + 1..];
                    let text = title.strip_prefix(['+', '-']).unwrap_or(title);
                    let text = text.trim_start_matches([' ', '\t']);
                    let line_end = start + line.trim_end_matches(['\r', '\n']).len();
                    if text.trim().is_empty() {
                        spans.extend([
                            LiveSpan {
                                bytes: content..content + 2,
                                style: LiveStyle::Marker,
                            },
                            LiveSpan {
                                bytes: content + close..line_end,
                                style: LiveStyle::Marker,
                            },
                            LiveSpan {
                                bytes: content + 2..content + close,
                                style: LiveStyle::CalloutTitle,
                            },
                        ]);
                    } else {
                        let title_start = start + line.len() - text.len();
                        spans.extend([
                            LiveSpan {
                                bytes: content..title_start,
                                style: LiveStyle::Marker,
                            },
                            LiveSpan {
                                bytes: title_start..line_end,
                                style: LiveStyle::CalloutTitle,
                            },
                        ]);
                    }
                }
            }
        }
        start += line.len();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_table_rows_and_formula_source_in_nested_callouts() {
        let note = "θ\n\n> [!TIP]+ Working with fractions\n>\n> | Label | Formula |\n> | --- | --- |\n> | α | $x^2$ |\n\n---\n";
        let elements = live_elements(note);
        assert_eq!(elements.len(), 1);
        let (range, table) = &elements[0];
        let original: String = note
            .chars()
            .skip(range.start as usize)
            .take(range.len())
            .collect();
        assert_eq!(
            original,
            "| Label | Formula |\n> | --- | --- |\n> | α | $x^2$ |"
        );
        let LiveElement::Table(rows) = table else {
            panic!("expected a table")
        };
        assert!(rows[0].table_header);
        assert_eq!(
            rows[1].runs.last().unwrap().source_syntax.as_deref(),
            Some("$x^2$")
        );

        let (spans, bands) = live_layout(note, true);
        assert!(bands
            .iter()
            .any(|band| matches!(band, LiveDecoration::Callout(_, kind) if kind == "tip")));
        assert!(bands.iter().any(
            |band| matches!(band, LiveDecoration::Rule(range) if &note[range.clone()] == "---")
        ));
        assert!(spans
            .iter()
            .any(|span| span.style == LiveStyle::CalloutTitle
                && &note[span.bytes.clone()] == "Working with fractions"));
        assert!(!live_spans(note)
            .iter()
            .any(|span| span.style == LiveStyle::CalloutTitle));
    }

    #[test]
    fn locates_visible_formulas_with_character_offsets() {
        let note = "é 🧪 $x^2$ here, then `$literal$`.\n\n$$\n\\frac{1}{2}\n$$\n";
        let formulas = live_elements(note);
        let selection = |range: &Range<i32>| {
            note.chars()
                .skip(range.start as usize)
                .take(range.len())
                .collect::<String>()
        };
        assert_eq!(formulas.len(), 2);
        assert_eq!(selection(&formulas[0].0), "$x^2$");
        assert!(!formulas[0].1.display());
        assert_eq!(selection(&formulas[1].0), "$$\n\\frac{1}{2}\n$$");
        assert!(formulas[1].1.display());
    }

    #[test]
    fn locates_only_renderable_graphic_ranges() {
        let note = "λ\n\n```svg\n<svg/>\n```\n\n```mermaid\nA --> B\n```\n\n![chart][img]\n\n[img]: figures/chart.svg\n\nHere is ![icon](icon.png).\n";
        let elements = live_elements(note);
        let selection = |range: &Range<i32>| {
            note.chars()
                .skip(range.start as usize)
                .take(range.len())
                .collect::<String>()
        };
        assert_eq!(elements.len(), 4);
        assert_eq!(selection(&elements[0].0), "```svg\n<svg/>\n```");
        assert!(matches!(
            &elements[1].1,
            LiveElement::Diagram { mermaid: true, .. }
        ));
        assert_eq!(selection(&elements[2].0), "![chart][img]");
        assert!(
            matches!(&elements[2].1, LiveElement::Image { target, display: true, .. } if target.as_ref() == "figures/chart.svg")
        );
        assert!(!elements[3].1.display());
    }

    #[test]
    fn decorates_source_ranges_without_hiding_escaped_text_or_math() {
        let note = "# Heading\n\nनमस्ते 🧪 **bold _with é_** and `inline` and ~~strike~~.\n\n$ a * b $ and \\*escaped*";
        let spans = live_spans(note);
        let segments: Vec<_> = spans
            .iter()
            .map(|span| (span.style, &note[span.bytes.clone()]))
            .collect();
        assert!(segments.contains(&(LiveStyle::Marker, "# ")));
        assert!(segments.contains(&(LiveStyle::Heading(1), "Heading\n")));
        assert!(segments.contains(&(LiveStyle::Bold, "bold _with é_")));
        assert!(segments.contains(&(LiveStyle::Italic, "with é")));
        assert!(segments.contains(&(LiveStyle::Code, "inline")));
        assert!(segments.contains(&(LiveStyle::Strike, "strike")));
        assert_eq!(segments.iter().filter(|(_, text)| *text == "*").count(), 0);
    }
}
