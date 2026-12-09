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
#[cfg(feature = "visual")]
pub mod chart;
#[cfg(feature = "visual")]
pub mod diagram;

/// Colours for `smd-chart`, `smd-tree` and `smd-diagram` pictures, so an
/// app can draw them in its own theme. `Default` is the print look that
/// exports use (white paper, dark ink).
#[cfg(feature = "visual")]
#[derive(Clone, Debug, PartialEq)]
pub struct VisualPalette {
    /// The paper behind a chart.
    pub background: String,
    /// Titles, axis names, legends and node labels.
    pub text: String,
    /// Tick labels and the slider note.
    pub muted: String,
    /// Chart grid lines.
    pub grid: String,
    /// Chart axes.
    pub line: String,
    /// Diagram edges.
    pub edge: String,
    /// A diagram node's fill, outline and label.
    pub node: String,
    pub outline: String,
    pub on_node: String,
    /// The `active` node and its label.
    pub active: String,
    pub on_active: String,
    /// `visited` nodes and their labels.
    pub visited: String,
    pub on_visited: String,
    /// Chart series without their own `color`, in order.
    pub series: Vec<String>,
}

#[cfg(feature = "visual")]
impl Default for VisualPalette {
    fn default() -> Self {
        let own = |c: &str| c.to_owned();
        Self {
            background: own("#ffffff"),
            text: own("#1d1b20"),
            muted: own("#49454f"),
            grid: own("#e3e1e7"),
            line: own("#79747e"),
            edge: own("#667085"),
            node: own("#f4f7fb"),
            outline: own("#386a57"),
            on_node: own("#20252d"),
            active: own("#ffb367"),
            on_active: own("#20252d"),
            visited: own("#153d4b"),
            on_visited: own("#f1faff"),
            series: ["#6750a4", "#006a6a", "#b3261e", "#7d5700", "#3f6374"].map(own).to_vec(),
        }
    }
}

/// Draws an `smd-chart`, `smd-tree` or `smd-diagram` block as a
/// self-contained SVG, the same picture every platform and export shows.
#[cfg(feature = "visual")]
pub fn render_visual_block(kind: &str, source: &str) -> anyhow::Result<String> {
    render_visual_block_with(kind, source, &VisualPalette::default())
}

/// `render_visual_block` in the given colours.
#[cfg(feature = "visual")]
pub fn render_visual_block_with(kind: &str, source: &str, palette: &VisualPalette) -> anyhow::Result<String> {
    match kind {
        "smd-chart" => chart::render_svg_with(source, palette).and_then(|svg| diagram::validate_svg(&svg)),
        "smd-tree" | "smd-diagram" => diagram::render_vector_block_with(kind, source, palette),
        _ => anyhow::bail!("Unsupported visual block"),
    }
}
pub mod repair;
pub mod editing;
pub mod steps;
pub use steps::{parse_steps, step_images, Step, StepDeck, StepImage};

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
    /// For a picture inside a link (a YouTube card), where the link goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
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
    /// Byte offset in the note where the block's first content starts, for
    /// mapping between source and rendered positions (split scroll sync).
    #[serde(skip)]
    pub source_start: Option<usize>,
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
    /// Source byte offset of the event being read.
    at: usize,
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
            // `<br>` is a line break, also inside table cells and between
            // formulas, where Markdown has no other way to write one.
            Event::Html(text) | Event::InlineHtml(text) if is_line_break(&text) => {
                self.push("\n", RunKind::Text, None)
            }
            Event::Html(text) | Event::InlineHtml(text)
                if !text.trim_start().starts_with("<!--") =>
            {
                self.push(&text, RunKind::Text, None);
            }
            Event::Rule => {
                self.flush();
                self.current.kind = BlockKind::Rule;
                self.current.source_start = Some(self.at);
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
        if self.current.runs.is_empty() {
            self.current.source_start.get_or_insert(self.at);
        }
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
            link: if kind == RunKind::Image { self.link.clone() } else { None },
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
                    self.current.language =
                        fence_language(info.split_whitespace().next().unwrap_or_default());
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

/// `<br>`, `<br/>` or `<br />`, in any case.
pub fn is_line_break(html: &str) -> bool {
    let tag = html.trim().to_ascii_lowercase();
    let Some(rest) = tag.strip_prefix("<br") else { return false };
    let rest = rest.trim_end_matches('>').trim_end_matches('/').trim();
    rest.is_empty() && tag.ends_with('>')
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

/// The leading YAML body, recognized with the same parser as the reader.
pub fn yaml_metadata(source: &str) -> Option<&str> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if !source.starts_with("---") {
        return None;
    }
    let (event, range) = Parser::new_ext(source, markdown_options())
        .into_offset_iter()
        .next()?;
    if !matches!(
        event,
        Event::Start(Tag::MetadataBlock(pulldown_cmark::MetadataBlockKind::YamlStyle))
    ) {
        return None;
    }
    let (_, body) = source[range].trim_end().split_once('\n')?;
    let (body, _) = body.rsplit_once('\n').unwrap_or(("", body));
    Some(body.trim_end_matches('\r'))
}

pub fn link_at(source: &str, character: i32) -> Option<String> {
    let (offset, _) = source
        .char_indices()
        .nth(usize::try_from(character).ok()?)?;
    Prepared::new(source)
        .events()
        .find_map(|(event, span)| match event {
            Event::Start(Tag::Link { dest_url, .. }) if span.contains(&offset) => {
                Some(dest_url.into_string())
            }
            _ => None,
        })
}

/// What a right-click on character `character` of `source` can copy as a
/// whole: the code block or the formula it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Copyable {
    /// A fenced or indented code block's text (without the fences).
    Code(String),
    /// A formula's TeX (without its delimiters); `display` for a block.
    Math { tex: String, display: bool },
}

