//! Step decks (`smd-steps` fenced blocks), shared by every reader and export.
//!
//! Two spellings are accepted:
//!
//! * **Markdown** (preferred): an optional `# Deck title` line, then one
//!   `## Step label` heading per step. Everything up to the next step
//!   heading is that step's Markdown body: paragraphs, lists, code, maths,
//!   images and GIFs, tables, diagrams. Headings inside nested code fences
//!   do not start steps. Text between the title and the first step is an
//!   introduction shown under the title.
//! * **JSON** (earlier notes): `{"title", "steps": [{"label", "image",
//!   "description", "markdown", "alt", "diagram", "chart"}]}`. Each step is
//!   turned into the same Markdown body, so descriptions now render maths
//!   and emphasis too.
use serde_json::Value;

/// Hard limits keep a hostile or broken block from freezing a reader.
const MAX_SOURCE: usize = 480_000;
pub const MAX_STEPS: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepDeck {
    /// Empty when the deck has no title.
    pub title: String,
    /// Markdown shown under the title, before the first step.
    pub intro: String,
    pub steps: Vec<Step>,
    /// Written in the earlier JSON form.
    pub json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub label: String,
    /// The step's content as Markdown.
    pub body: String,
}

/// The deck in `source` (the block's body), or `None` when it is not a
/// valid deck. A Markdown deck needs at least one step; a JSON deck keeps
/// its original 2–40 step rule so old notes read exactly as before.
pub fn parse_steps(source: &str) -> Option<StepDeck> {
    if source.len() > MAX_SOURCE {
        return None;
    }
    if source.trim_start().starts_with('{') {
        parse_json(source)
    } else {
        parse_markdown(source)
    }
}

fn parse_json(source: &str) -> Option<StepDeck> {
    let value: Value = serde_json::from_str(source).ok()?;
    let title = value.get("title")?.as_str()?.trim().to_owned();
    let raw = value.get("steps")?.as_array()?;
    if title.is_empty() || title.chars().count() > 480 || !(2..=40).contains(&raw.len()) {
        return None;
    }
    let text = |step: &Value, key: &str| {
        step.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let steps = raw
        .iter()
        .map(|step| {
            let label = text(step, "label")?;
            let mut parts = Vec::new();
            if let Some(image) = text(step, "image") {
                let alt = text(step, "alt").unwrap_or_else(|| label.clone());
                parts.push(format!("![{}](<{}>)", escape_alt(&alt), image.replace('>', "%3E")));
            }
            for key in ["diagram", "chart"] {
                if let Some(object) = step.get(key).filter(|value| value.is_object()) {
                    let language = match key {
                        "chart" => "smd-chart",
                        _ if object.get("values").is_some() => "smd-tree",
                        _ => "smd-diagram",
                    };
                    parts.push(format!("```{language}\n{object}\n```"));
                }
            }
            for key in ["description", "markdown"] {
                if let Some(text) = text(step, key) {
                    parts.push(text);
                }
            }
            Some(Step { label, body: parts.join("\n\n") })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(StepDeck { title, intro: String::new(), steps, json: true })
}

fn escape_alt(alt: &str) -> String {
    alt.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]").replace('\n', " ")
}

/// A fence opener or closer: its character, length and the rest of the line.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let marker = trimmed.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = trimmed.chars().take_while(|c| *c == marker).count();
    (length >= 3).then(|| (marker, length, &trimmed[length..]))
}

/// The text of an ATX heading of exactly `level`, if `line` is one.
fn heading(line: &str, level: usize) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if hashes != level {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    // A closing run of hashes (after a space) is not part of the text.
    let text = rest.trim();
    let stripped = text.trim_end_matches('#');
    Some(if stripped.is_empty() {
        ""
    } else if stripped.ends_with([' ', '\t']) {
        stripped.trim_end()
    } else {
        text
    })
}

fn parse_markdown(source: &str) -> Option<StepDeck> {
    let mut title = String::new();
    let mut intro = String::new();
    let mut steps: Vec<Step> = Vec::new();
    let mut open_fence: Option<(char, usize)> = None;
    let mut seen_content = false;
    for line in source.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if let Some((marker, length)) = open_fence {
            if fence(bare).is_some_and(|(m, l, rest)| m == marker && l >= length && rest.trim().is_empty()) {
                open_fence = None;
            }
        } else if let Some((marker, length, info)) = fence(bare) {
            if marker == '~' || !info.contains('`') {
                open_fence = Some((marker, length));
            }
        } else if let Some(label) = heading(bare, 2) {
            if steps.len() == MAX_STEPS {
                return None;
            }
            steps.push(Step { label: label.to_owned(), body: String::new() });
            seen_content = true;
            continue;
        } else if !seen_content && steps.is_empty() && title.is_empty() {
            if let Some(text) = heading(bare, 1) {
                title = text.to_owned();
                seen_content = true;
                continue;
            }
        }
        if !bare.trim().is_empty() {
            seen_content = true;
        }
        match steps.last_mut() {
            Some(step) => step.body.push_str(line),
            None => intro.push_str(line),
        }
    }
    if steps.is_empty() {
        return None;
    }
    for step in &mut steps {
        step.body = step.body.trim_matches(['\n', '\r']).trim_end().to_owned();
    }
    Some(StepDeck { title, intro: intro.trim().to_owned(), steps, json: false })
}

