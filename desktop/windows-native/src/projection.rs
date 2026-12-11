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
    let base = output.len();
    // Each output block's source block here, and whether it is that block
    // itself (a deck expands to many), to recount `<details>` bodies.
    let mut origins = Vec::new();
    for (source, block) in smd_document::rich_presentation_html(markdown).into_iter().enumerate() {
        let before = output.len();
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
                origins.extend((before..output.len()).map(|_| (source, false)));
                continue;
            }
        }
        output.push(block);
        origins.push((source, true));
    }
    refold(&mut output[base..], &origins);
}

/// Recount each `<details>` summary's body after blocks were expanded or
/// inserted: `origins[i]` is the source block output block `i` came from,
/// and whether it is that block itself (whose `details` counts source blocks).
pub fn refold(blocks: &mut [Block], origins: &[(usize, bool)]) {
    for index in 0..blocks.len().min(origins.len()) {
        let (source, direct) = origins[index];
        let Some(details) = blocks[index].details.as_mut().filter(|_| direct) else {
            continue;
        };
        let last = source + details.body;
        details.body = origins[index + 1..]
            .iter()
            .take_while(|(origin, _)| *origin <= last)
            .count();
    }
}

/// Which blocks a closed `<details>` section hides, and each summary's
/// section number (by order in the note, as GTK counts them) and whether it
/// shows open. `toggled` holds the sections flipped from their default
/// (`<details open>` starts open, others closed).
pub struct Folding {
    pub hidden: Vec<bool>,
    pub summaries: Vec<Option<(usize, bool)>>,
}

pub fn details_folding(blocks: &[Block], toggled: &std::collections::HashSet<usize>) -> Folding {
    let mut hidden = vec![false; blocks.len()];
    let mut summaries = vec![None; blocks.len()];
    let mut seen = 0;
    let mut hidden_until = 0;
    for (index, block) in blocks.iter().enumerate() {
        if index < hidden_until {
            hidden[index] = true;
        }
        let Some(details) = block.details else { continue };
        let open = details.open != toggled.contains(&seen);
        summaries[index] = Some((seen, open));
        seen += 1;
        if !open && index >= hidden_until {
            hidden_until = index + 1 + details.body;
        }
    }
    Folding { hidden, summaries }
}

/// Each block's identity across re-renders: a hash of what it shows plus
/// how many identical blocks come before it, so a block keeps its state
/// (open or folded, the focus ring) when blocks above it change or a
/// Python cell's output is inserted.
pub fn identities(blocks: &[Block]) -> Vec<(u64, u32)> {
    use std::hash::{Hash, Hasher};
    let mut seen: std::collections::HashMap<u64, u32> = std::collections::HashMap::new();
    blocks
        .iter()
        .map(|block| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (block.kind, block.level, block.quote_depth, block.list_depth, &block.language, &block.runs).hash(&mut hasher);
            (&block.callout_start, block.callout_fold, block.details.is_some()).hash(&mut hasher);
            let hash = hasher.finish();
            let count = seen.entry(hash).or_insert(0);
            *count += 1;
            (hash, *count - 1)
        })
        .collect()
}

/// A block Read can fold: a code block or a foldable callout's title.
pub fn foldable(block: &Block) -> bool {
    block.kind == BlockKind::Code || block.callout_start.is_some() && block.callout_fold.is_some()
}