pub fn copyable_at(source: &str, character: i32) -> Option<Copyable> {
    let offset = match usize::try_from(character).ok()? {
        at if at >= source.chars().count() => source.len(),
        at => source.char_indices().nth(at)?.0,
    };
    let prepared = Prepared::new(source);
    let mut code: Option<String> = None;
    for (event, span) in prepared.events() {
        match event {
            Event::Start(Tag::CodeBlock(_)) if span.contains(&offset) || span.end == offset => {
                code = Some(String::new());
            }
            Event::Text(text) if code.is_some() => code.as_mut().unwrap().push_str(&text),
            Event::End(TagEnd::CodeBlock) if code.is_some() => {
                let mut text = code.take().unwrap();
                if text.ends_with('\n') {
                    text.pop();
                }
                return Some(Copyable::Code(text));
            }
            Event::InlineMath(tex) if span.contains(&offset) => {
                return Some(Copyable::Math { tex: tex.trim().to_owned(), display: false });
            }
            Event::DisplayMath(tex) if span.contains(&offset) || span.end == offset => {
                return Some(Copyable::Math { tex: tex.trim().to_owned(), display: true });
            }
            _ => {}
        }
    }
    None
}

/// Markdown as the parser should read it: a backslash goes where GFM or the
/// wikilink extension would misread the note, and event ranges map back to
/// the untouched source.
pub struct Prepared<'a> {
    text: std::borrow::Cow<'a, str>,
    /// Byte positions in `text` of each inserted backslash.
    inserted: Vec<usize>,
}

impl<'a> Prepared<'a> {
    pub fn new(source: &'a str) -> Self {
        // Same length: offsets into the masked text are source offsets.
        let masked = repair::mask_dollar_runs(source);
        let mut inserts = table_math_pipes(&masked);
        inserts.extend(nested_bracket_pairs(&masked));
        if inserts.is_empty() {
            return Self { text: masked, inserted: Vec::new() };
        }
        let source = masked.as_ref();
        inserts.sort_unstable();
        let mut text = String::with_capacity(source.len() + inserts.len());
        let mut inserted = Vec::with_capacity(inserts.len());
        let mut last = 0;
        for at in inserts {
            text.push_str(&source[last..at]);
            inserted.push(text.len());
            text.push('\\');
            last = at;
        }
        text.push_str(&source[last..]);
        Self { text: text.into(), inserted }
    }

    pub(crate) fn original(&self, offset: usize) -> usize {
        offset - self.inserted.partition_point(|at| *at < offset)
    }

    /// Parser events with ranges in the untouched source.
    pub fn events(&self) -> impl Iterator<Item = (Event<'_>, std::ops::Range<usize>)> {
        Parser::new_ext(&self.text, markdown_options())
            .into_offset_iter()
            .map(|(event, range)| (event, self.original(range.start)..self.original(range.end)))
    }
}