impl StepDeck {
    /// The label to show for step `index` (counted from 0): its own label,
    /// or "Step N" when the heading was left empty.
    pub fn label(&self, index: usize) -> String {
        match self.steps.get(index) {
            Some(step) if !step.label.is_empty() => step.label.clone(),
            _ => format!("Step {}", index + 1),
        }
    }

    /// The same deck written in the Markdown form (the body of an
    /// `smd-steps` block, without its fence).
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        if !self.title.is_empty() {
            out.push_str(&format!("# {}\n\n", self.title));
        }
        if !self.intro.is_empty() {
            out.push_str(&self.intro);
            out.push_str("\n\n");
        }
        for (index, step) in self.steps.iter().enumerate() {
            out.push_str(&format!("## {}\n", self.label(index)));
            if !step.body.is_empty() {
                out.push('\n');
                out.push_str(&step.body);
                out.push('\n');
            }
            out.push('\n');
        }
        out.trim_end().to_owned()
    }
}

/// The longest backtick run inside `text`, so an enclosing fence can be
/// made longer than any fence a step body contains.
/// An image written inside a Markdown step deck, located in the source.
#[derive(Debug, Clone, PartialEq)]
pub struct StepImage {
    /// The whole `![alt](target)` in the source text given.
    pub range: std::ops::Range<usize>,
    pub target: String,
    pub alt: String,
    pub title: String,
}

/// Images inside the `smd-steps` blocks of `markdown` (Markdown decks, nested
/// decks included), so packers can embed them like top-level images. JSON
/// decks and blocks inside quotes or lists (whose source carries prefixes)
/// are skipped.
pub fn step_images(markdown: &str) -> Vec<StepImage> {
    step_images_at(markdown, 0)
}

fn step_images_at(markdown: &str, depth: usize) -> Vec<StepImage> {
    use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
    let mut found = Vec::new();
    if !markdown.contains("smd-step") {
        return found;
    }
    let prepared = crate::Prepared::new(markdown);
    let mut events = prepared.events();
    let mut deck: Option<(usize, String)> = None;
    let mut in_deck = 0usize;
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                let language = crate::fence_language(info.split_whitespace().next().unwrap_or_default()).to_ascii_lowercase();
                if language == "smd-steps" || language == "smd-step-grid" {
                    in_deck = 1;
                    deck = None;
                }
            }
            Event::Text(text) if in_deck == 1 => {
                match &mut deck {
                    None => deck = Some((range.start, text.to_string())),
                    Some((_, body)) => body.push_str(&text),
                }
            }
            Event::End(TagEnd::CodeBlock) if in_deck == 1 => {
                in_deck = 0;
                let Some((start, body)) = deck.take() else { continue };
                if body.trim_start().starts_with('{') || markdown.get(start..start + body.len()) != Some(body.as_str()) {
                    continue;
                }
                if depth >= crate::MAX_STEP_NESTING_DEPTH {
                    continue;
                }
                for mut image in images_and_steps(&body, depth + 1) {
                    image.range = (image.range.start + start)..(image.range.end + start);
                    found.push(image);
                }
            }
            _ => {}
        }
    }
    found
}

/// Top-level images of a deck body, then those of decks nested in it.
fn images_and_steps(body: &str, depth: usize) -> Vec<StepImage> {
    use pulldown_cmark::{Event, Tag, TagEnd};
    let mut found = Vec::new();
    let prepared = crate::Prepared::new(body);
    let mut events = prepared.events();
    while let Some((event, range)) = events.next() {
        if let Event::Start(Tag::Image { dest_url, title, .. }) = event {
            let mut alt = String::new();
            for (event, _) in events.by_ref() {
                match event {
                    Event::End(TagEnd::Image) => break,
                    Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                    Event::SoftBreak | Event::HardBreak => alt.push(' '),
                    _ => {}
                }
            }
            found.push(StepImage { range, target: dest_url.to_string(), alt, title: title.to_string() });
        }
    }
    drop(events);
    found.extend(step_images_at(body, depth));
    found
}

