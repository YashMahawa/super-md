use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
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
    /// A list item's own lines (not its nested lists), by nesting depth;
    /// the second value is the visible marker's length in characters
    /// (0 for a bullet, which the editor draws itself).
    ListItem(u8, u8),
    /// An empty line between blocks; drawn shorter so paragraph gaps
    /// match the reader's margins rather than a full blank line.
    Blank,
    /// The YAML/TOML properties block at the top: compact and quiet, so
    /// Live reads like Read's properties card instead of raw text.
    Properties,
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
    /// A bullet before the item text starting at this (empty) range, by
    /// nesting depth.
    Bullet(Range<usize>, u8),
}

impl LiveDecoration {
    pub fn range(&self) -> &Range<usize> {
        match self {
            Self::Rule(range) | Self::HeadingRule(range) | Self::Callout(range, _) | Self::Bullet(range, _) => range,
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
    /// A valid `smd-steps` deck: the block's body.
    Steps(Arc<str>),
}

impl LiveElement {
    pub fn display(&self) -> bool {
        match self {
            Self::Formula(formula) => formula.display,
            Self::Diagram { .. } | Self::Table(_) | Self::Steps(_) => true,
            Self::Image { display, .. } => *display,
        }
    }
}

/// Positions use Unicode character offsets in the untouched Markdown.
pub fn live_elements(source: &str) -> Vec<(Range<i32>, LiveElement)> {
    live_elements_with(source, |_| {})
}

// Inspect the same stream even for events consumed by nested table and
// image readers. HTML images overlapping a native element are filtered below.
fn live_elements_with(source: &str, mut html: impl FnMut(Range<usize>)) -> Vec<(Range<i32>, LiveElement)> {
    let prepared = crate::Prepared::new(source);
    let mut events = prepared.events().inspect(|(event, range)| {
        if matches!(event, Event::Html(_) | Event::InlineHtml(_)) && range.end <= source.len() {
            html(range.clone());
        }
    });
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
                let language = crate::fence_language(info.split_whitespace().next().unwrap_or_default());
                let language = language.to_ascii_lowercase();
                let language = language.as_str();
                if language == "smd-steps" || (cfg!(feature = "visuals") && language == "smd-step-grid") {
                    let body = element_text(&mut events, TagEnd::CodeBlock);
                    if range.len() > 480_000 || crate::parse_steps(&body).is_none() {
                        continue;
                    }
                    LiveElement::Steps(body.into())
                } else {
                    if range.len() > 1_000_000 {
                        continue;
                    }
                    let source = match language {
                        "svg" | "mermaid" => element_text(&mut events, TagEnd::CodeBlock),
                        #[cfg(feature = "visuals")]
                        kind if crate::visual::is_visual(kind) => {
                            let body = element_text(&mut events, TagEnd::CodeBlock);
                            let Some(svg) = crate::visual::svg(kind, &body) else { continue };
                            svg
                        }
                        _ => continue,
                    };
                    LiveElement::Diagram { source: source.into(), mermaid: language == "mermaid" }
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
                    display: alone_on_line(before, after),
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

/// `live_elements`, plus each raw-HTML `<img>` that `rich_presentation_html`
/// renders, as a `LiveElement::Image` over its tag. It fills its line when
/// nothing but tags and spaces share it (`<p align="center"><img …></p>`).
pub fn live_elements_html(source: &str) -> Vec<(Range<i32>, LiveElement)> {
    use crate::html::{self, Element, HtmlTag, Token};
    let mut pictures: Vec<(Range<usize>, LiveElement)> = Vec::new();
    let mut elements = live_elements_with(source, |range| {
        let raw = &source[range.clone()];
        for (local, token) in html::tokens(raw) {
            let Token::Tag(text) = token else { continue };
            let Some(tag) = HtmlTag::parse(text).filter(|tag| tag.supported() == Some(Element::Image)) else { continue };
            let (start, end) = (range.start + local.start, range.start + local.end);
            let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
            let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at);
            let display = html::tokens(&source[line_start..line_end]).iter().all(|(_, token)| match token {
                Token::Text(text) => text.trim().is_empty(),
                _ => true,
            });
            let title = tag.attribute("alt").or_else(|| tag.attribute("title")).unwrap_or_default();
            pictures.push((
                start..end,
                LiveElement::Image {
                    target: tag.attribute("src").unwrap_or_default().trim().into(),
                    title: title.into(),
                    display,
                },
            ));
        }
    });
    if pictures.is_empty() {
        return elements;
    }
    // Byte ranges to character offsets, in one pass over the note.
    let mut bytes: Vec<usize> = pictures.iter().flat_map(|(range, _)| [range.start, range.end]).collect();
    bytes.sort_unstable();
    let mut chars = std::collections::HashMap::with_capacity(bytes.len());
    let (mut byte, mut count) = (0, 0i32);
    for at in bytes {
        count += source[byte..at].chars().count() as i32;
        byte = at;
        chars.insert(at, count);
    }
    for (range, picture) in pictures {
        let range = chars[&range.start]..chars[&range.end];
        if !elements.iter().any(|(other, _)| other.start < range.end && range.start < other.end) {
            elements.push((range, picture));
        }
    }
    elements.sort_by_key(|(range, _)| range.start);
    elements
}

/// A picture fills its line, alone or as the whole of a link
/// (`[![title](thumbnail)](video)`, a YouTube card).
fn alone_on_line(before: &str, after: &str) -> bool {
    let (before, after) = (before.trim(), after.trim());
    before.is_empty() && after.is_empty()
        || before == "[" && after.starts_with("](") && after.ends_with(')') && !after[2..after.len() - 1].contains(['(', ')', ' '])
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
    let mut lists = 0u8;
    // Code and HTML keep their blank lines; items wait for their nested
    // list (or their end) to know where their own lines stop.
    let mut verbatim: Vec<Range<usize>> = Vec::new();
    let mut items: Vec<(usize, u8, u8, Option<usize>)> = Vec::new();
    let prepared = crate::Prepared::new(source);
    for (event, range) in prepared.events() {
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
            Event::Start(Tag::MetadataBlock(_)) if rich => {
                spans.push(LiveSpan { bytes: line_range.clone(), style: LiveStyle::Properties });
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
            Event::Start(Tag::HtmlBlock) => {
                verbatim.push(range.clone());
                None
            }
            Event::Start(Tag::List(_)) if rich => {
                if let Some(item) = items.last_mut().filter(|item| item.3.is_none()) {
                    item.3 = Some(line_start(source, range.start));
                }
                lists = lists.saturating_add(1);
                None
            }
            Event::End(TagEnd::List(_)) if rich => {
                lists = lists.saturating_sub(1);
                None
            }
            Event::Start(Tag::Item) if rich => {
                // An item nested deeper than its parent's content starts
                // its range at that column, before the rest of its indent.
                let range = range.start + text.len() - text.trim_start_matches([' ', '\t']).len()..range.end;
                let text = &source[range.clone()];
                let (marker, ordered) = list_marker(text);
                let depth = lists.max(1);
                let start = line_start(source, range.start);
                // Indentation before a nested marker would push the text
                // right twice; the item's margin replaces it.
                if source[start..range.start].bytes().all(|byte| matches!(byte, b' ' | b'\t')) && start < range.start {
                    spans.push(LiveSpan { bytes: start..range.start, style: LiveStyle::Marker });
                }
                if marker > 0 && !ordered {
                    spans.push(LiveSpan { bytes: range.start..range.start + marker, style: LiveStyle::Marker });
                    let content = range.start + marker;
                    decorations.push(LiveDecoration::Bullet(content..content, depth));
                }
                let visible = if ordered { source[range.start..range.start + marker].chars().count() as u8 } else { 0 };
                items.push((start, depth, visible, None));
                None
            }
            Event::End(TagEnd::Item) if rich => {
                if let Some((start, depth, visible, nested)) = items.pop() {
                    let end = nested.unwrap_or(range.end);
                    let own = &source[start..end];
                    let end = start + own.trim_end_matches(['\r', '\n']).len();
                    if end > start {
                        spans.push(LiveSpan { bytes: start..end, style: LiveStyle::ListItem(depth, visible) });
                    }
                }
                None
            }
            Event::Start(Tag::CodeBlock(_)) => {
                verbatim.push(range.clone());
                spans.push(LiveSpan {
                    bytes: range.clone(),
                    style: LiveStyle::Code,
                });
                None
            }
            Event::Start(Tag::Link { link_type, .. }) => {
                spans.push(LiveSpan {
                    bytes: range.clone(),
                    style: LiveStyle::Link,
                });
                if rich {
                    for hidden in link_syntax(text, link_type) {
                        spans.push(LiveSpan {
                            bytes: range.start + hidden.start..range.start + hidden.end,
                            style: LiveStyle::Marker,
                        });
                    }
                }
                None
            }
            Event::Start(Tag::Image { .. }) => {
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
    if rich {
        let mut at = 0;
        for line in source.split_inclusive('\n') {
            let body = line.trim_end_matches(['\r', '\n']);
            let quoted = body.trim_start_matches([' ', '\t', '>']);
            if quoted.trim().is_empty()
                && line.ends_with('\n')
                && !verbatim.iter().any(|block| block.start < at + line.len() && at < block.end)
            {
                spans.push(LiveSpan { bytes: at..at + line.len(), style: LiveStyle::Blank });
            }
            at += line.len();
        }
    }
    (spans, decorations)
}

/// The parts of a link's source Live hides off the caret's line, leaving
/// its words: `[` and `](url)` of an inline link, `[[target|` and `]]` of
/// a wikilink (just the brackets without an alias). Byte ranges in `text`.
fn link_syntax(text: &str, kind: pulldown_cmark::LinkType) -> Vec<Range<usize>> {
    use pulldown_cmark::LinkType;
    match kind {
        LinkType::Inline if text.starts_with('[') && text.ends_with(')') => match text.rfind("](") {
            Some(close) if close > 1 => vec![0..1, close..text.len()],
            _ => Vec::new(),
        },
        LinkType::Autolink | LinkType::Email if text.starts_with('<') && text.ends_with('>') && text.len() > 2 => {
            vec![0..1, text.len() - 1..text.len()]
        }
        LinkType::WikiLink { has_pothole } if text.starts_with("[[") && text.ends_with("]]") && text.len() > 4 => {
            let label = if has_pothole { text.find('|').map_or(2, |bar| bar + 1) } else { 2 };
            if label >= text.len() - 2 {
                return Vec::new();
            }
            vec![0..label, text.len() - 2..text.len()]
        }
        _ => Vec::new(),
    }
}

fn line_start(source: &str, at: usize) -> usize {
    source[..at].rfind('\n').map_or(0, |index| index + 1)
}

/// Length in bytes of a list item's marker and the spaces after it, and
/// whether it is ordered. `- [ ]` task boxes stay visible text.
fn list_marker(item: &str) -> (usize, bool) {
    let digits = item.bytes().take_while(u8::is_ascii_digit).count();
    let (length, ordered) = if digits > 0 && matches!(item.as_bytes().get(digits), Some(b'.' | b')')) {
        (digits + 1, true)
    } else if matches!(item.as_bytes().first(), Some(b'-' | b'*' | b'+')) {
        (1, false)
    } else {
        return (0, false);
    };
    let gap = item[length..].bytes().take_while(|byte| matches!(*byte, b' ' | b'\t')).count();
    if gap == 0 && !item[length..].starts_with(['\n', '\r']) && length < item.len() {
        return (0, false);
    }
    (length + gap, ordered)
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
    fn html_and_native_images_keep_distinct_unicode_offsets() {
        let source = "é ![first](a.png) and <img src='b.png'> then `<img src='c.png'>`";
        let elements = live_elements_html(source);
        let pieces: Vec<_> = elements.iter().map(|(range, _)| {
            source.chars().skip(range.start as usize).take(range.len()).collect::<String>()
        }).collect();
        assert_eq!(pieces, ["![first](a.png)", "<img src='b.png'>"]);
    }

    #[test]
    fn html_pictures_are_live_images() {
        let note = "Text <img src=\"icon.png\" alt=\"Icon\"> inline.\n\n<p align=\"center\">\n  <img src=\"docs/logo.svg\" width=\"112\" alt=\"Logo\">\n</p>\n\n$x$ and <img src=x.png onerror=alert(1)>\n\n```html\n<img src=\"code.png\">\n```\n";
        let elements = live_elements_html(note);
        let pictures: Vec<_> = elements
            .iter()
            .filter_map(|(range, element)| match element {
                LiveElement::Image { target, title, display } => Some((range.clone(), target.to_string(), title.to_string(), *display)),
                _ => None,
            })
            .collect();
        let at = |needle: &str| note[..note.find(needle).unwrap()].chars().count() as i32;
        assert_eq!(pictures.len(), 2, "{pictures:?}");
        assert_eq!(pictures[0], (at("<img src=\"icon") .. at(" inline."), "icon.png".into(), "Icon".into(), false));
        assert_eq!(pictures[1].1, "docs/logo.svg");
        assert!(pictures[1].3, "alone on its line in a centred paragraph");
        assert!(elements.windows(2).all(|pair| pair[0].0.end <= pair[1].0.start));
        assert!(elements.iter().any(|(_, element)| matches!(element, LiveElement::Formula(_))));
        assert_eq!(live_elements(note).len(), 1, "plain live_elements is unchanged");
    }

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

    #[test]
    fn hides_bullets_hangs_items_and_shortens_blank_lines() {
        let note = "Intro\n\n- one\n  - two\n3. three\n\n> [!TIP]\n> - in callout\n\n```\na\n\nb\n```\n";
        let (spans, decorations) = live_layout(note, true);
        let segments: Vec<_> = spans.iter().map(|span| (span.style, &note[span.bytes.clone()])).collect();
        assert!(segments.contains(&(LiveStyle::Marker, "- ")));
        assert!(segments.contains(&(LiveStyle::Marker, "  ")));
        assert!(segments.contains(&(LiveStyle::ListItem(1, 0), "- one")));
        assert!(segments.contains(&(LiveStyle::ListItem(2, 0), "  - two")));
        assert!(segments.contains(&(LiveStyle::ListItem(1, 3), "3. three")));
        assert!(segments.contains(&(LiveStyle::ListItem(1, 0), "> - in callout")));
        let bullets = decorations.iter().filter(|item| matches!(item, LiveDecoration::Bullet(..))).count();
        assert_eq!(bullets, 3);
        // Blank lines between blocks shrink; the one inside the code block stays.
        let blanks: Vec<_> = segments.iter().filter(|(style, _)| *style == LiveStyle::Blank).collect();
        assert_eq!(blanks.len(), 3);
        assert!(!live_layout(note, false).0.iter().any(|span| span.style == LiveStyle::Blank));
    }

    #[test]
    fn a_linked_picture_alone_on_its_line_is_a_block() {
        let card = "[![Talk](https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg)](https://youtu.be/dQw4w9WgXcQ)\n";
        let inline = "See [![x](a.png)](b) here\n";
        assert!(live_elements(card).iter().any(|(_, element)| matches!(element, LiveElement::Image { display: true, .. })));
        assert!(live_elements(inline).iter().any(|(_, element)| matches!(element, LiveElement::Image { display: false, .. })));
    }

    #[test]
    fn hides_deeply_indented_markers_and_link_syntax() {
        let note = "- parent\n    - four spaces\n\nSee [the site](https://example.com) and [[Note#Part|alias]] or [[Plain]] <https://a.example>.\n";
        let (spans, decorations) = live_layout(note, true);
        let hidden: Vec<_> = spans
            .iter()
            .filter(|span| span.style == LiveStyle::Marker)
            .map(|span| &note[span.bytes.clone()])
            .collect();
        assert!(hidden.contains(&"    "), "{hidden:?}");
        assert_eq!(hidden.iter().filter(|text| **text == "- ").count(), 2, "{hidden:?}");
        for syntax in ["[", "](https://example.com)", "[[Note#Part|", "]]", "[[", "<", ">"] {
            assert!(hidden.contains(&syntax), "{syntax} in {hidden:?}");
        }
        assert_eq!(decorations.iter().filter(|item| matches!(item, LiveDecoration::Bullet(..))).count(), 2);
        // Without rich layout (plain Source colouring) nothing is hidden.
        assert!(!live_layout(note, false).0.iter().any(|span| span.style == LiveStyle::Marker && note[span.bytes.clone()].starts_with("](")));
    }
}