/// The wikilink extension reads `[[4,2],[2,4]]` inside an image's alt text
/// as a link to `4,2],[2,4`. Obsidian targets never contain brackets, so a
/// `[[…]]` holding one is plain nested brackets, as CommonMark allows in
/// link text: escape its outer pair. Code and maths stay untouched.
fn nested_bracket_pairs(input: &str) -> Vec<usize> {
    let bytes = input.as_bytes();
    let mut candidates = Vec::new();
    let mut at = 0;
    while let Some(found) = input[at..].find("[[") {
        let open = at + found;
        at = open + 2;
        if open > 0 && bytes[open - 1] == b'\\' {
            continue;
        }
        let line_end = input[open..].find('\n').map_or(input.len(), |end| open + end);
        let Some(close) = input[open + 2..line_end].find("]]").map(|end| open + 2 + end) else { continue };
        if !input[open + 2..close].contains(['[', ']']) {
            continue;
        }
        // The `]` that balances the outer `[`.
        let mut depth = 0usize;
        let mut index = open;
        let mut matched = None;
        while index < line_end {
            match bytes[index] {
                b'\\' => index += 1,
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        matched = Some(index);
                        break;
                    }
                }
                _ => {}
            }
            index += 1;
        }
        if let Some(matched) = matched {
            candidates.push((open, matched));
            at = matched + 1;
        }
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    let options = Options::ENABLE_MATH | Options::ENABLE_TABLES;
    let protected: Vec<_> = Parser::new_ext(input, options)
        .into_offset_iter()
        .filter(|(event, _)| {
            matches!(
                event,
                Event::Code(_)
                    | Event::InlineMath(_)
                    | Event::DisplayMath(_)
                    | Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
                    | Event::InlineHtml(_)
            )
        })
        .map(|(_, range)| range)
        .collect();
    candidates
        .into_iter()
        .filter(|(open, _)| !protected.iter().any(|range| range.contains(open)))
        .flat_map(|(open, close)| [open, close])
        .collect()
}