pub fn fence_for(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_images_inside_markdown_decks_only() {
        let note = "![top](a.png)\n\n````smd-steps\n## One\n\n![Leaf **x**](b.gif \"t\")\n\n```smd-steps\n## Inner\n![c](c.svg)\n```\n````\n\n```smd-steps\n{\"title\":\"J\",\"steps\":[]}\n```\n\n> ```smd-steps\n> ## Q\n> ![q](q.png)\n> ```\n";
        let images = step_images(note);
        let targets: Vec<_> = images.iter().map(|i| i.target.as_str()).collect();
        assert_eq!(targets, ["b.gif", "c.svg"]);
        assert_eq!(&note[images[0].range.clone()], "![Leaf **x**](b.gif \"t\")");
        assert_eq!(images[0].alt, "Leaf x");
        assert_eq!(images[0].title, "t");
        assert_eq!(&note[images[1].range.clone()], "![c](c.svg)");
    }

    #[test]
    fn markdown_decks_split_on_step_headings_but_not_inside_code() {
        let deck = parse_steps(
            "# Heap insertion\n\nWatch 60 rise.\n\n## Before\n\n![Heap](assets/a.svg)\n\nA **valid** heap, $O(1)$.\n\n## Append\n\n```text\n## not a step\n```\n\n- one\n- two\n\n## \n\nUnlabelled.\n",
        )
        .unwrap();
        assert_eq!(deck.title, "Heap insertion");
        assert_eq!(deck.intro, "Watch 60 rise.");
        assert_eq!(deck.steps.len(), 3);
        assert_eq!(deck.steps[0].label, "Before");
        assert!(deck.steps[0].body.starts_with("![Heap](assets/a.svg)"));
        assert!(deck.steps[1].body.contains("## not a step"));
        assert_eq!(deck.label(2), "Step 3");
        assert!(!deck.json);
        // Writing back names unlabelled steps by their number.
        let again = parse_steps(&deck.to_markdown()).unwrap();
        assert_eq!(again.steps.len(), deck.steps.len());
        for (index, step) in again.steps.iter().enumerate() {
            assert_eq!(step.body, deck.steps[index].body);
            assert_eq!(again.label(index), deck.label(index));
        }
    }

    #[test]
    fn titles_are_optional_and_hashes_need_a_space() {
        let deck = parse_steps("## One\nA\n## Two\n#hashtag stays\n### Sub heading stays").unwrap();
        assert!(deck.title.is_empty());
        assert_eq!(deck.steps.len(), 2);
        assert!(deck.steps[1].body.contains("#hashtag stays"));
        assert!(deck.steps[1].body.contains("### Sub heading stays"));
        assert!(parse_steps("Just text\n# Title").is_none());
        assert!(parse_steps("").is_none());
    }

    #[test]
    fn json_decks_stay_valid_and_become_markdown_bodies() {
        let deck = parse_steps(r#"{"title":"T","steps":[{"label":"A","image":"assets/a.svg","description":"x = $1$"},{"label":"B","markdown":"**b**","diagram":{"values":["1"]}}]}"#).unwrap();
        assert!(deck.json);
        assert_eq!(deck.steps[0].body, "![A](<assets/a.svg>)\n\nx = $1$");
        assert!(deck.steps[1].body.starts_with("```smd-tree\n"));
        assert!(deck.steps[1].body.ends_with("**b**"));
        // The earlier rules: a title and 2–40 labelled steps.
        assert!(parse_steps(r#"{"title":"T","steps":[{"label":"A"}]}"#).is_none());
        assert!(parse_steps(r#"{"title":"","steps":[{"label":"A"},{"label":"B"}]}"#).is_none());
        assert!(parse_steps(r#"{"title":"T","steps":[{"label":"A"},{"description":"B"}]}"#).is_none());
    }

    #[test]
    fn long_fences_hold_inner_fences() {
        let deck = parse_steps("## Code\n````md\n```python\n## inside\n```\n````\n## Next\nDone").unwrap();
        assert_eq!(deck.steps.len(), 2);
        assert_eq!(fence_for("```x```"), "````");
        assert_eq!(fence_for("plain"), "```");
    }
}
