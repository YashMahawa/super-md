//! Hanging indents, as the GTK app lays lists and quotes out: wrapped lines
//! of a list item or a quote line continue under the text after the
//! marker, not under the marker.

/// Read's list indent per level (GTK's `ul`/`ol`, 40 px) and its quote
/// indent (GTK's `.quote` margin, 23 px).
pub const LIST_STEP: f64 = 40.0;
pub const QUOTE_STEP: f64 = 23.0;

/// Where a Read block's text starts: its quotes' margins and its lists'.
pub fn indent(list_depth: u8, quote_depth: u8) -> f64 {
    QUOTE_STEP * f64::from(quote_depth) + LIST_STEP * f64::from(list_depth)
}

/// The marker at the start of a list item's first run ("• ", "3. ", a task
/// box), which hangs in the margin so the item's text keeps one column.
pub fn list_marker(first: &str) -> Option<&str> {
    for marker in ["• ", "☐ ", "☑ "] {
        if first.starts_with(marker) {
            return Some(&first[..marker.len()]);
        }
    }
    let digits = first.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && first[digits..].starts_with(". ") {
        // A numbered task keeps its number and its box.
        let after = digits + 2;
        let task = ["☐ ", "☑ "].iter().find(|task| first[after..].starts_with(**task)).map_or(0, |task| task.len());
        return Some(&first[..after + task]);
    }
    None
}

/// (first line's indent, wrapped lines' indent) for a Read paragraph whose
/// text starts at `column`, its marker `marker` wide (0 for none, as a
/// list item's later paragraphs): the marker hangs left of the column.
pub fn hanging(column: f64, marker: f64) -> (f64, f64) {
    // A marker wider than the column ("10. ", a task box) moves the text
    // out, so wrapped lines still meet the first line's text.
    let column = column.max(marker);
    (column - marker, column)
}

/// The bytes a wrapped Live or Source line hangs under (GTK's
/// `hang_prefix`): its indent, quote markers, then a heading's hashes, a
/// list marker and a task box.
pub fn prefix(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut at = 0;
    let spaces = |at: &mut usize| {
        while *at < bytes.len() && matches!(bytes[*at], b' ' | b'\t') {
            *at += 1;
        }
    };
    spaces(&mut at);
    while at < bytes.len() && bytes[at] == b'>' {
        at += 1;
        spaces(&mut at);
    }
    let marker_end = |end: usize| (end < bytes.len() && matches!(bytes[end], b' ' | b'\t')).then_some(end + 1);
    let hashes = bytes[at..].iter().take_while(|&&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        if let Some(end) = marker_end(at + hashes) {
            at = end;
            spaces(&mut at);
            return at;
        }
    }
    let digits = bytes[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    let list = if at < bytes.len() && matches!(bytes[at], b'-' | b'*' | b'+') {
        marker_end(at + 1)
    } else if (1..=9).contains(&digits) && matches!(bytes.get(at + digits), Some(b'.' | b')')) {
        marker_end(at + digits + 1)
    } else {
        None
    };
    if let Some(end) = list {
        at = end;
        spaces(&mut at);
        if bytes.len() >= at + 4
            && bytes[at] == b'['
            && matches!(bytes[at + 1], b' ' | b'x' | b'X')
            && bytes[at + 2] == b']'
            && matches!(bytes[at + 3], b' ' | b'\t')
        {
            at += 4;
            spaces(&mut at);
        }
    }
    at
}

/// The prefix of `line` that its wrapped lines hang under, if it has text
/// after it (a bare marker or a plain line has none).
pub fn hang_text(line: &str) -> Option<&str> {
    let at = prefix(line);
    let content = line.trim_end_matches(['\n', '\r']);
    (at > 0 && at < content.len()).then(|| &line[..at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_lines_hang_under_their_text() {
        assert_eq!(hang_text("- item that wraps\n"), Some("- "));
        assert_eq!(hang_text("  12. twelfth\n"), Some("  12. "));
        assert_eq!(hang_text("> a quote\n"), Some("> "));
        assert_eq!(hang_text("> > - [x] done\n"), Some("> > - [x] "));
        assert_eq!(hang_text("## Heading\n"), Some("## "));
        assert_eq!(hang_text("1) step\n"), Some("1) "));
        assert_eq!(hang_text("plain text\n"), None);
        assert_eq!(hang_text("- \n"), None, "a bare marker has nothing to hang");
        assert_eq!(hang_text("-not a list\n"), None);
        assert_eq!(hang_text("#hashtag\n"), None);
        assert_eq!(hang_text("    indented code\n"), Some("    "));
    }

    #[test]
    fn read_markers_hang_in_the_margin() {
        assert_eq!(list_marker("• Item text"), Some("• "));
        assert_eq!(list_marker("12. Twelfth"), Some("12. "));
        assert_eq!(list_marker("☐ todo"), Some("☐ "));
        assert_eq!(list_marker("3. ☑ done"), Some("3. ☑ "));
        assert_eq!(list_marker("Later paragraph"), None);
        assert_eq!(list_marker("2nd place"), None);
        assert_eq!(indent(2, 1), 103.0);
        assert_eq!(hanging(40.0, 14.0), (26.0, 40.0));
        assert_eq!(hanging(40.0, 52.0), (0.0, 52.0), "a wide number starts at the margin and its text column follows");
    }
}