/// Read's folds carried into a re-render: the folded blocks (code and
/// callouts) and the `<details>` sections flipped from their default, by
/// the new blocks' indices and section numbers. Blocks the old render had
/// keep their state; new ones start as written (`[!kind]-` folded).
pub fn carry_folds(
    old: &[Block],
    old_ids: &[(u64, u32)],
    collapsed: &std::collections::HashSet<usize>,
    toggled: &std::collections::HashSet<usize>,
    new: &[Block],
    new_ids: &[(u64, u32)],
) -> (std::collections::HashSet<usize>, std::collections::HashSet<usize>) {
    use std::collections::{HashMap, HashSet};
    let was_folded: HashMap<(u64, u32), bool> = old
        .iter()
        .zip(old_ids)
        .enumerate()
        .filter(|(_, (block, _))| foldable(block))
        .map(|(index, (_, id))| (*id, collapsed.contains(&index)))
        .collect();
    let folded = new
        .iter()
        .zip(new_ids)
        .enumerate()
        .filter(|(_, (block, _))| foldable(block))
        .filter(|(_, (block, id))| was_folded.get(*id).copied().unwrap_or(block.callout_fold == Some(false)))
        .map(|(index, _)| index)
        .collect();
    let old_summaries = details_folding(old, toggled).summaries;
    let flipped: HashSet<(u64, u32)> = old_summaries
        .iter()
        .zip(old_ids)
        .filter_map(|(summary, id)| summary.filter(|(number, _)| toggled.contains(number)).map(|_| *id))
        .collect();
    let new_toggled = details_folding(new, &HashSet::new())
        .summaries
        .iter()
        .zip(new_ids)
        .filter_map(|(summary, id)| summary.filter(|_| flipped.contains(id)).map(|(number, _)| number))
        .collect();
    (folded, new_toggled)
}

