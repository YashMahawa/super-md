//! LaTeX repairs must be a fixed point and must never touch code, diagrams
//! or charts: repairing a repaired note changes nothing, and fenced blocks
//! come through byte for byte.
use smd_document::repair::{apply_repairs, suggest_repairs};

/// Constructs copied from real notes that the repairs have to step around.
const NOTES: &[&str] = &[
    // Tables with maths, escaped bars and absolute values.
    "| Signal | Transform |\n| --- | --- |\n| $e^{-a|t|}$ | $\\frac{2a}{a^2+\\omega^2}$ |\n| $x \\| y$ | \\(\\vert t \\vert\\) |\n",
    // Bare and empty style switches.
    "Before $\\displaystyle$ and {\\bf} then $\\sqrt[]{2}$ and $$\\displaystyle\\sum_{n=0}^{\\infty} a_n$$\n",
    // Chat-style delimiters that the repairs do convert.
    "Inline \\(a^2+b^2=c^2\\) and display:\n\n\\[\n\\int_0^1 x\\,dx = \\tfrac12\n\\]\n\nCopied $$x$$ text with \\text{(or with } \\omega.\n",
    // Steps, charts, Mermaid and code that mention dollars and backslashes.
    "```smd-step-grid\n{\"title\":\"Q\",\"steps\":[{\"label\":\"A\",\"markdown\":\"$\\\\Delta = b^2$ and \\\\(x\\\\)\"}]}\n```\n\n```smd-chart\n{\"title\":\"Line\",\"series\":[{\"expression\":\"sin(x)\"}]}\n```\n\n```mermaid\ngraph TD; A[\"$5 \\\\(x\\\\)\"] --> B\n```\n\n```python\nprint(\"\\\\(not math\\\\) costs $5\")\n```\n",
    // Images, GIFs and links, including a tracked chat link.
    "![spin](assets/spin.gif) and ![plot](plot.png \"$x$\") see [source](https://example.org/a?utm_source=chatgpt.com) and `\\(code\\)`.\n",
    // Environments pasted without delimiters.
    "\\begin{aligned}\na &= b + c \\\\\nd &= e\n\\end{aligned}\n\nText after.\n",
];

fn fenced_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in markdown.split_inclusive('\n') {
        match current.as_mut() {
            Some(block) => {
                block.push_str(line);
                if line.trim_start().starts_with("```") {
                    blocks.push(current.take().unwrap());
                }
            }
            None if line.trim_start().starts_with("```") => current = Some(line.to_owned()),
            None => {}
        }
    }
    blocks
}

#[test]
fn repairing_a_repaired_note_changes_nothing() {
    for note in NOTES {
        let once = apply_repairs(note, &suggest_repairs(note));
        let again = suggest_repairs(&once);
        assert!(
            again.is_empty(),
            "repairs are not a fixed point for {note:?}\nafter one pass: {once:?}\nstill suggested: {:?}",
            again.iter().map(|r| (&r.before, &r.after, r.reason)).collect::<Vec<_>>()
        );
        assert_eq!(apply_repairs(&once, &suggest_repairs(&once)), once, "a second pass changed {note:?}");
    }
}

#[test]
fn repairs_leave_code_charts_steps_and_diagrams_byte_for_byte() {
    for note in NOTES {
        let repaired = apply_repairs(note, &suggest_repairs(note));
        assert_eq!(fenced_blocks(note), fenced_blocks(&repaired), "a fenced block changed in {note:?}");
    }
}

#[test]
fn every_suggestion_replaces_exactly_the_text_it_names() {
    for note in NOTES {
        for repair in suggest_repairs(note) {
            assert_eq!(note.get(repair.from..repair.to), Some(repair.before.as_str()), "stale range in {note:?}");
            assert_ne!(repair.before, repair.after, "no-op repair in {note:?}");
        }
    }
}
