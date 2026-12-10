//! Search across the notes under a folder (⇧⌘F), as the GTK app's folder
//! search: note names first, then lines that contain the words, at most 50
//! per note and 500 in all, with diagram source skipped. Runs off the main
//! thread.

use std::path::{Path, PathBuf};

use regex::Regex;

const MAX_RESULTS: usize = 500;
const MAX_PER_NOTE: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// 0 for a match in the note's name.
    pub line: usize,
    /// Which match of the words this is in the note (0 = first), so the
    /// note can show it once open.
    pub nth: usize,
    pub snippet: String,
    pub matched: String,
}

pub fn pattern(query: &str) -> Option<Regex> {
    pattern_with(query, false)
}

/// The words as a pattern, in any case unless `case` holds.
pub fn pattern_with(query: &str, case: bool) -> Option<Regex> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    Regex::new(&format!("{}{}", if case { "" } else { "(?i)" }, regex::escape(query))).ok()
}

fn notes(entry: &crate::workspace::Entry, out: &mut Vec<PathBuf>) {
    for child in &entry.children {
        if child.children.is_empty() && crate::workspace::note_path(&child.path) {
            out.push(child.path.clone());
        } else {
            notes(child, out);
        }
    }
}

fn note_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > smd_portable::MAX_FILE {
        return None;
    }
    let suffix = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    smd_portable::Note::searchable_text(bytes, suffix).ok()
}

pub fn run(root: &Path, query: &str, cancelled: impl Fn() -> bool) -> Vec<Hit> {
    run_with(root, query, false, false, cancelled)
}

/// As `run`, matching case when `case` holds and looking inside diagram
/// source when `diagrams` does (GTK's two options).
pub fn run_with(root: &Path, query: &str, case: bool, diagrams: bool, cancelled: impl Fn() -> bool) -> Vec<Hit> {
    let Some(regex) = pattern_with(query, case) else { return Vec::new() };
    let mut files = Vec::new();
    notes(&crate::workspace::Entry::scan(root.to_path_buf(), &cancelled), &mut files);
    let mut hits: Vec<Hit> = files
        .iter()
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().into_owned();
            let found = regex.find(&name)?;
            Some(Hit { path: path.clone(), line: 0, nth: usize::MAX, snippet: name.clone(), matched: found.as_str().into() })
        })
        .collect();
    for path in &files {
        if cancelled() || hits.len() >= MAX_RESULTS {
            break;
        }
        if let Some(text) = note_text(path) {
            matches_in(path, &text, &regex, diagrams, &mut hits);
        }
    }
    hits.truncate(MAX_RESULTS);
    hits
}

fn matches_in(path: &Path, markdown: &str, regex: &Regex, diagrams: bool, hits: &mut Vec<Hit>) {
    let initial = hits.len();
    let mut fence = None;
    let mut nth = 0;
    for (index, line) in markdown.split_inclusive('\n').enumerate() {
        let diagram = in_diagram(line, &mut fence) && !diagrams;
        let text = line.trim_end_matches(['\r', '\n']);
        for found in regex.find_iter(text) {
            let this = nth;
            nth += 1;
            if diagram {
                continue;
            }
            if hits.len() >= MAX_RESULTS || hits.len() - initial >= MAX_PER_NOTE {
                return;
            }
            let prefix = &text[..found.start()];
            let left = prefix.char_indices().rev().nth(60).map_or(0, |(i, _)| i);
            let suffix = &text[found.end()..];
            let right = suffix.char_indices().nth(80).map_or(suffix.len(), |(i, _)| i);
            let snippet = format!("{}{}{}", &prefix[left..], found.as_str(), &suffix[..right]);
            hits.push(Hit {
                path: path.to_path_buf(),
                line: index + 1,
                nth: this,
                snippet: clean_snippet(&snippet, left == 0),
                matched: found.as_str().into(),
            });
        }
    }
}

fn clean_snippet(text: &str, line_start: bool) -> String {
    use std::sync::OnceLock;
    static LINK: OnceLock<Regex> = OnceLock::new();
    static MARKER: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    let marker = MARKER.get_or_init(|| Regex::new(r"^\s*(?:(?:#{1,6}|>|[-*+](?:\s+\[[ xX]\])?|\d+[.)])\s+)+").unwrap());
    let text = if line_start { marker.replace(text, "") } else { text.into() };
    let text = link.replace_all(&text, "$1");
    text.replace("**", "").replace("__", "").replace("~~", "").replace('`', "").trim().to_owned()
}

fn in_diagram(line: &str, fence: &mut Option<(char, usize, bool)>) -> bool {
    let line = line.trim_start();
    if let Some((delimiter, width, diagram)) = *fence {
        let closing = line.chars().take_while(|&c| c == delimiter).count();
        if closing >= width && line[closing..].trim().is_empty() {
            *fence = None;
        }
        return diagram;
    }
    if let Some(delimiter @ ('`' | '~')) = line.chars().next() {
        let width = line.chars().take_while(|&c| c == delimiter).count();
        if width >= 3 {
            let name = line[width..].split_whitespace().next().unwrap_or_default();
            let diagram = ["svg", "mermaid"].iter().any(|kind| kind.eq_ignore_ascii_case(name));
            *fence = Some((delimiter, width, diagram));
            return diagram;
        }
    }
    false
}

/// Where the `nth` match of `matched` (any case) sits in `shown`, in UTF-16
/// units for AppKit; the last match if there are fewer.
pub fn locate(shown: &str, matched: &str, nth: usize) -> Option<(usize, usize)> {
    let regex = pattern(matched)?;
    let found = regex.find_iter(shown).take(nth.saturating_add(1)).last()?;
    let start = shown[..found.start()].encode_utf16().count();
    Some((start, found.as_str().encode_utf16().count()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_names_and_lines_and_skips_diagram_source() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("dsa")).unwrap();
        std::fs::write(dir.path().join("dsa/Heap notes.md"), "# Heaps\n\nA **heap** keeps `top()` cheap.\n```mermaid\ngraph TD; heap-->x\n```\nheap again\n").unwrap();
        std::fs::write(dir.path().join("other.md"), "nothing here").unwrap();
        let hits = run(dir.path(), "HEAP", || false);
        assert_eq!(hits[0].line, 0, "the note's name comes first");
        let lines: Vec<_> = hits[1..].iter().map(|h| (h.line, h.nth, h.snippet.as_str())).collect();
        // "cheap" holds "heap" too: two matches on line 3, both listed.
        assert_eq!(lines, [(1, 0, "Heaps"), (3, 1, "A heap keeps top() cheap."), (3, 2, "A heap keeps top() cheap."), (7, 4, "heap again")]);
    }

    #[test]
    fn locates_in_utf16() {
        assert_eq!(locate("αβ Heap, heap", "heap", 1), Some((9, 4)));
        assert_eq!(locate("one heap", "heap", 5), Some((4, 4)));
        assert_eq!(locate("none", "heap", 0), None);
    }
}
