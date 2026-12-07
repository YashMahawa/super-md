use crate::formulas::{snippet, Picture, Pictures};
use smd_document::{Block, BlockKind, Run, RunKind, BOLD, ITALIC, STRIKE};
use std::collections::HashMap;
use std::fmt::Write;

pub fn presentation(
    blocks: &[Block],
    text: u32,
    accent: u32,
    pictures: &Pictures,
    images: &HashMap<String, Picture>,
    diagrams: &HashMap<usize, Picture>,
) -> String {
    let mut rtf =
        String::from(r"{\rtf1\ansi\deff0\uc1{\fonttbl{\f0 Manrope;}{\f1 JetBrains Mono;}}{\colortbl;");
    for color in [text, accent] {
        let _ = write!(
            rtf,
            r"\red{}\green{}\blue{};",
            color & 255,
            (color >> 8) & 255,
            (color >> 16) & 255
        );
    }
    rtf.push('}');
    let mut callout = false;
    for (index, block) in blocks.iter().enumerate() {
        if block.kind == BlockKind::TableRow {
            write_table_row(&mut rtf, block, pictures, images);
            continue;
        }
        rtf.push_str(r"{\pard\cf1\f0\fs27\sl446\slmult0\sa270 ");
        if block.callout_start.is_some() {
            callout = true;
        }
        if callout {
            rtf.push_str(r"\brdrl\brdrs\brdrw24\brdrcf2\brsp150 ");
        }
        if block.kind == BlockKind::Code {
            rtf.push_str(r"\f1\li160\ri160\sb80\sa80 ");
        }
        if let Some(diagram) = diagrams.get(&index) {
            write_picture(&mut rtf, diagram);
            rtf.push_str(r"\par}");
            continue;
        }
        if block.kind == BlockKind::Heading {
            let level = usize::from(block.level.saturating_sub(1).min(5));
            let (size, leading, above, below) = [
                (54, 664, 135, 362),
                (41, 498, 709, 336),
                (32, 389, 553, 316),
                (27, 446, 359, 359),
                (22, 370, 374, 374),
                (18, 298, 422, 422),
            ][level];
            let above = if index == 0 { 0 } else { above };
            let _ = write!(rtf, r"\b\fs{size}\sl{leading}\sb{above}\sa{below} ");
        }
        if block.quote_depth > 0 || block.list_depth > 0 {
            let indent = 240 * u16::from(block.quote_depth.max(block.list_depth).min(8));
            let _ = write!(rtf, r"\li{indent} ");
        }
        if block.kind == BlockKind::Rule {
            write_text(&mut rtf, "────────");
        }
        for run in &block.runs {
            write_run(&mut rtf, run, &run.text, pictures, images);
        }
        rtf.push_str(r"\par}");
        if block.callout_end {
            callout = false;
        }
    }
    rtf.push('}');
    rtf
}

fn write_table_row(
    rtf: &mut String,
    block: &Block,
    pictures: &Pictures,
    images: &HashMap<String, Picture>,
) {
    let mut cells = vec![Vec::new()];
    for run in &block.runs {
        if run.kind == RunKind::Text {
            for (index, part) in run.text.split('\t').enumerate() {
                if index > 0 {
                    cells.push(Vec::new());
                }
                cells.last_mut().unwrap().push((run, part));
            }
        } else {
            cells.last_mut().unwrap().push((run, run.text.as_str()));
        }
    }
    let width = (8_100 / cells.len()).max(850);
    rtf.push_str(r"{\trowd\trgaph110\trleft0");
    if block.table_header {
        rtf.push_str(r"\trhdr");
    }
    for column in 1..=cells.len() {
        let _ = write!(
            rtf,
            r"\clbrdrb\brdrs\brdrw10\brdrcf2\cellx{}",
            width * column
        );
    }
    rtf.push(' ');
    for cell in cells {
        rtf.push_str(r"\pard\intbl\cf1\f0\fs24 ");
        for (run, text) in cell {
            write_run(rtf, run, text, pictures, images);
        }
        rtf.push_str(r"\cell ");
    }
    rtf.push_str(r"\row}");
}