/// GFM splits table cells at every unescaped `|`, even inside `$…$`, so
/// `$|x(t)|^2$` in a table breaks the row apart. Escape those pipes the way
/// the PDF typesetter does: the source positions that need a backslash.
fn table_math_pipes(input: &str) -> Vec<usize> {
    if !input.contains('|') || !input.contains('$') {
        return Vec::new();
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
        return Vec::new();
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
    inserts
}

fn parse_presentation(source: &str, callouts: bool) -> Vec<Block> {
    let prepared = Prepared::new(source);
    let mut reader = Reader::default();
    let mut metadata = false;
    let mut open_callout: Option<(usize, String, bool)> = None;
    for (event, span) in prepared.events() {
        reader.at = span.start;
        match event {
            Event::Start(Tag::MetadataBlock(_)) => metadata = true,
            Event::End(TagEnd::MetadataBlock(_)) => metadata = false,
            _ if metadata => {}
            Event::Start(tag @ Tag::Heading { .. }) if callouts => {
                reader.start(tag);
                reader.current.heading_source = Some(span.start);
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
mod copyable_tests {
    use super::*;

    #[test]
    fn code_blocks_and_formulas_are_found_under_a_point() {
        let note = "Text $a+b$ here.\n\n```rust\nfn main() {}\nlet x = 1;\n```\n\n$$\n\\int_0^1 x\\,dx\n$$\n";
        let at = |needle: &str| note[..note.find(needle).unwrap()].chars().count() as i32;
        assert_eq!(copyable_at(note, at("fn main")), Some(Copyable::Code("fn main() {}\nlet x = 1;".into())));
        assert_eq!(copyable_at(note, at("a+b")), Some(Copyable::Math { tex: "a+b".into(), display: false }));
        assert_eq!(copyable_at(note, at("\\int")), Some(Copyable::Math { tex: "\\int_0^1 x\\,dx".into(), display: true }));
        assert_eq!(copyable_at(note, at("here")), None);
    }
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
        assert!(Prepared::new("no table $|x|$").inserted.is_empty());
    }

    #[test]
    fn bare_absolute_value_bars_in_table_cells_stay_maths() {
        // Same fixture as the PDF regression: GTK and Android read these runs.
        let note = "Before $|t|$ after.\n\n| Expression | Meaning |\n|---|---|\n| $|t|$ | exact case |\n| $\\|t\\|$ | escaped bars |\n| $\\lvert t\\rvert$ | named delimiters |\n| $e^{-a|t|}$ | expression with bars |\n| $2|t|$ | number then bars |\n| $\\vert t\\vert$ | named bars |\n";
        let blocks = rich_presentation(note);
        let math: Vec<_> = blocks
            .iter()
            .flat_map(|block| block.runs.iter())
            .filter(|run| run.kind == RunKind::Math)
            .map(|run| run.text.as_str())
            .collect();
        for expected in ["|t|", "\\lvert t\\rvert", "e^{-a|t|}", "2|t|", "\\vert t\\vert"] {
            assert!(math.contains(&expected), "{expected} missing from {math:?}");
        }
        assert!(math.iter().filter(|tex| **tex == "|t|").count() >= 2, "{math:?}");
        let text: String = blocks.iter().flat_map(|block| &block.runs).filter(|run| run.kind == RunKind::Text).map(|run| run.text.as_str()).collect();
        assert!(!text.contains('$') && !text.contains("vert"), "{text}");
        assert!(text.contains("number then bars"), "{text}");
    }

    #[test]
    fn line_breaks_in_table_cells_split_formulas_onto_lines() {
        // SNS notes §2.2: two formulas in one cell, one per line.
        let note = "| Kind | Form |\n|---|---|\n| Finite | $y(t) = \\int_{t-T}^t x(\\tau)d\\tau$<br>$y[n] = \\sum_{k=0}^M b_k x[n-k]$ |\n| Text | one<br/>two<BR />three |\n";
        let blocks = rich_presentation(note);
        let row = &blocks[1].runs;
        let kinds: Vec<_> = row.iter().map(|run| (run.kind == RunKind::Math, run.text.as_str())).collect();
        let math = row.iter().filter(|run| run.kind == RunKind::Math).count();
        assert_eq!(math, 2, "{kinds:?}");
        assert!(row.iter().all(|run| !run.text.contains("<br")), "{kinds:?}");
        assert!(row.iter().any(|run| run.kind == RunKind::Text && run.text == "\n"), "{kinds:?}");
        let text: String = blocks[2].runs.iter().map(|run| run.text.as_str()).collect();
        assert!(text.ends_with("one\ntwo\nthree"), "{text:?}");
        assert!(is_line_break("<br>") && is_line_break("<BR/>") && is_line_break("<br />"));
        assert!(!is_line_break("<brand>") && !is_line_break("<b>"));
    }

    #[test]
    fn pictures_keep_their_link_and_blocks_their_source_start() {
        let note = "Intro\n\n[![Talk](https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg)](https://youtu.be/dQw4w9WgXcQ?t=42)\n\n![Plain](a.png)\n";
        let blocks = rich_presentation(note);
        let pictures: Vec<_> = blocks.iter().flat_map(|block| &block.runs).filter(|run| run.kind == RunKind::Image).collect();
        assert_eq!(pictures[0].link.as_deref(), Some("https://youtu.be/dQw4w9WgXcQ?t=42"));
        assert_eq!(pictures[1].link, None);
        let starts: Vec<_> = blocks.iter().map(|block| block.source_start).collect();
        assert_eq!(starts, vec![Some(0), note.find("![Talk"), note.find("![Plain")]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_brackets_in_alt_text_are_not_wikilinks() {
        let note = "![PCA for S = [[4,2],[2,4]]](assets/pca-proj.svg)\n\n[[Real note]] and `[[a],[b]]` and $[[1],[2]]$\n\n![a \\[b\\]](x.svg)[[Next]]\n";
        let blocks = presentation(note);
        let image = &blocks[0].runs[0];
        assert!(image.kind == RunKind::Image);
        assert_eq!(image.target.as_deref(), Some("assets/pca-proj.svg"));
        assert_eq!(image.text, "PCA for S = [[4,2],[2,4]]");
        let runs = &blocks[1].runs;
        assert_eq!(runs[0].target.as_deref(), Some("Real note"), "{:?}", runs.iter().map(|r| &r.text).collect::<Vec<_>>());
        assert!(runs.iter().any(|run| run.kind == RunKind::Code && run.text == "[[a],[b]]"));
        assert!(runs.iter().any(|run| run.kind == RunKind::Math && run.text == "[[1],[2]]"));
        assert_eq!(blocks[2].runs[0].text, "a [b]");
        assert!(blocks[2].runs.iter().any(|run| run.target.as_deref() == Some("Next")));
        let images: Vec<_> = live_elements(note)
            .into_iter()
            .filter_map(|(range, element)| match element {
                LiveElement::Image { target, .. } => Some((range, target)),
                _ => None,
            })
            .collect();
        let first = note.split('\n').next().unwrap();
        assert_eq!(images[0], (0..first.chars().count() as i32, "assets/pca-proj.svg".into()));
        assert_eq!(link_at(note, note.find("Real").unwrap() as i32).as_deref(), Some("Real note"));
    }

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

/// A fence's language with Reze's own names read as the original ones:
/// `reze-steps`, `reze-tree`, `reze-chart`… are `smd-steps`, `smd-tree`,
/// `smd-chart`…, so notes may use either. Other languages are unchanged.
pub fn fence_language(token: &str) -> String {
    match token.get(..5) {
        Some(prefix) if prefix.eq_ignore_ascii_case("reze-") => {
            format!("smd-{}", token[5..].to_ascii_lowercase())
        }
        _ => token.to_owned(),
    }
}

#[cfg(test)]
mod fence_language_tests {
    use super::fence_language;

    #[test]
    fn reze_names_read_as_the_original_ones() {
        assert_eq!(fence_language("reze-steps"), "smd-steps");
        assert_eq!(fence_language("Reze-Tree"), "smd-tree");
        assert_eq!(fence_language("smd-steps"), "smd-steps");
        assert_eq!(fence_language("Python"), "Python");
        assert_eq!(fence_language("rez"), "rez");
    }
}
