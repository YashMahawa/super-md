use smd_document::editing::{self, Edit, Enter};

pub fn utf16_to_char(text: &str, offset: usize) -> usize {
    let mut units = 0;
    let mut chars = 0;
    for ch in text.chars() {
        units += ch.len_utf16();
        if units > offset {
            break;
        }
        chars += 1;
    }
    chars
}

pub fn char_to_utf16(text: &str, offset: usize) -> usize {
    text.chars().take(offset).map(char::len_utf16).sum()
}

pub fn pair_edit(text: &str, start: usize, end: usize, typed: char) -> Option<Edit> {
    if start == end {
        let (before, after) = split_line_context(text, start);
        let change = editing::type_pair(typed, &before, &after)?;
        let from = start - change.delete_before;
        let caret = from + change.caret;
        return Some(Edit {
            start: from,
            end: start + change.delete_after,
            text: change.insert,
            select: (caret, caret),
        });
    }
    let close = editing::pair(typed)?;
    let inner: String = text.chars().skip(start).take(end - start).collect();
    Some(Edit {
        start,
        end,
        text: format!("{typed}{inner}{close}"),
        select: (start + 1, end + 1),
    })
}

/// The text before `caret` and up to the end of the line after the caret's,
/// as the shared auto-pairing reads them.
fn split_line_context(text: &str, caret: usize) -> (String, String) {
    let before: String = text.chars().take(caret).collect();
    let mut newlines = 0;
    let after: String = text
        .chars()
        .skip(caret)
        .take_while(|ch| {
            if *ch == '\n' {
                newlines += 1;
            }
            newlines < 2
        })
        .collect();
    (before, after)
}

/// Backspace inside an empty auto-paired pair deletes both halves.
pub fn backspace_edit(text: &str, start: usize, end: usize) -> Option<Edit> {
    if start != end || start == 0 {
        return None;
    }
    let (before, after) = split_line_context(text, start);
    let (back, forward) = editing::backspace_pair(&before, &after)?;
    Some(Edit {
        start: start - back,
        end: start + forward,
        text: String::new(),
        select: (start - back, start - back),
    })
}

pub fn enter_edit(text: &str, start: usize, end: usize) -> Option<Edit> {
    if start != end {
        return None;
    }
    let prefix: String = text.chars().take(start).collect();
    let suffix = text.chars().skip(start).take_while(|ch| *ch != '\n');
    let line_prefix = prefix.rsplit('\n').next().unwrap_or("");
    let caret_in_line = line_prefix.chars().count();
    let mut line = line_prefix.to_owned();
    line.extend(suffix);
    let (start, end, text) = match editing::enter(&line, caret_in_line) {
        Enter::Default => return None,
        Enter::Insert(prefix) => (start, end, prefix),
        Enter::Replace { len, with } => {
            let line_start = start - caret_in_line;
            (line_start, line_start + len, with)
        }
    };
    let caret = start + text.chars().count();
    Some(Edit {
        start,
        end,
        text,
        select: (caret, caret),
    })
}

pub struct WikiLink<'a> {
    pub target: &'a str,
    pub suffix: &'a str,
    pub range: std::ops::Range<usize>,
    pub closed: bool,
}

pub fn wiki_at(text: &str, caret: usize) -> Option<WikiLink<'_>> {
    let byte = text
        .char_indices()
        .nth(caret)
        .map_or(text.len(), |(offset, _)| offset);
    let prefix = &text[..byte];
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let open = line_start + text[line_start..byte].rfind("[[")?;
    if open > 0 && text.as_bytes()[open - 1] == b'\\' || editing::in_code(&text[..open]) {
        return None;
    }
    let tail = text[open + 2..].split('\n').next()?;
    let closing = tail.find("]]");
    let content = closing.map_or(&text[open + 2..byte], |close| &tail[..close]);
    if content.contains(['[', ']']) || byte > open + 2 + content.len() {
        return None;
    }
    let target = content.split(['#', '|']).next()?;
    let start = text[..open + 2].chars().count();
    Some(WikiLink {
        target,
        suffix: &content[target.len()..],
        range: start..start + target.chars().count(),
        closed: closing.is_some(),
    })
}

pub fn valid_note_title(title: &str) -> bool {
    if title.is_empty()
        || title.chars().count() > 140
        || title.ends_with(['.', ' '])
        || title
            .chars()
            .any(|ch| ch.is_control() || "<>:\"/\\|?*[]#".contains(ch))
    {
        return false;
    }
    let stem = title
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|rest| rest.chars().count() == 1 && "0123456789¹²³".contains(rest))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_completion_preserves_aliases_and_uses_character_offsets() {
        let link = wiki_at("🧪 [[Study note|alias]]", 8).unwrap();
        assert_eq!(link.target, "Study note");
        assert_eq!(link.suffix, "|alias");
        assert_eq!(link.range, 4..14);
        assert!(link.closed);
        assert!(wiki_at("line [[Closed]] space", 20).is_none());
        assert!(wiki_at("    `[[code", 11).is_none());
        assert!(!valid_note_title("COM1.chapter"));
        assert!(!valid_note_title("../private"));
        assert!(valid_note_title("Study note"));
    }

    #[test]
    fn selection_coordinates_survive_surrogate_pairs() {
        let text = "🧪x";
        assert_eq!(utf16_to_char(text, 2), 1);
        assert_eq!(char_to_utf16(text, 1), 2);
        let edit = pair_edit(text, 1, 2, '(').unwrap();
        assert_eq!(edit.text, "(x)");
        assert_eq!(edit.select, (2, 3));
    }

    #[test]
    fn auto_pairs_bold_maths_and_fences_and_backspaces_pairs() {
        fn typed(text: &str, caret: usize, keys: &str) -> (String, usize) {
            let (mut text, mut caret) = (text.to_owned(), caret);
            for key in keys.chars() {
                let edit = pair_edit(&text, caret, caret, key).unwrap_or_else(|| Edit {
                    start: caret,
                    end: caret,
                    text: key.to_string(),
                    select: (caret + 1, caret + 1),
                });
                let chars: Vec<char> = text.chars().collect();
                text = chars[..edit.start].iter().chain(edit.text.chars().collect::<Vec<_>>().iter()).chain(chars[edit.end..].iter()).collect();
                caret = edit.select.0;
            }
            (text, caret)
        }
        assert_eq!(typed("🧪 ", 2, "**"), ("🧪 ****".into(), 4));
        assert_eq!(typed("", 0, "$$"), ("$$$$".into(), 2));
        assert_eq!(typed("", 0, "```"), ("```\n```".into(), 3));
        let edit = backspace_edit("🧪 ****", 4, 4).unwrap();
        assert_eq!((edit.start, edit.end), (3, 5));
        assert!(backspace_edit("ab", 1, 1).is_none());
    }

    #[test]
    fn list_continuation_uses_the_shared_char_offsets() {
        let edit = enter_edit("1. 🧪", 4, 4).unwrap();
        assert_eq!(edit.text, "\n2. ");
        assert_eq!(edit.select, (8, 8));
    }
}
