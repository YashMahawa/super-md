//! Platform-free pieces of the Read layout: table cells and picture paths.

use smd_document::{Run, RunKind};
use std::path::{Path, PathBuf};

/// A table row's runs split into its cells. The shared model separates
/// cells with a tab in the text runs.
pub fn cells(runs: &[Run]) -> Vec<Vec<Run>> {
    let mut out = vec![Vec::new()];
    for run in runs {
        if run.kind != RunKind::Text || !run.text.contains('\t') {
            out.last_mut().expect("a cell").push(run.clone());
            continue;
        }
        for (index, piece) in run.text.split('\t').enumerate() {
            if index > 0 {
                out.push(Vec::new());
            }
            if !piece.is_empty() {
                out.last_mut().expect("a cell").push(Run { text: piece.to_owned(), ..run.clone() });
            }
        }
    }
    out
}

/// Where a picture lives on disk: relative to the note's folder, or as
/// written when absolute. Web and data pictures are not files.
pub fn picture_path(target: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty() || target.contains("://") && !target.starts_with("file://") || target.starts_with("data:") {
        return None;
    }
    let target = target.strip_prefix("file://").unwrap_or(target);
    let target = target.split(['#', '?']).next().unwrap_or(target);
    let decoded = percent_decode(target);
    let path = PathBuf::from(&decoded);
    if path.is_absolute() {
        return Some(path);
    }
    let decoded = decoded.strip_prefix("./").unwrap_or(&decoded).to_owned();
    folder.map(|folder| folder.join(decoded))
}

pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let digits = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(digits, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// A picture's size scaled down (never up) to fit `width`.
pub fn fit(size: (f64, f64), width: f64) -> (f64, f64) {
    let (w, h) = size;
    if w <= 0.0 || h <= 0.0 || w <= width || width <= 0.0 {
        return (w, h);
    }
    (width, h * width / w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Run {
        Run { text: text.to_owned(), kind: RunKind::Text, marks: 0, target: None, source_syntax: None, link: None, tag: None, anchors: Vec::new() }
    }

    #[test]
    fn rows_split_at_tabs_keeping_other_runs() {
        let blocks = smd_document::rich_presentation("| a | **b** | `c` |\n|---|---|---|\n| 1 | $x$ |  |\n");
        let rows: Vec<_> = blocks.iter().map(|block| cells(&block.runs)).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 3);
        assert!(rows[0][2][0].kind == RunKind::Code);
        assert_eq!(rows[1].len(), 3);
        assert!(rows[1][1][0].kind == RunKind::Math);
        assert!(rows[1][2].is_empty());
        let plain = cells(&[text("one\ttwo")]);
        assert_eq!(plain.iter().map(|cell| cell[0].text.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    }

    #[test]
    fn pictures_resolve_from_the_note_folder() {
        let folder = Path::new("/notes/physics");
        assert_eq!(picture_path("img/a%20b.png", Some(folder)), Some(PathBuf::from("/notes/physics/img/a b.png")));
        assert_eq!(picture_path("./pic.png", Some(folder)), Some(PathBuf::from("/notes/physics/pic.png")));
        assert_eq!(picture_path("/abs/pic.png", None), Some(PathBuf::from("/abs/pic.png")));
        assert_eq!(picture_path("file:///abs/pic.png", None), Some(PathBuf::from("/abs/pic.png")));
        assert_eq!(picture_path("https://example.com/a.png", Some(folder)), None);
        assert_eq!(picture_path("pic.png", None), None);
        assert_eq!(picture_path("100%.png", Some(folder)), Some(PathBuf::from("/notes/physics/100%.png")));
    }

    #[test]
    fn pictures_shrink_to_fit_but_never_grow() {
        assert_eq!(fit((1200.0, 600.0), 600.0), (600.0, 300.0));
        assert_eq!(fit((200.0, 100.0), 600.0), (200.0, 100.0));
    }
}
