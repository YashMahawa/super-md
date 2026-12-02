//! Markdown presentation data shared by platform widget layers.
//!
//! Runs carry content and semantic styling. Hosts own shaping, selection,
//! scrolling, and input. Presentation is never used as a save format.
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

mod live;
pub use live::{
    live_elements, live_layout, live_spans, LiveDecoration, LiveElement, LiveSpan, LiveStyle,
};
#[cfg(feature = "mermaid")]
pub mod mermaid;
pub mod repair;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MathSnippet {
    pub tex: String,
    pub display: bool,
}

#[derive(Serialize, Deserialize)]
pub struct FormulaImage {
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub baseline: Option<f64>,
    pub svg: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BlockKind {
    #[default]
    Paragraph,
    Heading,
    Code,
    TableRow,
    Rule,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunKind {
    Text,
    Code,
    Math,
    DisplayMath,
    Image,
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Run {
    pub text: String,
    pub kind: RunKind,
    pub marks: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip)]
    pub source_syntax: Option<String>,
}

#[derive(Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub kind: BlockKind,
    pub level: u8,
    pub quote_depth: u8,
    pub list_depth: u8,
    pub language: String,
    pub runs: Vec<Run>,
    #[serde(skip)]
    pub callout_start: Option<String>,
    #[serde(skip)]
    pub callout_end: bool,
    #[serde(skip)]
    pub table_header: bool,
    #[serde(skip)]
    pub heading_source: Option<usize>,
}

#[derive(Default)]
struct Reader {
    output: Vec<Block>,
    current: Block,
    bold: u32,
    italic: u32,
    strike: u32,
    link: Option<String>,
    image: Option<(String, String)>,
    lists: Vec<Option<u64>>,
    quote_depth: u8,
    table_head: bool,
    table_cells: usize,
}

impl Reader {
    fn event(&mut self, event: Event<'_>, math_source: Option<&str>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                let kind = if self.current.kind == BlockKind::Code {
                    RunKind::Code
                } else {
                    RunKind::Text
                };
                self.push(&text, kind, None);
            }
            Event::Code(text) => self.push(&text, RunKind::Code, None),
            Event::InlineMath(text) => self.push_math(&text, RunKind::Math, math_source),
            Event::DisplayMath(text) => self.push_math(&text, RunKind::DisplayMath, math_source),
            Event::SoftBreak => self.push(" ", RunKind::Text, None),
            Event::HardBreak => self.push("\n", RunKind::Text, None),
            Event::Html(text) | Event::InlineHtml(text)
                if !text.trim_start().starts_with("<!--") =>
            {
                self.push(&text, RunKind::Text, None);
            }
            Event::Rule => {
                self.flush();
                self.current.kind = BlockKind::Rule;
                self.flush();
            }
            Event::TaskListMarker(done) => {
                self.push(if done { "☑ " } else { "☐ " }, RunKind::Text, None)
            }
            Event::FootnoteReference(label) => {
                self.push(&format!("[{label}]"), RunKind::Text, None)
            }
            _ => {}
        }
    }

    fn push_math(&mut self, text: &str, kind: RunKind, syntax: Option<&str>) {
        let previous = self.current.runs.len();
        self.push(text, kind, None);
        if let Some(run) = self.current.runs.get_mut(previous) {
            run.source_syntax = syntax.map(str::to_owned);
        }
    }

    fn flush(&mut self) {
        if !self.current.runs.is_empty() || self.current.kind == BlockKind::Rule {
            self.output.push(std::mem::take(&mut self.current));
        }
        self.current = Block {
            quote_depth: self.quote_depth,
            list_depth: self.lists.len().min(u8::MAX as usize) as u8,
            ..Block::default()
        };
    }

    fn push(&mut self, text: &str, kind: RunKind, target: Option<String>) {
        if text.is_empty() && kind != RunKind::Image {
            return;
        }
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let marks = if self.bold > 0 || self.table_head {
            BOLD
        } else {
            0
        } | if self.italic > 0 { ITALIC } else { 0 }
            | if self.strike > 0 { STRIKE } else { 0 };
        let target = target.or_else(|| self.link.clone());
        if kind == RunKind::Text {
            if let Some(last) = self.current.runs.last_mut() {
                if last.kind == kind && last.marks == marks && last.target == target {
                    last.text.push_str(text);
                    return;
                }
            }
        }
        self.current.runs.push(Run {
            text: text.to_owned(),
            kind,
            marks,
            target,
            source_syntax: None,
        });
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush();
                self.current.kind = BlockKind::Heading;
                self.current.level = level as u8;
            }
            Tag::CodeBlock(fence) => {
                self.flush();
                self.current.kind = BlockKind::Code;
                if let CodeBlockKind::Fenced(info) = fence {
                    self.current.language = info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned();
                }
            }
            Tag::BlockQuote(_) => {
                self.quote_depth = self.quote_depth.saturating_add(1);
                self.flush();
            }
            Tag::List(start) => {
                self.lists.push(start);
                self.flush();
            }
            Tag::Item => {
                self.flush();
                let prefix = if let Some(Some(counter)) = self.lists.last_mut() {
                    let label = format!("{counter}. ");
                    *counter = counter.saturating_add(1);
                    label
                } else {
                    "• ".into()
                };
                self.push(&prefix, RunKind::Text, None);
            }
            Tag::TableHead | Tag::TableRow => {
                self.flush();
                self.current.kind = BlockKind::TableRow;
                self.table_head = matches!(tag, Tag::TableHead);
                self.current.table_header = self.table_head;
                self.table_cells = 0;
            }
            Tag::TableCell => {
                if self.table_cells > 0 {
                    self.push("\t", RunKind::Text, None);
                }
                self.table_cells += 1;
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.link = Some(dest_url.into_string()),
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.into_string(), String::new()))
            }
            Tag::FootnoteDefinition(label) => {
                self.flush();
                self.push(&format!("[{label}] "), RunKind::Text, None);
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::CodeBlock
            | TagEnd::Item
            | TagEnd::FootnoteDefinition
            | TagEnd::TableRow
            | TagEnd::HtmlBlock => self.flush(),
            TagEnd::TableHead => {
                self.table_head = false;
                self.flush();
            }
            TagEnd::List(_) => {
                self.lists.pop();
                self.flush();
            }
            TagEnd::BlockQuote(_) => {
                self.quote_depth = self.quote_depth.saturating_sub(1);
                self.flush();
            }
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Strikethrough => self.strike -= 1,
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                if let Some((source, alt)) = self.image.take() {
                    self.push(&alt, RunKind::Image, Some(source));
                }
            }
            _ => {}
        }
    }
}

fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_WIKILINKS
}

pub fn presentation(source: &str) -> Vec<Block> {
    parse_presentation(source, false)
}

pub fn rich_presentation(source: &str) -> Vec<Block> {
    parse_presentation(source, true)
}

pub fn link_at(source: &str, character: i32) -> Option<String> {
    let (offset, _) = source
        .char_indices()
        .nth(usize::try_from(character).ok()?)?;
    Parser::new_ext(source, markdown_options())
        .into_offset_iter()
        .find_map(|(event, span)| match event {
            Event::Start(Tag::Link { dest_url, .. }) if span.contains(&offset) => {
                Some(dest_url.into_string())
            }
            _ => None,
        })
}

/// GFM splits table cells at every unescaped `|`, even inside `$…$`, so
/// `$|x(t)|^2$` in a table breaks the row apart. Escape those pipes the way
/// the PDF typesetter does. Returns the new text and the byte positions (in
/// the new text) of each inserted backslash, to map offsets back.
pub fn escape_table_math_pipes(input: &str) -> Option<(String, Vec<usize>)> {
    if !input.contains('|') || !input.contains('$') {
        return None;
    }
    let mut starts = Vec::new();
    let mut offset = 0;
    let lines: Vec<&str> = input
        .split_inclusive('\n')
        .map(|line| {
            starts.push(offset);
            offset += line.len();
            line.trim_end_matches(['\r', '\n'])
        })
        .collect();
    let mut rows = vec![false; lines.len()];
    for i in 1..lines.len() {
        let cells: Vec<&str> = lines[i]
            .trim()
            .trim_start_matches('>')
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        let delimiter = !cells.is_empty()
            && cells.iter().all(|cell| {
                cell.contains('-') && cell.chars().all(|c| c == '-' || c == ':')
            });
        if delimiter && lines[i - 1].contains('|') {
            rows[i - 1] = true;
            for j in i + 1..lines.len() {
                if lines[j].trim().is_empty() || !lines[j].contains('|') {
                    break;
                }
                rows[j] = true;
            }
        }
    }
    if !rows.iter().any(|row| *row) {
        return None;
    }
    // Find math spans per table row by scanning `$` delimiters outside code.
    let mut inserts = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !rows[index] {
            continue;
        }
        let bytes = line.as_bytes();
        let mut at = 0;
        let mut math: Option<usize> = None;
        let mut code = 0usize;
        while at < bytes.len() {
            match bytes[at] {
                b'\\' => {
                    at += 2;
                    continue;
                }
                b'`' if math.is_none() => {
                    let run = bytes[at..].iter().take_while(|b| **b == b'`').count();
                    code = if code == run { 0 } else if code == 0 { run } else { code };
                    at += run;
                    continue;
                }
                b'$' if code == 0 => {
                    let run = if bytes.get(at + 1) == Some(&b'$') { 2 } else { 1 };
                    math = if math.is_some() { None } else { Some(run) };
                    at += run;
                    continue;
                }
                b'|' if math.is_some() => inserts.push(starts[index] + at),
                _ => {}
            }
            at += 1;
        }
    }
    if inserts.is_empty() {
        return None;
    }
    let mut output = String::with_capacity(input.len() + inserts.len());
    let mut positions = Vec::with_capacity(inserts.len());
    let mut last = 0;
    for at in inserts {
        output.push_str(&input[last..at]);
        positions.push(output.len());
        output.push('\\');
        last = at;
    }
    output.push_str(&input[last..]);
    Some((output, positions))
}

