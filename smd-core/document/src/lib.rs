//! Markdown presentation data shared by platform widget layers.
//!
//! Runs carry content and semantic styling. Hosts own shaping, selection,
//! scrolling, and input. Presentation is never used as a save format.
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

mod live;
pub use live::{
    live_elements, live_elements_html, live_layout, live_spans, LiveDecoration, LiveElement, LiveSpan, LiveStyle,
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
pub mod html;
pub use html::{Align, Details, ImageSize};
pub mod table_layout;
pub mod steps;
pub mod relink;
pub use steps::{parse_steps, step_images, Step, StepDeck, StepImage};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;
/// `<sub>`, `<sup>` and `<kbd>` from raw HTML (`rich_presentation_html`).
/// A `<kbd>` run is also `RunKind::Code`, so hosts without key caps draw
/// it as inline code.
pub const SUB: u8 = 8;
pub const SUP: u8 = 16;
pub const KBD: u8 = 32;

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
    /// A display equation's number from `\tag{…}` ("(3)"; `\tag*` as
    /// written), drawn at the right margin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The `\label{…}`s of a display equation, as `eq-<label>` anchors.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<String>,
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
    /// A foldable callout (`[!kind]-` or `[!kind]+`, as Obsidian): `Some(false)`
    /// starts folded, `Some(true)` starts open; `None` cannot fold.
    #[serde(skip)]
    pub callout_fold: Option<bool>,
    #[serde(skip)]
    pub table_header: bool,
    #[serde(skip)]
    pub heading_source: Option<usize>,
    /// Byte offset in the note where the block's first content starts, for
    /// mapping between source and rendered positions (split scroll sync).
    #[serde(skip)]
    pub source_start: Option<usize>,
    /// `align="center"`/`"right"` from an HTML `<p>`, `<div>` or `<hN>`
    /// around the block (`rich_presentation_html` only).
    #[serde(skip_serializing_if = "Align::is_start")]
    pub align: Align,
    /// On a `<details>` section's summary block: whether it starts open and
    /// how many following blocks it folds (`rich_presentation_html` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Details>,
    /// `<img width height>` sizes of this block's picture runs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub image_sizes: Vec<ImageSize>,
}

impl Block {
    /// The `<img width height>` size of picture run `run`, if it had one.
    pub fn image_size(&self, run: usize) -> Option<&ImageSize> {
        self.image_sizes.iter().find(|size| size.run == run)
    }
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
    /// Read raw HTML (`rich_presentation_html`); otherwise it stays text.
    html: bool,
    /// The lines of the HTML block being read, with their source offsets.
    html_block: Option<Vec<(String, usize)>>,
    /// Inline HTML elements open in the current block.
    html_inline: Vec<InlineOpen>,
    /// HTML block elements (`<p>`, `<div>`, `<hN>`) open, with their align.
    html_blocks: Vec<(html::Element, Option<Align>)>,
    /// `<details>` open: where its blocks start, its summary block, `open`.
    html_details: Vec<OpenDetails>,
    html_summary: bool,
    /// Whitespace seen in HTML text, written as one space before more text.
    html_space: bool,
    html_trim: bool,
    code: u32,
    kbd: u32,
    sub: u32,
    sup: u32,
}

enum InlineOpen {
    Element(html::Element),
    /// `<a>`, and the link that was in effect before it.
    Link(Option<String>),
}

