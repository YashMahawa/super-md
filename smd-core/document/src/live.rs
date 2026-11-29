use pulldown_cmark::{Event, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveStyle {
    Marker,
    Heading,
    Bold,
    Italic,
    Strike,
    Code,
    Math,
    MathCommand,
    Link,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LiveSpan {
    pub bytes: Range<usize>,
    pub style: LiveStyle,
}

/// Byte ranges refer to the original note, so native editors can decorate a
/// single editable buffer and keep selections and undo on the source text.
pub fn live_spans(source: &str) -> Vec<LiveSpan> {
    let mut spans = Vec::new();
    for (event, range) in Parser::new_ext(source, crate::markdown_options()).into_offset_iter() {
        let text = &source[range.clone()];
        let delimiter = match event {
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
            Event::Start(Tag::Heading { .. }) => {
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
                        style: LiveStyle::Heading,
                    });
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
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decorates_source_ranges_without_hiding_escaped_text_or_math() {
        let note = "# Heading\n\nनमस्ते 🧪 **bold _with é_** and `inline` and ~~strike~~.\n\n$ a * b $ and \\*escaped*";
        let spans = live_spans(note);
        let segments: Vec<_> = spans
            .iter()
            .map(|span| (span.style, &note[span.bytes.clone()]))
            .collect();
        assert!(segments.contains(&(LiveStyle::Marker, "# ")));
        assert!(segments.contains(&(LiveStyle::Heading, "Heading\n")));
        assert!(segments.contains(&(LiveStyle::Bold, "bold _with é_")));
        assert!(segments.contains(&(LiveStyle::Italic, "with é")));
        assert!(segments.contains(&(LiveStyle::Code, "inline")));
        assert!(segments.contains(&(LiveStyle::Strike, "strike")));
        assert_eq!(segments.iter().filter(|(_, text)| *text == "*").count(), 0);
    }
}