fn parse_presentation(source: &str, callouts: bool) -> Vec<Block> {
    let escaped = escape_table_math_pipes(source);
    let (source, inserted) = match &escaped {
        Some((text, positions)) => (text.as_str(), positions.as_slice()),
        None => (source, &[][..]),
    };
    let original = |offset: usize| offset - inserted.partition_point(|at| *at < offset);
    let mut reader = Reader::default();
    let mut metadata = false;
    let mut open_callout: Option<(usize, String, bool)> = None;
    for (event, span) in Parser::new_ext(source, markdown_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::MetadataBlock(_)) => metadata = true,
            Event::End(TagEnd::MetadataBlock(_)) => metadata = false,
            _ if metadata => {}
            Event::Start(tag @ Tag::Heading { .. }) if callouts => {
                reader.start(tag);
                reader.current.heading_source = Some(original(span.start));
            }
            Event::Start(tag @ Tag::BlockQuote(_)) if callouts && reader.quote_depth == 0 => {
                reader.start(tag);
                open_callout =
                    callout_kind(&source[span]).map(|kind| (reader.output.len(), kind, true));
            }
            Event::End(TagEnd::BlockQuote(_))
                if open_callout.is_some() && reader.quote_depth == 1 =>
            {
                reader.end(TagEnd::BlockQuote(None));
                let (start, kind, _) = open_callout.take().unwrap();
                if let Some(block) = reader.output.get_mut(start) {
                    if let Some(run) = block.runs.first_mut() {
                        if let Some((_, title)) = run.text.split_once(']') {
                            let title = title.strip_prefix(['+', '-']).unwrap_or(title);
                            let title = title.trim_start_matches([' ', '\t']);
                            run.text = if title.is_empty() || title.starts_with('\n') {
                                let heading = kind[..1].to_ascii_uppercase() + &kind[1..];
                                heading + title
                            } else {
                                title.into()
                            };
                            block.callout_start = Some(kind);
                            reader.output.last_mut().unwrap().callout_end = true;
                        }
                    }
                }
            }
            Event::SoftBreak => {
                let heading = open_callout.as_mut().is_some_and(|(start, _, first)| {
                    *start == reader.output.len() && std::mem::replace(first, false)
                });
                reader.push(if heading { "\n" } else { " " }, RunKind::Text, None);
            }
            event => reader.event(event, callouts.then(|| &source[span])),
        }
    }
    reader.flush();
    reader.output
}

fn callout_kind(source: &str) -> Option<String> {
    let line = source
        .lines()
        .next()?
        .trim_start()
        .strip_prefix('>')?
        .trim_start();
    let (kind, _) = line.strip_prefix("[!")?.split_once(']')?;
    (!kind.is_empty()
        && kind.len() <= 24
        && kind
            .bytes()
            .all(|byte| byte.is_ascii_alphabetic() || byte == b'-'))
    .then(|| kind.to_ascii_lowercase())
}

#[cfg(test)]
mod table_math_tests {
    use super::*;

    #[test]
    fn pipes_inside_table_math_stay_in_one_cell() {
        let note = "| Name | Formula |\n| --- | --- |\n| Parseval | $\\int |x(t)|^2\\,dt$ |\n\n# After\n";
        let blocks = rich_presentation(note);
        let math: Vec<_> = blocks
            .iter()
            .flat_map(|block| block.runs.iter())
            .filter(|run| run.kind == RunKind::Math)
            .map(|run| run.text.clone())
            .collect();
        assert!(math.iter().any(|tex| tex.contains("|x(t)|")), "{math:?}");
        let heading = blocks.iter().find(|block| block.kind == BlockKind::Heading).unwrap();
        assert_eq!(heading.heading_source, note.find("# After"));
        assert!(escape_table_math_pipes("no table $|x|$").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_renderable_semantics_outside_the_widget_layer() {
        let source = "---\ntitle: Hidden\n---\n\n# 模型 🧪\n\n> **strong _emphasis_** $x^2$ [site](https://example.com)\n\n1. One\n2. Two\n\n| A | B |\n|---|---|\n| C | D |\n\n![diagram](diagram.svg)\n\n```mermaid\nA --> B\n```\n";
        let blocks = presentation(source);
        assert_eq!(blocks[0].runs[0].text, "模型 🧪");
        assert_eq!(blocks[0].level, 1);
        assert_eq!(blocks[1].quote_depth, 1);
        assert!(blocks[1]
            .runs
            .iter()
            .any(|run| run.text == "emphasis" && run.marks == BOLD | ITALIC));
        assert!(blocks[1]
            .runs
            .iter()
            .any(|run| run.text == "x^2" && run.kind == RunKind::Math));
        assert!(blocks[1]
            .runs
            .iter()
            .any(|run| run.target.as_deref() == Some("https://example.com")));
        assert_eq!(blocks[3].runs[0].text, "2. Two");
        assert_eq!(blocks[4].runs[0].text, "A\tB");
        assert_eq!(blocks[6].runs[0].target.as_deref(), Some("diagram.svg"));
        assert_eq!(blocks[7].language, "mermaid");
    }
}