struct OpenDetails {
    start: usize,
    source: usize,
    summary: Option<usize>,
    open: bool,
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
            Event::Html(text) if self.html_block.is_some() => {
                let at = self.at;
                self.html_block.as_mut().unwrap().push((text.into_string(), at));
            }
            Event::InlineHtml(text) if self.html => self.inline_html(&text),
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
                // A task's box takes its bullet's place ("- [ ] x" is one
                // marker, as Obsidian and Typora show it); a numbered task
                // keeps its number.
                let task = if done { "☑ " } else { "☐ " };
                match self.current.runs.as_mut_slice() {
                    [only] if only.text == "• " => only.text = task.into(),
                    _ => self.push(task, RunKind::Text, None),
                }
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
        if std::mem::take(&mut self.html_trim) {
            if let Some(last) = self.current.runs.last_mut().filter(|run| run.kind == RunKind::Text) {
                let kept = last.text.trim_end_matches(' ').len();
                last.text.truncate(kept);
                if last.text.is_empty() {
                    self.current.runs.pop();
                }
            }
        }
        // Inline HTML never carries past its block (as `</p>` closes `<b>`).
        while let Some(open) = self.html_inline.pop() {
            self.undo_inline(open);
        }
        self.html_space = false;
        if !self.current.runs.is_empty() || self.current.kind == BlockKind::Rule {
            self.output.push(std::mem::take(&mut self.current));
        }
        self.current = Block {
            quote_depth: self.quote_depth,
            list_depth: self.lists.len().min(u8::MAX as usize) as u8,
            align: self.html_blocks.iter().rev().find_map(|(_, align)| *align).unwrap_or_default(),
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
            | if self.strike > 0 { STRIKE } else { 0 }
            | if self.sub > 0 { SUB } else { 0 }
            | if self.sup > 0 { SUP } else { 0 }
            | if self.kbd > 0 { KBD } else { 0 };
        let kind = if kind == RunKind::Text && (self.code > 0 || self.kbd > 0) && text != "\n" {
            RunKind::Code
        } else {
            kind
        };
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
            tag: None,
            anchors: Vec::new(),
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
            Tag::HtmlBlock if self.html => self.html_block = Some(Vec::new()),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::HtmlBlock => {
                if let Some(lines) = self.html_block.take() {
                    self.read_html_block(lines);
                }
                self.flush();
            }
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::CodeBlock
            | TagEnd::Item
            | TagEnd::FootnoteDefinition
            | TagEnd::TableRow => self.flush(),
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

/// Raw HTML (`rich_presentation_html`).
impl Reader {
    /// One inline tag (or comment) inside Markdown text.
    fn inline_html(&mut self, raw: &str) {
        if raw.trim_start().starts_with("<!--") {
            return;
        }
        let supported = html::HtmlTag::parse(raw.trim())
            .and_then(|tag| tag.supported().filter(|element| !element.is_block()).map(|element| (element, tag)));
        match supported {
            Some((element, tag)) => self.html_element(element, &tag, false, raw),
            None => self.push(raw, RunKind::Text, None),
        }
    }

    /// A whole HTML block. With no tag Reze renders, it stays as written
    /// (line by line, as before); otherwise its text flows like a browser's,
    /// whitespace collapsed and unsupported tags left as literal text.
    fn read_html_block(&mut self, lines: Vec<(String, usize)>) {
        let mut joined = String::new();
        let mut starts = Vec::with_capacity(lines.len());
        for (line, at) in &lines {
            starts.push((joined.len(), *at));
            joined.push_str(line);
        }
        if !html::has_supported_tag(&joined) {
            for (line, at) in lines {
                self.at = at;
                if is_line_break(&line) {
                    self.push("\n", RunKind::Text, None);
                } else if !line.trim_start().starts_with("<!--") {
                    self.push(&line, RunKind::Text, None);
                }
            }
            return;
        }
        let source = |local: usize| {
            let index = starts.partition_point(|(start, _)| *start <= local).saturating_sub(1);
            starts.get(index).map_or(0, |(start, at)| at + (local - start))
        };
        for (range, token) in html::tokens(&joined) {
            self.at = source(range.start);
            match token {
                html::Token::Text(text) => self.html_text(text, true),
                html::Token::Comment(_) => {}
                html::Token::Unfinished(raw) => {
                    if !raw.starts_with("<!--") {
                        self.html_text(raw, false);
                    }
                }
                html::Token::Tag(raw) => {
                    match html::HtmlTag::parse(raw).and_then(|tag| tag.supported().map(|element| (element, tag))) {
                        Some((element, tag)) => self.html_element(element, &tag, true, raw),
                        None => self.html_text(raw, false),
                    }
                }
            }
        }
    }

    /// Text in an HTML block: entities decoded, whitespace runs one space,
    /// none at a block's or line's start.
    fn html_text(&mut self, raw: &str, decode: bool) {
        let text = if decode { html::decode_entities(raw) } else { raw.into() };
        let mut out = String::with_capacity(text.len());
        for character in text.chars() {
            if matches!(character, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                self.html_space = true;
                continue;
            }
            if std::mem::take(&mut self.html_space) && (!out.is_empty() || self.mid_line()) {
                out.push(' ');
            }
            out.push(character);
        }
        if !out.is_empty() {
            self.html_trim = true;
            self.push(&out, RunKind::Text, None);
        }
    }

    /// Whether the block has text on its current line (a space may follow).
    fn mid_line(&self) -> bool {
        self.current
            .runs
            .last()
            .is_some_and(|run| run.kind != RunKind::Image && !run.text.ends_with(['\n', ' ']))
    }

    /// Whitespace before an inline tag stays a space (`a <b>b</b>`).
    fn html_space_out(&mut self) {
        if std::mem::take(&mut self.html_space) && self.mid_line() {
            self.push(" ", RunKind::Text, None);
        }
    }

    fn html_element(&mut self, element: html::Element, tag: &html::HtmlTag, block: bool, raw: &str) {
        use html::Element as E;
        let literal = |reader: &mut Self| {
            if block {
                reader.html_text(raw, false);
            } else {
                reader.push(raw, RunKind::Text, None);
            }
        };
        match (element, tag.closing) {
            (E::Break, _) => {
                self.html_space = false;
                self.push("\n", RunKind::Text, None);
            }
            (E::Image, _) => {
                if self.image.is_some() {
                    return;
                }
                self.html_space_out();
                let source = tag.attribute("src").unwrap_or_default().trim().to_owned();
                let alt = tag.attribute("alt").or_else(|| tag.attribute("title")).unwrap_or_default().to_owned();
                self.push(&alt, RunKind::Image, Some(source));
                let (width, height) = (tag.pixels("width"), tag.pixels("height"));
                if width.is_some() || height.is_some() {
                    let run = self.current.runs.len() - 1;
                    self.current.image_sizes.push(ImageSize { run, width, height });
                }
            }
            (E::Source | E::Picture, _) => {}
            (E::Paragraph | E::Div | E::Heading(_), false) => {
                self.html_space = false;
                self.flush();
                self.html_blocks.push((element, tag.align()));
                self.current.align = self.html_blocks.iter().rev().find_map(|(_, align)| *align).unwrap_or_default();
                if let E::Heading(level) = element {
                    self.current.kind = BlockKind::Heading;
                    self.current.level = level;
                    self.current.heading_source = Some(self.at);
                }
            }
            (E::Paragraph | E::Div | E::Heading(_), true) => {
                let Some(index) = self.html_blocks.iter().rposition(|(open, _)| *open == element) else {
                    return literal(self);
                };
                self.html_space = false;
                self.flush();
                self.html_blocks.truncate(index);
                self.current.align = self.html_blocks.iter().rev().find_map(|(_, align)| *align).unwrap_or_default();
            }
            (E::Details, false) => {
                self.html_space = false;
                self.flush();
                self.html_details.push(OpenDetails {
                    start: self.output.len(),
                    source: self.at,
                    summary: None,
                    open: tag.attribute("open").is_some(),
                });
            }
            (E::Details, true) => {
                if self.html_details.is_empty() {
                    return literal(self);
                }
                self.close_details();
            }
            (E::Summary, false) => {
                let Some(open) = self.html_details.last().filter(|open| open.summary.is_none()).map(|open| open.open) else {
                    return literal(self);
                };
                self.html_space = false;
                self.flush();
                self.html_details.last_mut().unwrap().summary = Some(self.output.len());
                self.current.details = Some(Details { open, body: 0 });
                self.current.source_start = Some(self.at);
                self.html_summary = true;
            }
            (E::Summary, true) => {
                if !self.html_summary {
                    return literal(self);
                }
                self.end_summary();
            }
            (_, false) => {
                self.html_space_out();
                match element {
                    E::Link => {
                        let previous = self.link.clone();
                        if let Some(href) = tag.attribute("href").map(str::trim).filter(|href| !href.is_empty()) {
                            self.link = Some(href.to_owned());
                        }
                        self.html_inline.push(InlineOpen::Link(previous));
                        return;
                    }
                    E::Bold => self.bold += 1,
                    E::Italic => self.italic += 1,
                    E::Code => self.code += 1,
                    E::Kbd => self.kbd += 1,
                    E::Sub => self.sub += 1,
                    E::Sup => self.sup += 1,
                    _ => return literal(self),
                }
                self.html_inline.push(InlineOpen::Element(element));
            }
            (_, true) => {
                let found = self.html_inline.iter().rposition(|open| match open {
                    InlineOpen::Link(_) => element == E::Link,
                    InlineOpen::Element(open) => *open == element,
                });
                let Some(index) = found else {
                    return literal(self);
                };
                self.html_space_out();
                while self.html_inline.len() > index {
                    let open = self.html_inline.pop().unwrap();
                    self.undo_inline(open);
                }
            }
        }
    }

    fn undo_inline(&mut self, open: InlineOpen) {
        use html::Element as E;
        match open {
            InlineOpen::Link(previous) => self.link = previous,
            InlineOpen::Element(element) => {
                let counter = match element {
                    E::Bold => &mut self.bold,
                    E::Italic => &mut self.italic,
                    E::Code => &mut self.code,
                    E::Kbd => &mut self.kbd,
                    E::Sub => &mut self.sub,
                    E::Sup => &mut self.sup,
                    _ => return,
                };
                *counter = counter.saturating_sub(1);
            }
        }
    }

    fn end_summary(&mut self) {
        self.html_summary = false;
        self.html_space = false;
        if self.current.details.is_some() && self.current.runs.iter().all(|run| run.text.trim().is_empty()) {
            self.current.runs.clear();
            self.push("Details", RunKind::Text, None);
        }
        self.flush();
    }

    /// `</details>`: the summary learns how many blocks it folds. One that
    /// had no `<summary>` gets GitHub's "Details".
    fn close_details(&mut self) {
        if self.html_summary {
            self.end_summary();
        } else {
            self.html_space = false;
            self.flush();
        }
        let Some(open) = self.html_details.pop() else { return };
        let end = self.output.len();
        match open.summary.filter(|at| self.output.get(*at).is_some_and(|block| block.details.is_some())) {
            Some(at) => self.output[at].details = Some(Details { open: open.open, body: end - at - 1 }),
            None => {
                let summary = Block {
                    quote_depth: self.quote_depth,
                    list_depth: self.lists.len().min(u8::MAX as usize) as u8,
                    runs: vec![Run {
                        text: "Details".into(),
                        kind: RunKind::Text,
                        marks: 0,
                        target: None,
                        source_syntax: None,
                        link: None,
                        tag: None,
                        anchors: Vec::new(),
                    }],
                    details: Some(Details { open: open.open, body: end - open.start }),
                    source_start: Some(open.source),
                    ..Block::default()
                };
                self.output.insert(open.start.min(end), summary);
            }
        }
    }

    /// The note ended inside `<details>`: those sections end with it.
    fn finish_html(&mut self) {
        while !self.html_details.is_empty() {
            self.close_details();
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
    parse_presentation(source, false, false)
}

pub fn rich_presentation(source: &str) -> Vec<Block> {
    parse_presentation(source, true, false)
}

/// `rich_presentation`, with the raw HTML notes use for layout rendered
/// rather than shown as text: `<img>` (with `width`/`height`, see
/// `Block::image_size`), `<a href>`, `<p>`/`<div>`/`<hN>` with `align`
/// (`Block::align`), `<br>`, `<sub>`/`<sup>`/`<kbd>` (marks `SUB`, `SUP`,
/// `KBD`), `<b>`/`<strong>`/`<i>`/`<em>`/`<code>`, `<details>`/`<summary>`
/// (`Block::details`) and `<picture>` (its `<img>`). Any other tag, and any
/// tag with an event handler or a script URL, stays literal text.
pub fn rich_presentation_html(source: &str) -> Vec<Block> {
    parse_presentation(source, true, true)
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

/// The Markdown of the table whose text includes byte `at` of `source`
/// (a row's `Block::source_start`), exactly as written: maths, code and
/// inline marks untouched. A table inside a quote or callout loses only
/// its `>` markers. For copying a table as Markdown.
pub fn table_source(source: &str, at: usize) -> Option<String> {
    let range = Prepared::new(source).events().find_map(|(event, range)| {
        matches!(event, Event::Start(Tag::Table(_))).then_some(range).filter(|range| range.contains(&at))
    })?;
    let text = source.get(range)?.trim_end_matches(['\r', '\n']);
    let lines: Vec<&str> = text
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let line = line.trim_end_matches('\r');
            if index == 0 {
                return line;
            }
            // Quote markers (and the indent before them) of the lines after the first.
            let mut rest = line;
            loop {
                let trimmed = rest.trim_start_matches([' ', '\t']);
                match trimmed.strip_prefix('>') {
                    Some(after) => rest = after.strip_prefix(' ').unwrap_or(after),
                    None => break trimmed,
                }
            }
        })
        .collect();
    Some(lines.join("\n"))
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

fn parse_presentation(source: &str, callouts: bool, html: bool) -> Vec<Block> {
    let prepared = Prepared::new(source);
    let mut reader = Reader { html, ..Reader::default() };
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
                            block.callout_fold = match title.chars().next() {
                                Some('-') => Some(false),
                                Some('+') => Some(true),
                                _ => None,
                            };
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
    reader.finish_html();
    if callouts {
        number_equations(&mut reader.output);
    }
    reader.output
}

/// Whether LaTeX would number this display formula by itself: an
/// unstarred `equation` or `multline`, or an `align`, `gather` or
/// `flalign` of one row, with no `\tag`, `\notag` or `\nonumber`.
/// Numbered formulas count 1, 2, 3… through the note, as in LaTeX.
pub fn numbered_environment(tex: &str) -> bool {
    use std::sync::LazyLock;
    static ONE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\\begin\s*\{(?:equation|multline)\}").unwrap());
    static ROWS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\\begin\s*\{(?:align|gather|flalign)\}").unwrap());
    static OPT_OUT: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\\(?:tag\b|notag\b|nonumber\b)").unwrap());
    if OPT_OUT.is_match(tex) {
        return false;
    }
    ONE.is_match(tex) || ROWS.is_match(tex) && !tex.contains("\\\\")
}

/// `\tag`, `\label`, `\ref` and `\eqref` as MathJax and Obsidian read them:
/// a tagged display equation shows its number at the margin, and a
/// reference in prose becomes a link (`#eq-<label>`) to it.
fn number_equations(blocks: &mut [Block]) {
    let command = regex::Regex::new(r"\\(tag\*?|label)\s*\{([^{}]*)\}").unwrap();
    let mut labels = std::collections::HashMap::new();
    let mut next = 1;
    for block in blocks.iter_mut() {
        for run in block.runs.iter_mut().filter(|run| run.kind == RunKind::DisplayMath) {
            if numbered_environment(&run.text) {
                run.text.push_str(&format!(" \\tag{{{next}}}"));
                next += 1;
            }
            if !run.text.contains("\\tag") && !run.text.contains("\\label") {
                continue;
            }
            let mut tag = None;
            for found in command.captures_iter(&run.text) {
                let value = found[2].trim().to_string();
                if found[1].starts_with("tag") {
                    tag = Some(if &found[1] == "tag*" { value } else { format!("({value})") });
                } else {
                    run.anchors.push(format!("eq-{value}"));
                }
            }
            for anchor in &run.anchors {
                labels.entry(anchor.clone()).or_insert_with(|| tag.clone());
            }
            run.text = command.replace_all(&run.text, "").trim().to_string();
            run.tag = tag;
        }
    }
    if labels.is_empty() {
        return;
    }
    let reference = regex::Regex::new(r"\\(eqref|ref)\s*\{([^{}]*)\}").unwrap();
    for block in blocks.iter_mut() {
        if !block.runs.iter().any(|run| run.kind == RunKind::Text && run.target.is_none() && run.text.contains("ref")) {
            continue;
        }
        let mut runs = Vec::with_capacity(block.runs.len());
        for run in std::mem::take(&mut block.runs) {
            if run.kind != RunKind::Text || run.target.is_some() || !reference.is_match(&run.text) {
                runs.push(run);
                continue;
            }
            let mut last = 0;
            for found in reference.captures_iter(&run.text) {
                let whole = found.get(0).unwrap();
                let anchor = format!("eq-{}", found[2].trim());
                let Some(tag) = labels.get(&anchor) else { continue };
                let number = tag.clone().unwrap_or_else(|| "?".into());
                let shown = if &found[1] == "ref" { number.trim_start_matches('(').trim_end_matches(')').to_string() } else { number };
                if whole.start() > last {
                    runs.push(Run { text: run.text[last..whole.start()].to_string(), ..run.clone() });
                }
                runs.push(Run { text: shown, target: Some(format!("#{anchor}")), ..run.clone() });
                last = whole.end();
            }
            if last < run.text.len() {
                runs.push(Run { text: run.text[last..].to_string(), ..run });
            }
        }
        block.runs = runs;
    }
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

#[cfg(test)]
mod html_tests {
    use super::*;

    fn text(block: &Block) -> String {
        block.runs.iter().map(|run| run.text.as_str()).collect()
    }

    #[test]
    fn readme_top_block_renders_like_github() {
        // The top of Reze's README (2026-12-10), as GitHub shows it.
        let top = r##"<p align="center">
  <img src="docs/assets/reze-logo.svg" width="112" height="112" alt="Reze logo">
</p>

<h1 align="center">Reze</h1>

<p align="center">
  Beautiful, fast native Markdown notes for LaTeX, diagrams and step-by-step explanations.<br>
  Material 3 Expressive design on every system, no web engine underneath. Free and open source.<br>
  <sub>Reze was previously named Super MD.</sub>
</p>

<p align="center">
  <a href="https://reze.vexlor.dev">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#benchmarks-vs-obsidian">Benchmarks</a> ·
  <a href="docs/AUTHORING.md">Authoring guide</a> ·
  <a href="#build-and-contribute">Build from source</a> ·
  <a href="LICENSE">MIT License</a>
</p>

"##;
        let blocks = rich_presentation_html(top);
        // Logo: one centred picture with its size and alt.
        let logo = &blocks[0];
        assert_eq!(logo.align, Align::Center);
        assert_eq!(logo.runs.len(), 1, "{:?}", logo.runs.iter().map(|r| &r.text).collect::<Vec<_>>());
        assert!(logo.runs[0].kind == RunKind::Image);
        assert_eq!(logo.runs[0].target.as_deref(), Some("docs/assets/reze-logo.svg"));
        assert_eq!(logo.runs[0].text, "Reze logo");
        assert_eq!(logo.image_size(0), Some(&ImageSize { run: 0, width: Some(112), height: Some(112) }));
        // Title: a centred heading the outline can find.
        let title = &blocks[1];
        assert!(title.kind == BlockKind::Heading && title.level == 1 && title.align == Align::Center);
        assert_eq!(text(title), "Reze");
        assert_eq!(title.heading_source, top.find("<h1"));
        // Tagline: three lines, the last in subscript, no tag text.
        let tagline = &blocks[2];
        assert_eq!(tagline.align, Align::Center);
        let lines = text(tagline);
        assert!(lines.starts_with("Beautiful, fast native Markdown notes for LaTeX"), "{lines:?}");
        assert_eq!(lines.matches('\n').count(), 2, "{lines:?}");
        assert!(!lines.contains('<') && !lines.contains("  "), "{lines:?}");
        let sub = tagline.runs.last().unwrap();
        assert_eq!((sub.text.as_str(), sub.marks), ("Reze was previously named Super MD.", SUB));
        // Links row: link runs separated by " · ".
        let links = &blocks[3];
        assert_eq!(links.align, Align::Center);
        let targets: Vec<_> = links.runs.iter().filter_map(|run| run.target.as_deref()).collect();
        assert_eq!(targets[0], "https://reze.vexlor.dev");
        assert!(targets.contains(&"#install") && targets.contains(&"LICENSE"));
        assert!(links.runs.iter().any(|run| run.target.is_none() && run.text == " · "), "{:?}", links.runs.iter().map(|r| &r.text).collect::<Vec<_>>());
        assert!(!text(links).contains('<'));
        assert_eq!(blocks.len(), 4);
    }

    #[test]
    fn picture_shows_its_img_and_drops_sources() {
        let note = "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"dark.webp\">\n  <img src=\"light.webp\" width=\"100%\" alt=\"Shot\">\n</picture>\n";
        let blocks = rich_presentation_html(note);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].runs.len(), 1);
        assert_eq!(blocks[0].runs[0].target.as_deref(), Some("light.webp"));
        assert!(blocks[0].image_sizes.is_empty(), "percentages are left to the host");
    }

    #[test]
    fn inline_tags_mark_runs_inside_markdown() {
        let note = "H<sub>2</sub>O and x<sup>2</sup>, <b>bold **both**</b>, <em>it</em>, <kbd>Ctrl</kbd>+<kbd>C</kbd>, <code>a<b</code>, <a href=\"https://e.com\">site</a>.\n";
        let blocks = rich_presentation_html(note);
        let runs = &blocks[0].runs;
        let find = |needle: &str| runs.iter().find(|run| run.text == needle).unwrap_or_else(|| panic!("{needle} in {:?}", runs.iter().map(|r| &r.text).collect::<Vec<_>>()));
        assert_eq!(find("2").marks & (SUB | SUP), SUB);
        assert_eq!(runs.iter().filter(|run| run.text == "2").nth(1).unwrap().marks, SUP);
        assert_eq!(find("bold both").marks, BOLD);
        let code: String = runs.iter().filter(|run| run.kind == RunKind::Code && run.marks == 0).map(|run| run.text.as_str()).collect();
        assert_eq!(code, "a<b");
        assert_eq!(find("it").marks, ITALIC);
        let ctrl = find("Ctrl");
        assert!(ctrl.kind == RunKind::Code && ctrl.marks == KBD);
        assert_eq!(find("site").target.as_deref(), Some("https://e.com"));
        assert!(!runs.iter().any(|run| run.text.contains("<sub>") || run.text.contains("</b>")));
        // Plain rich_presentation is unchanged: the tags stay text.
        let plain: String = rich_presentation(note)[0].runs.iter().map(|run| run.text.as_str()).collect();
        assert!(plain.contains("<sub>2</sub>"));
    }

    #[test]
    fn risky_and_unknown_html_stays_literal() {
        let note = "Before <span class=x>s</span> <script>alert(1)</script> <a href=\"javascript:alert(1)\">x</a> <img src=a.png onerror=alert(1)> <iframe src=x></iframe>\n\n<p align=center>\n<style>body{}</style> <b>ok</b>\n</p>\n\n<table>\n  <tr><td>cell</td></tr>\n</table>\n";
        let blocks = rich_presentation_html(note);
        let first = text(&blocks[0]);
        for literal in ["<span class=x>", "</span>", "<script>", "</script>", "<a href=\"javascript:alert(1)\">", "</a>", "onerror=alert(1)>", "<iframe src=x>"] {
            assert!(first.contains(literal), "{literal} missing from {first:?}");
        }
        assert!(!blocks[0].runs.iter().any(|run| run.kind == RunKind::Image || run.target.is_some()));
        let centred = &blocks[1];
        assert_eq!(centred.align, Align::Center);
        assert_eq!(text(centred), "<style>body{}</style> ok");
        assert!(centred.runs.iter().any(|run| run.text == "ok" && run.marks == BOLD));
        // A block with no supported tag reads exactly as before.
        let table = &blocks[2];
        assert_eq!(text(table), "<table>\n  <tr><td>cell</td></tr>\n</table>\n");
        assert_eq!(table.align, Align::Start);
    }

    #[test]
    fn details_fold_the_blocks_after_their_summary() {
        let note = "Intro\n\n<details>\n<summary>Show <b>more</b></summary>\n\nHidden **text**.\n\n- one\n- two\n\n</details>\n\n<details open><summary></summary>\nInline body\n</details>\n\n<details>\n\nNo summary\n\n</details>\n\nAfter\n";
        let blocks = rich_presentation_html(note);
        let texts: Vec<_> = blocks.iter().map(text).collect();
        assert_eq!(texts, ["Intro", "Show more", "Hidden text.", "• one", "• two", "Details", "Inline body", "Details", "No summary", "After"]);
        assert_eq!(blocks[1].details, Some(Details { open: false, body: 3 }));
        assert!(blocks[1].runs.iter().any(|run| run.text == "more" && run.marks == BOLD));
        assert_eq!(blocks[5].details, Some(Details { open: true, body: 1 }));
        assert_eq!(blocks[7].details, Some(Details { open: false, body: 1 }));
        assert_eq!(blocks[7].source_start, note.find("<details>\n\nNo"));
        assert!(blocks.iter().filter(|block| block.details.is_none()).all(|block| block.details.is_none()));
        // Nested sections count their inner blocks; an unclosed one runs to the end.
        let nested = rich_presentation_html("<details><summary>Outer</summary>\n\nA\n\n<details><summary>Inner</summary>\n\nB\n\n</details>\n\nC\n\n</details>\n\n<details><summary>Open end</summary>\n\nD\n");
        let texts: Vec<_> = nested.iter().map(text).collect();
        assert_eq!(texts, ["Outer", "A", "Inner", "B", "C", "Open end", "D"]);
        assert_eq!(nested[0].details.unwrap().body, 4);
        assert_eq!(nested[2].details.unwrap().body, 1);
        assert_eq!(nested[5].details.unwrap().body, 1);
    }

    #[test]
    fn centred_divs_reach_markdown_inside_and_stop_at_their_end() {
        let note = "<div align=\"right\">\n\n**Signed**\n\n</div>\n\nAfter\n\n<p>plain <i>p</i></p>\n";
        let blocks = rich_presentation_html(note);
        assert_eq!(text(&blocks[0]), "Signed");
        assert_eq!(blocks[0].align, Align::End);
        assert_eq!(text(&blocks[1]), "After");
        assert_eq!(blocks[1].align, Align::Start);
        assert_eq!(text(&blocks[2]), "plain p");
        assert!(blocks[2].runs.iter().any(|run| run.text == "p" && run.marks == ITALIC));
    }

    #[test]
    fn unclosed_inline_tags_end_with_their_block_and_comments_vanish() {
        let note = "a <b>bold\n\nnext <!-- note --> line <br> two\n\n<p align=center>\n<!-- multi\nline -->\n<img src=\"a.png\" height=40>\n</p>\n";
        let blocks = rich_presentation_html(note);
        assert!(blocks[0].runs.iter().any(|run| run.text == "bold" && run.marks == BOLD));
        assert!(blocks[1].runs.iter().all(|run| run.marks == 0));
        assert_eq!(text(&blocks[1]), "next  line \n two");
        assert_eq!(blocks[2].runs.len(), 1);
        assert_eq!(blocks[2].image_size(0).map(|size| (size.width, size.height)), Some((None, Some(40))));
        assert_eq!(blocks.len(), 3);
    }
}

#[cfg(test)]
mod table_source_tests {
    use super::*;

    #[test]
    fn a_table_copies_as_written() {
        let table = "| Signal | $\\mathcal{F}$ |\n|:---|---:|\n| $e^{-a|t|}$ | **even**, `x|y` <br> [l](u) |";
        let note = format!("Intro\n\n{table}\n\nAfter\n");
        let blocks = rich_presentation(&note);
        let row = blocks.iter().find(|block| block.kind == BlockKind::TableRow && !block.table_header).unwrap();
        assert_eq!(table_source(&note, row.source_start.unwrap()).as_deref(), Some(table));
        assert_eq!(table_source(&note, 0), None);
        let quoted = "> [!note] Title\n> | A | B |\n> |---|---|\n>  | $x$ | 2 |\n";
        let blocks = rich_presentation(quoted);
        let header = blocks.iter().find(|block| block.table_header).unwrap();
        assert_eq!(table_source(quoted, header.source_start.unwrap()).as_deref(), Some("| A | B |\n|---|---|\n| $x$ | 2 |"));
    }

    #[test]
    fn callouts_fold_as_obsidian() {
        let fold = |note: &str| rich_presentation(note).into_iter().find(|b| b.callout_start.is_some()).map(|b| (b.callout_fold, b.runs[0].text.lines().next().unwrap_or("").to_string()));
        assert_eq!(fold("> [!answer]- Show the answer\n> 42\n"), Some((Some(false), "Show the answer".into())));
        assert_eq!(fold("> [!tip]+ Open\n> body\n"), Some((Some(true), "Open".into())));
        assert_eq!(fold("> [!note] Plain\n> body\n"), Some((None, "Plain".into())));
    }

    #[test]
    fn a_task_shows_one_box_in_place_of_its_bullet() {
        let blocks = rich_presentation("- [ ] open\n- [x] done\n- plain\n\n1. [ ] first\n");
        let firsts: Vec<_> = blocks.iter().filter(|b| b.list_depth > 0).map(|b| b.runs[0].text.clone()).collect();
        assert!(firsts[0].starts_with("☐ open"), "{firsts:?}");
        assert!(firsts[1].starts_with("☑ done"), "{firsts:?}");
        assert!(firsts[2].starts_with("• plain"), "{firsts:?}");
        assert!(firsts[3].starts_with("1. ☐ first"), "{firsts:?}");
    }

    #[test]
    fn tagged_equations_number_and_references_link() {
        let note = "See \\eqref{euler} and \\ref{euler}.\n\n$$\ne^{i\\pi}+1=0 \\tag{1} \\label{euler}\n$$\n";
        let blocks = rich_presentation(note);
        let math = blocks.iter().flat_map(|b| &b.runs).find(|r| r.kind == RunKind::DisplayMath).unwrap();
        assert_eq!(math.tag.as_deref(), Some("(1)"));
        assert_eq!(math.anchors, vec!["eq-euler".to_string()]);
        assert!(!math.text.contains("\\tag") && !math.text.contains("\\label"), "{}", math.text);
        let links: Vec<_> = blocks[0].runs.iter().filter(|r| r.target.is_some()).map(|r| (r.text.as_str(), r.target.as_deref().unwrap())).collect();
        assert_eq!(links, vec![("(1)", "#eq-euler"), ("1", "#eq-euler")]);
        assert_eq!(blocks[0].runs.iter().map(|r| r.text.as_str()).collect::<String>(), "See (1) and 1.");
    }

    #[test]
    fn equation_environments_number_themselves_as_in_latex() {
        let note = "See \\eqref{first} and \\ref{third}.\n\n$$\n\\begin{equation}\nE = mc^2 \\label{first}\n\\end{equation}\n$$\n\n$$\n\\begin{equation*}\nx = 1\n\\end{equation*}\n$$\n\n$$\ny = 2 \\tag{A}\n$$\n\n$$\n\\begin{align}\na &= b \\\\\nc &= d\n\\end{align}\n$$\n\n$$\n\\begin{equation}\nz = 3 \\nonumber\n\\end{equation}\n$$\n\n$$\n\\begin{align}\nF &= ma \\label{third}\n\\end{align}\n$$\n";
        let blocks = rich_presentation(note);
        let tags: Vec<_> = blocks.iter().flat_map(|b| &b.runs).filter(|r| r.kind == RunKind::DisplayMath).map(|r| r.tag.clone()).collect();
        // Starred, several rows (numbered per row in LaTeX, not drawn here)
        // and \nonumber get none; \tag keeps its own and takes no number.
        assert_eq!(tags, vec![Some("(1)".into()), None, Some("(A)".into()), None, None, Some("(2)".into())]);
        assert_eq!(blocks[0].runs.iter().map(|r| r.text.as_str()).collect::<String>(), "See (1) and 2.");
    }
}
