use smd_document::{Block, BlockKind, Run, RunKind};

pub fn blocks(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some(metadata) = smd_document::yaml_metadata(markdown) {
        let lines = metadata.lines().filter(|line| {
            let line = line.trim_start();
            !line.is_empty() && !line.starts_with('#')
        });
        let mut text = String::from("Properties");
        for line in lines {
            text.push('\n');
            text.push_str(line);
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
    append(markdown, &mut blocks, 0);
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
pub fn media_deck(markdown: &str) -> Option<smd_document::StepDeck> {
    let mut steps = Vec::new();
    for block in blocks(markdown) {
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

fn append(markdown: &str, output: &mut Vec<Block>, depth: usize) {
    for block in smd_document::rich_presentation(markdown) {
        if depth < 5 {
            if let Some(deck) = parse_deck(&block) {
                let start = output.len();
                if !deck.title.is_empty() {
                    output.push(label(deck.title, 3));
                }
                append(&deck.intro, output, depth + 1);
                let total = deck.steps.len();
                for (index, step) in deck.steps.into_iter().enumerate() {
                    output.push(label(
                        format!("{} · {} / {total}", step.label, index + 1),
                        4,
                    ));
                    append(&step.body, output, depth + 1);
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
            "Properties\ntitle: Example\ntags:\n  - first"
        );
        assert_eq!(blocks[1].runs[0].text, "Note");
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
