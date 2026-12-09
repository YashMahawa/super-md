//! Attributed text for the three modes, built from the shared document model.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSColor, NSFont, NSFontAttributeName, NSFontWeightBold, NSFontWeightRegular,
    NSForegroundColorAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSStrikethroughStyleAttributeName, NSBackgroundColorAttributeName,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSMutableAttributedString, NSNumber, NSString};
use smd_document::{BlockKind, RunKind, BOLD, ITALIC, STRIKE};

pub const BODY: f64 = 16.0;

fn heading_size(level: u8) -> f64 {
    match level {
        1 => 30.0,
        2 => 24.0,
        3 => 20.0,
        _ => 17.0,
    }
}

struct Look {
    font: Retained<NSFont>,
    color: Retained<NSColor>,
    paragraph: Retained<NSMutableParagraphStyle>,
    strike: bool,
    shade: Option<Retained<NSColor>>,
}

fn paragraph(before: f64, after: f64, indent: f64, line: f64) -> Retained<NSMutableParagraphStyle> {
    let style = NSMutableParagraphStyle::new();
    style.setParagraphSpacingBefore(before);
    style.setParagraphSpacing(after);
    style.setFirstLineHeadIndent(indent);
    style.setHeadIndent(indent);
    style.setLineHeightMultiple(line);
    style
}

fn font(size: f64, bold: bool, italic: bool, mono: bool) -> Retained<NSFont> {
    let weight = unsafe { if bold { NSFontWeightBold } else { NSFontWeightRegular } };
    let base = if mono {
        NSFont::monospacedSystemFontOfSize_weight(size * 0.9, weight)
    } else {
        NSFont::systemFontOfSize_weight(size, weight)
    };
    if italic && !mono {
        let manager = objc2_app_kit::NSFontManager::sharedFontManager(objc2::MainThreadMarker::new().expect("main thread"));
        manager.convertFont_toHaveTrait(&base, objc2_app_kit::NSFontTraitMask::ItalicFontMask)
    } else {
        base
    }
}

fn append(target: &NSMutableAttributedString, text: &str, look: &Look) {
    if text.is_empty() {
        return;
    }
    let mut keys: Vec<&NSString> = unsafe { vec![NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
    let mut values: Vec<&AnyObject> = vec![&look.font, &look.color, &look.paragraph];
    let strike = NSNumber::new_i32(1);
    if look.strike {
        keys.push(unsafe { NSStrikethroughStyleAttributeName });
        values.push(&strike);
    }
    if let Some(shade) = &look.shade {
        keys.push(unsafe { NSBackgroundColorAttributeName });
        values.push(shade);
    }
    let attributes = NSDictionary::from_slices(&keys, &values);
    let piece = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
    target.appendAttributedString(&piece);
}

/// Read mode: the note as the reader sees it.
pub fn read(source: &str, scale: f64, dark: bool) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    let blocks = smd_document::rich_presentation(source);
    // Every formula of the note in one engine pass.
    let snippets: Vec<smd_document::MathSnippet> = blocks
        .iter()
        .flat_map(|block| block.runs.iter())
        .filter(|run| matches!(run.kind, RunKind::Math | RunKind::DisplayMath))
        .map(|run| smd_document::MathSnippet { tex: run.text.clone(), display: run.kind == RunKind::DisplayMath })
        .collect();
    let mut formulas = if snippets.is_empty() { Vec::new() } else { crate::math::typeset(&snippets) }.into_iter();
    let ink_rgb = if dark { [236, 236, 236] } else { [28, 28, 30] };
    let ink = NSColor::textColor();
    let muted = NSColor::secondaryLabelColor();
    let accent = NSColor::controlAccentColor();
    let shade = NSColor::quaternaryLabelColor();
    for block in blocks {
        let (size, before, after) = match block.kind {
            BlockKind::Heading => (heading_size(block.level), 18.0, 6.0),
            _ => (BODY, 0.0, 10.0),
        };
        let indent = 22.0 * f64::from(block.list_depth.max(block.quote_depth));
        let para = paragraph(before, after, indent, if block.kind == BlockKind::Heading { 1.1 } else { 1.35 });
        if block.kind == BlockKind::Rule {
            append(&out, "\u{2014}\u{2014}\u{2014}\n", &Look { font: font(BODY, false, false, false), color: muted.clone(), paragraph: para, strike: false, shade: None });
            continue;
        }
        for run in &block.runs {
            let code = block.kind == BlockKind::Code || run.kind == RunKind::Code;
            let math = matches!(run.kind, RunKind::Math | RunKind::DisplayMath);
            let bold = run.marks & BOLD != 0 || block.kind == BlockKind::Heading || block.table_header;
            let look = Look {
                font: font(size, bold, run.marks & ITALIC != 0, code || math),
                color: if run.target.is_some() { accent.clone() } else if block.quote_depth > 0 { muted.clone() } else { ink.clone() },
                paragraph: para.clone(),
                strike: run.marks & STRIKE != 0,
                shade: if code && block.kind != BlockKind::Code { Some(shade.clone()) } else { None },
            };
            if math {
                if let Some(picture) = formulas.next().flatten().and_then(|image| crate::math::attachment(&image, size, scale, ink_rgb)) {
                    if run.kind == RunKind::DisplayMath {
                        append(&out, "\n", &look);
                    }
                    out.appendAttributedString(&picture);
                    if run.kind == RunKind::DisplayMath {
                        append(&out, "\n", &look);
                    }
                    continue;
                }
            }
            let text = match run.kind {
                RunKind::Image => format!("[{}]", run.text),
                _ => run.text.clone(),
            };
            append(&out, &text, &look);
        }
        let end = Look { font: font(size, false, false, false), color: ink.clone(), paragraph: para, strike: false, shade: None };
        append(&out, "\n", &end);
    }
    out
}

/// Source mode: the Markdown as typed, in the monospaced face.
pub fn source(text: &str) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    let look = Look {
        font: font(BODY, false, false, true),
        color: NSColor::textColor(),
        paragraph: paragraph(0.0, 0.0, 0.0, 1.3),
        strike: false,
        shade: None,
    };
    append(&out, text, &look);
    out
}

