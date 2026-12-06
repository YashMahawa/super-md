use smd_document::{Block, BlockKind, Run, RunKind};

pub fn blocks(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    append(markdown, &mut blocks, 0);
    blocks
}

fn append(markdown: &str, output: &mut Vec<Block>, depth: usize) {
    for block in smd_document::rich_presentation(markdown) {
        if depth < 5
            && block.kind == BlockKind::Code
            && matches!(block.language.as_str(), "smd-steps" | "smd-step-grid")
        {
            let body: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            if let Some(deck) = smd_document::parse_steps(&body) {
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
                continue;
            }
        }
        output.push(block);
    }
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
    fn step_projection_keeps_mathematics_in_the_note_flow() {
        let source = "```smd-steps\n# A deck\n## Calculate\n$x^2$\n## Verify\nCheck.\n```";
        let blocks = blocks(source);
        assert_eq!(blocks[0].runs[0].text, "A deck");
        assert_eq!(blocks[1].runs[0].text, "Calculate · 1 / 2");
        assert!(blocks[2].runs.iter().any(|run| run.kind == RunKind::Math));
        assert_eq!(blocks[3].runs[0].text, "Verify · 2 / 2");
    }
}
