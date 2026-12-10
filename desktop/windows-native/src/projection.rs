use smd_document::{Block, BlockKind, Run, RunKind};
use std::collections::BTreeMap;

pub type StepPositions = BTreeMap<usize, usize>;

#[derive(Clone)]
pub struct StepControl {
    pub source: usize,
    pub start: usize,
    pub current: usize,
    pub count: usize,
}

type DeckView<'a> = (&'a StepPositions, &'a mut BTreeMap<usize, StepControl>);

#[cfg(test)]
pub fn blocks(markdown: &str) -> Vec<Block> {
    project(markdown, None)
}

#[cfg(any(windows, test))]
pub fn interactive_blocks(
    markdown: &str,
    positions: &StepPositions,
) -> (Vec<Block>, BTreeMap<usize, StepControl>) {
    let mut controls = BTreeMap::new();
    let blocks = project(markdown, Some((positions, &mut controls)));
    (blocks, controls)
}

fn project(markdown: &str, interactive: Option<DeckView<'_>>) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some(metadata) = smd_document::yaml_metadata(markdown) {
        let lines = metadata.lines().filter(|line| {
            let line = line.trim_start();
            !line.is_empty() && !line.starts_with('#')
        });
        // GTK's properties card: the title first, then each other field
        // as a small-caps key and its value.
        let mut title = None;
        let mut rows = Vec::new();
        for line in lines {
            match line.split_once(':') {
                Some((key, value)) if !line.starts_with([' ', '\t', '-']) => {
                    let value = value.trim().trim_matches(['"', '\'']).to_owned();
                    if key.trim().eq_ignore_ascii_case("title") && title.is_none() {
                        title = Some(value);
                    } else {
                        rows.push(format!("{}   {value}", key.trim().to_uppercase()));
                    }
                }
                // A block list item joins its key's value: TAGS   a, b.
                _ => {
                    let item = line.trim().trim_start_matches('-').trim();
                    match rows.last_mut() {
                        Some(row) if row.ends_with("   ") => row.push_str(item),
                        Some(row) => {
                            row.push_str(", ");
                            row.push_str(item);
                        }
                        None => rows.push(item.to_owned()),
                    }
                }
            }
        }
        let mut text = title.unwrap_or_else(|| "Properties".to_owned());
        for row in rows {
            text.push('\n');
            text.push_str(&row);
        }
        if text.contains('\n') {
            let mut block = label(text, 0);
            block.kind = BlockKind::Paragraph;
            block.source_start = Some(0);
            block.callout_start = Some("properties".into());
            block.callout_end = true;
            blocks.push(block);
        }
    }
    append(markdown, &mut blocks, 0, interactive);
    blocks
}

#[cfg(windows)]
pub fn decks(markdown: &str) -> Vec<smd_document::StepDeck> {
    smd_document::rich_presentation(markdown)
        .iter()
        .filter_map(parse_deck)
        .collect()
}

#[cfg(windows)]
pub fn media_deck(markdown: &str, positions: &StepPositions) -> Option<smd_document::StepDeck> {
    let mut steps = Vec::new();
    for block in interactive_blocks(markdown, positions).0 {
        if block.kind == BlockKind::Code
            && matches!(
                block.language.as_str(),
                "mermaid" | "svg" | "smd-chart" | "smd-tree" | "smd-diagram"
            )
        {
            let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            let longest = source
                .split(|ch| ch != '\x60')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "\x60".repeat(3.max(longest + 1));
            steps.push(smd_document::Step {
                label: format!("{} diagram", block.language),
                body: format!("{fence}{}\n{source}\n{fence}", block.language),
            });
        }
        for run in block.runs {
            if run.kind != RunKind::Image {
                continue;
            }
            if let Some(target) = run.target {
                let label = if run.text.is_empty() {
                    "Image".into()
                } else {
                    run.text
                };
                steps.push(smd_document::Step {
                    label,
                    body: format!("![Image](<{}>)", target.replace('>', "%3E")),
                });
            }
        }
        if steps.len() >= smd_document::steps::MAX_STEPS {
            steps.truncate(smd_document::steps::MAX_STEPS);
            break;
        }
    }
    (!steps.is_empty()).then(|| smd_document::StepDeck {
        title: "Note media".into(),
        intro: String::new(),
        steps,
        json: false,
    })
}

fn parse_deck(block: &Block) -> Option<smd_document::StepDeck> {
    if block.kind != BlockKind::Code
        || !matches!(block.language.as_str(), "smd-steps" | "smd-step-grid")
    {
        return None;
    }
    let body: String = block.runs.iter().map(|run| run.text.as_str()).collect();
    smd_document::parse_steps(&body)
}

#[cfg(windows)]
pub fn deck_at(markdown: &str, key: usize) -> Option<smd_document::StepDeck> {
    smd_document::rich_presentation(markdown)
        .iter()
        .find_map(|block| {
            (block.source_start == Some(key))
                .then(|| parse_deck(block))
                .flatten()
        })
}