/// Live mode: the Markdown stays editable; headings, emphasis and code take
/// their shape while their marks fade.
pub fn live(text: &str) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    let ink = NSColor::textColor();
    let faint = NSColor::tertiaryLabelColor();
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            append(&out, line, &Look { font: font(BODY, false, false, true), color: faint.clone(), paragraph: paragraph(0.0, 0.0, 0.0, 1.3), strike: false, shade: None });
            continue;
        }
        if fenced {
            append(&out, line, &Look { font: font(BODY, false, false, true), color: ink.clone(), paragraph: paragraph(0.0, 0.0, 0.0, 1.3), strike: false, shade: None });
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let size = heading_size(hashes as u8);
            let para = paragraph(14.0, 4.0, 0.0, 1.1);
            let split = line.len() - trimmed.len() + hashes + 1;
            append(&out, &line[..split], &Look { font: font(size, true, false, false), color: faint.clone(), paragraph: para.clone(), strike: false, shade: None });
            inline(&out, &line[split..], size, true, &para, &ink, &faint);
            continue;
        }
        inline(&out, line, BODY, false, &paragraph(0.0, 6.0, 0.0, 1.35), &ink, &faint);
    }
    out
}

/// `**bold**`, `*italic*`, `` `code` `` and `$math$` inside one line.
fn inline(
    out: &NSMutableAttributedString,
    line: &str,
    size: f64,
    heading: bool,
    para: &Retained<NSMutableParagraphStyle>,
    ink: &Retained<NSColor>,
    faint: &Retained<NSColor>,
) {
    let plain = |text: &str, bold: bool, italic: bool, mono: bool| Look {
        font: font(size, bold || heading, italic, mono),
        color: ink.clone(),
        paragraph: para.clone(),
        strike: false,
        shade: None,
    }
    .and_text(text);
    let mark = |text: &str| Look {
        font: font(size, heading, false, false),
        color: faint.clone(),
        paragraph: para.clone(),
        strike: false,
        shade: None,
    }
    .and_text(text);
    let mut rest = line;
    while !rest.is_empty() {
        let next = ["**", "`", "$", "*", "_"]
            .iter()
            .filter_map(|m| rest.find(m).map(|at| (at, *m)))
            .min_by_key(|(at, m)| (*at, std::cmp::Reverse(m.len())));
        let Some((at, marker)) = next else {
            let (look, text) = plain(rest, false, false, false);
            append(out, &text, &look);
            break;
        };
        let after = &rest[at + marker.len()..];
        let Some(close) = after.find(marker).filter(|&c| c > 0) else {
            let (look, text) = plain(&rest[..at + marker.len()], false, false, false);
            append(out, &text, &look);
            rest = after;
            continue;
        };
        let (look, text) = plain(&rest[..at], false, false, false);
        append(out, &text, &look);
        let inner = &after[..close];
        let (bold, italic, mono) = match marker {
            "**" => (true, false, false),
            "*" | "_" => (false, true, false),
            _ => (false, false, true),
        };
        let (look, text) = mark(marker);
        append(out, &text, &look);
        let (look, text) = plain(inner, bold, italic, mono);
        append(out, &text, &look);
        let (look, text) = mark(marker);
        append(out, &text, &look);
        rest = &after[close + marker.len()..];
    }
}

trait AndText {
    fn and_text(self, text: &str) -> (Look, String);
}
impl AndText for Look {
    fn and_text(self, text: &str) -> (Look, String) {
        (self, text.to_owned())
    }
}