fn write_run(
    rtf: &mut String,
    run: &Run,
    text: &str,
    pictures: &Pictures,
    images: &HashMap<String, Picture>,
) {
    if let Some(image) = run
        .target
        .as_ref()
        .filter(|_| run.kind == RunKind::Image)
        .and_then(|target| images.get(target))
    {
        write_picture(rtf, image);
        return;
    }
    if let Some(picture) = snippet(run).and_then(|part| pictures.get(&part)) {
        if run.kind == RunKind::DisplayMath {
            rtf.push_str(r"\line ");
        }
        write_picture(rtf, picture);
        return;
    }
    if text.is_empty() {
        return;
    }
    rtf.push('{');
    if run.marks & BOLD != 0 {
        rtf.push_str(r"\b ");
    }
    if run.marks & ITALIC != 0 {
        rtf.push_str(r"\i ");
    }
    if run.marks & STRIKE != 0 {
        rtf.push_str(r"\strike ");
    }
    if matches!(
        run.kind,
        RunKind::Code | RunKind::Math | RunKind::DisplayMath
    ) {
        rtf.push_str(r"\f1 ");
    }
    if run.kind == RunKind::Text && run.target.is_some() {
        rtf.push_str(r"\ul\cf2 ");
    }
    write_text(rtf, text);
    rtf.push('}');
}

fn write_picture(rtf: &mut String, picture: &Picture) {
    let _ = write!(
        rtf,
        r"{{\dn{}{{\pict\pngblip\picw{}\pich{}\picwgoal{}\pichgoal{} ",
        picture.descent, picture.width, picture.height, picture.goal_width, picture.goal_height
    );
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &byte in &picture.png {
        rtf.push(HEX[(byte >> 4) as usize] as char);
        rtf.push(HEX[(byte & 15) as usize] as char);
    }
    rtf.push_str("}}");
}

fn write_text(rtf: &mut String, text: &str) {
    for unit in text.encode_utf16() {
        match unit {
            9 => rtf.push_str(r"\tab "),
            10 => rtf.push_str(r"\line "),
            92 | 123 | 125 => {
                rtf.push('\\');
                rtf.push(unit as u8 as char);
            }
            32..=126 => rtf.push(unit as u8 as char),
            _ => {
                let _ = write!(rtf, r"\u{}?", unit as i16);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_preserves_cell_boundaries_and_formula_content() {
        let blocks =
            smd_document::rich_presentation("| Name | Value |\n|---|---|\n| Equation | $x^2$ |");
        let rtf = presentation(
            &blocks,
            0,
            0,
            &Pictures::new(),
            &HashMap::new(),
            &HashMap::new(),
        );
        assert_eq!(rtf.matches(r"\trowd").count(), 2);
        assert_eq!(rtf.matches(r"\cell ").count(), 4);
        assert!(rtf.contains(r"{\f1 x^2}"));
    }

    #[test]
    fn rtf_preserves_structure_and_cannot_interpret_source_as_control_words() {
        let blocks =
            smd_document::rich_presentation("# Title\n\n**bold** _italic_ 🧪 `{\\rtf1}`\n");
        let rtf = presentation(
            &blocks,
            0,
            0,
            &Pictures::new(),
            &HashMap::new(),
            &HashMap::new(),
        );
        assert!(rtf.contains(r"\b\fs54\sl664\sb0\sa362 "));
        assert!(rtf.contains(r"{\b bold}"));
        assert!(rtf.contains(r"{\i italic}"));
        assert!(rtf.contains(r"\u-10178?\u-8726?"));
        assert!(rtf.contains(r"{\f1 \{\\rtf1\}}"));
    }
}