fn append(
    markdown: &str,
    output: &mut Vec<Block>,
    depth: usize,
    mut interactive: Option<DeckView<'_>>,
) {
    for block in smd_document::rich_presentation(markdown) {
        if depth < 5 {
            if let Some(deck) = parse_deck(&block) {
                let start = output.len();
                if !deck.title.is_empty() {
                    output.push(label(deck.title, 3));
                }
                append(&deck.intro, output, depth + 1, None);
                let total = deck.steps.len();
                let active = block.source_start.and_then(|source| {
                    let (positions, controls) = interactive.as_mut()?;
                    let current = positions.get(&source).copied().unwrap_or(0).min(total - 1);
                    Some((source, current, &mut **controls))
                });
                if let Some((source, current, controls)) = active {
                    let step = &deck.steps[current];
                    output.push(label(step.label.clone(), 4));
                    append(&step.body, output, depth + 1, None);
                    let mut footer = label(format!("{} / {total}", current + 1), 0);
                    footer.kind = BlockKind::Paragraph;
                    controls.insert(
                        output.len(),
                        StepControl {
                            source,
                            start,
                            current,
                            count: total,
                        },
                    );
                    output.push(footer);
                } else {
                    for (index, step) in deck.steps.into_iter().enumerate() {
                        output.push(label(
                            format!("{} · {} / {total}", step.label, index + 1),
                            4,
                        ));
                        append(&step.body, output, depth + 1, None);
                    }
                }
                // An expanded deck comes from one fenced source block.
                for projected in &mut output[start..] {
                    projected.heading_source = None;
                    projected.source_start = None;
                }
                if let Some(first) = output.get_mut(start) {
                    first.source_start = block.source_start;
                }
                continue;
            }
        }
        output.push(block);
    }
}

#[cfg(any(windows, test))]
pub fn caret_anchors(markdown: &str, blocks: &[Block]) -> Vec<(usize, usize)> {
    let mut anchors: Vec<_> = blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let offset = block.heading_source.or(block.source_start)?;
            markdown.is_char_boundary(offset).then_some((offset, index))
        })
        .collect();
    anchors.sort_unstable();
    let mut byte = 0;
    let mut units = 0;
    for (offset, _) in &mut anchors {
        let segment = &markdown[byte..*offset];
        units += segment
            .char_indices()
            .map(|(index, ch)| {
                if ch == '\r' && markdown.as_bytes().get(byte + index + 1) == Some(&b'\n') {
                    0
                } else {
                    ch.len_utf16()
                }
            })
            .sum::<usize>();
        byte = *offset;
        *offset = units;
    }
    anchors
}

fn label(text: String, level: u8) -> Block {
    Block {
        kind: BlockKind::Heading,
        level,
        runs: vec![Run {
            text,
            kind: RunKind::Text,
            marks: 0,
            target: None,
            source_syntax: None,
            link: None,
            tag: None,
            anchors: Vec::new(),
        }],
        ..Block::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_anchors_use_rich_edit_utf16_and_paragraph_offsets() {
        let source = "é 😀\r\n# Next";
        let blocks = [
            Block {
                source_start: Some(0),
                ..Block::default()
            },
            Block {
                heading_source: source.find('#'),
                ..Block::default()
            },
            Block {
                source_start: source.find("Next"),
                ..Block::default()
            },
        ];
        assert_eq!(caret_anchors(source, &blocks), [(0, 0), (5, 1), (7, 2)]);
    }

    #[test]
    fn properties_preserve_order_and_multiline_values() {
        let blocks = blocks("---\r\ntitle: Example\r\ntags:\r\n  - first\r\n---\r\n# Note");
        assert_eq!(
            blocks[0].runs[0].text,
            "Example\nTAGS   first"
        );
        assert_eq!(blocks[1].runs[0].text, "Note");
    }

    #[test]
    fn inline_step_navigation_keeps_one_step_and_its_source_anchor() {
        let source = "```smd-steps\n# A deck\n## Calculate\n$x^2$\n## Verify\nCheck.\n```";
        let (blocks, controls) = interactive_blocks(source, &StepPositions::new());
        let control = &controls[&3];
        assert_eq!(control.start, 0);
        assert_eq!(control.count, 2);
        assert!(blocks[2].runs.iter().any(|run| run.kind == RunKind::Math));
        assert_eq!(blocks[3].runs[0].text, "1 / 2");
        let (blocks, _) = interactive_blocks(source, &StepPositions::from([(control.source, 1)]));
        assert_eq!(blocks[1].runs[0].text, "Verify");
        assert_eq!(blocks[3].runs[0].text, "2 / 2");
    }

    #[test]
    fn step_projection_keeps_mathematics_in_the_note_flow() {
        let source = "```smd-steps\n# A deck\n## Calculate\n$x^2$\n## Verify\nCheck.\n```";
        let blocks = blocks(source);
        assert_eq!(blocks[0].runs[0].text, "A deck");
        assert_eq!(blocks[1].runs[0].text, "Calculate · 1 / 2");
        assert!(blocks[2].runs.iter().any(|run| run.kind == RunKind::Math));
        assert_eq!(blocks[3].runs[0].text, "Verify · 2 / 2");
    }
}