/// Where a block's lines sit in their column for `align`, as a fraction of
/// the free width (0 = start, 1 = end).
pub fn align_fraction(align: smd_document::Align) -> f32 {
    match align {
        smd_document::Align::Start => 0.0,
        smd_document::Align::Center => 0.5,
        smd_document::Align::End => 1.0,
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

    fn texts(blocks: &[Block]) -> Vec<String> {
        blocks.iter().map(|block| block.runs.iter().map(|run| run.text.as_str()).collect()).collect()
    }

    #[test]
    fn details_start_closed_and_open_on_toggle() {
        let note = "<details>\n<summary>More</summary>\n\nHidden body\n\n</details>\n\n<details open><summary>Shown</summary>\n\nVisible body\n\n</details>\n\nAfter\n";
        let blocks = blocks(note);
        assert_eq!(texts(&blocks), ["More", "Hidden body", "Shown", "Visible body", "After"]);
        let folding = details_folding(&blocks, &Default::default());
        assert_eq!(folding.hidden, [false, true, false, false, false]);
        assert_eq!(folding.summaries[0], Some((0, false)));
        assert_eq!(folding.summaries[2], Some((1, true)));
        // Toggling flips each section against its default.
        let folding = details_folding(&blocks, &[0, 1].into_iter().collect());
        assert_eq!(folding.hidden, [false, false, false, true, false]);
        assert_eq!(folding.summaries[0], Some((0, true)));
    }

    #[test]
    fn nested_details_hide_with_their_parent() {
        let note = "<details><summary>Outer</summary>\n\nA\n\n<details open><summary>Inner</summary>\n\nB\n\n</details>\n\nC\n\n</details>\n\nD\n";
        let blocks = blocks(note);
        assert_eq!(texts(&blocks), ["Outer", "A", "Inner", "B", "C", "D"]);
        let closed = details_folding(&blocks, &Default::default());
        assert_eq!(closed.hidden, [false, true, true, true, true, false]);
        // Outer open: the inner section is open by default.
        let open = details_folding(&blocks, &[0].into_iter().collect());
        assert_eq!(open.hidden, [false; 6]);
        // Inner closed too: only its body hides.
        let inner = details_folding(&blocks, &[0, 1].into_iter().collect());
        assert_eq!(inner.hidden, [false, false, false, true, false, false]);
    }

    #[test]
    fn details_bodies_count_expanded_decks() {
        let note = "<details><summary>Steps</summary>\n\n```smd-steps\n# A deck\n## Calculate\nOne\n## Verify\nTwo\n```\n\n</details>\n\nAfter\n";
        let blocks = blocks(note);
        let summary = blocks[0].details.expect("summary");
        // The deck became title, two step labels and their bodies.
        assert_eq!(texts(&blocks)[1 + summary.body], "After");
        let folding = details_folding(&blocks, &Default::default());
        assert!(folding.hidden[1..=summary.body].iter().all(|&hidden| hidden));
        assert!(!folding.hidden[1 + summary.body]);
    }

    #[test]
    fn refold_counts_inserted_blocks_in_their_section() {
        let mut blocks: Vec<Block> = (0..4).map(|_| Block::default()).collect();
        blocks[0].details = Some(smd_document::Details { open: false, body: 2 });
        // Source blocks 0, 1, 2 (with an output inserted after it), 3.
        refold(&mut blocks, &[(0, true), (1, true), (2, true), (2, false), (3, true)][..4]);
        assert_eq!(blocks[0].details.unwrap().body, 3);
    }

    #[test]
    fn html_alignment_reaches_read_blocks() {
        let blocks = blocks("<p align=\"center\">Middle</p>\n\n<h2 align=\"right\">End</h2>\n\nPlain\n");
        let aligns: Vec<_> = blocks.iter().map(|block| block.align).collect();
        use smd_document::Align;
        assert_eq!(aligns, [Align::Center, Align::End, Align::Start]);
        assert!(blocks[1].kind == BlockKind::Heading);
        assert_eq!(aligns.into_iter().map(align_fraction).collect::<Vec<_>>(), [0.5, 1.0, 0.0]);
    }

    #[test]
    fn html_runs_carry_marks_links_and_picture_sizes() {
        let blocks = blocks("H<sub>2</sub>O, x<sup>2</sup>, <kbd>Ctrl</kbd> <a href=\"https://example.com\">site</a>\n\n<a href=\"https://x.org\"><img src=\"logo.png\" alt=\"Logo\" width=\"120\"></a>\n");
        let runs = &blocks[0].runs;
        assert!(runs.iter().any(|run| run.text == "2" && run.marks & smd_document::SUB != 0));
        assert!(runs.iter().any(|run| run.text == "2" && run.marks & smd_document::SUP != 0));
        assert!(runs.iter().any(|run| run.text == "Ctrl" && run.kind == RunKind::Code && run.marks & smd_document::KBD != 0));
        assert!(runs.iter().any(|run| run.text == "site" && run.target.as_deref() == Some("https://example.com")));
        let picture = blocks[1].runs.iter().position(|run| run.kind == RunKind::Image).unwrap();
        assert_eq!(blocks[1].runs[picture].link.as_deref(), Some("https://x.org"));
        assert_eq!(blocks[1].image_size(picture).and_then(|size| size.width), Some(120));
    }
}

#[cfg(test)]
mod fold_carry_tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn folds_and_details_survive_blocks_inserted_above() {
        let old = blocks("> [!note]- Folded\n> body\n\n<details><summary>More</summary>\n\nhidden\n\n</details>\n\n```py\nx = 1\n```\n");
        let ids = identities(&old);
        let callout = old.iter().position(|b| b.callout_start.is_some()).unwrap();
        let code = old.iter().position(|b| b.kind == BlockKind::Code).unwrap();
        // The reader opened the callout and the details and folded the code.
        let (folded, toggled) = carry_folds(&[], &[], &HashSet::new(), &HashSet::new(), &old, &ids);
        assert!(folded.contains(&callout) && toggled.is_empty());
        let collapsed: HashSet<usize> = [code].into();
        let opened: HashSet<usize> = [0].into();
        let new = blocks("New line above.\n\nAnother.\n\n> [!note]- Folded\n> body\n\n<details><summary>More</summary>\n\nhidden\n\n</details>\n\n```py\nx = 1\n```\n\n> [!tip]- Fresh\n> b\n");
        let new_ids = identities(&new);
        let (folded, toggled) = carry_folds(&old, &ids, &collapsed, &opened, &new, &new_ids);
        let code = new.iter().position(|b| b.kind == BlockKind::Code).unwrap();
        let fresh = new.iter().rposition(|b| b.callout_start.is_some()).unwrap();
        let note = new.iter().position(|b| b.callout_start.is_some()).unwrap();
        assert!(folded.contains(&code) && folded.contains(&fresh) && !folded.contains(&note), "{folded:?}");
        assert_eq!(toggled, [0].into());
    }
}
