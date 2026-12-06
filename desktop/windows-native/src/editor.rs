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
    let before = start
        .checked_sub(1)
        .and_then(|index| text.chars().nth(index));
    let after = text.chars().nth(end);
    if start == end && editing::steps_over(typed, after) {
        return Some(Edit {
            start,
            end,
            text: String::new(),
            select: (start + 1, start + 1),
        });
    }
    let close = editing::pair(typed)?;
    if start == end && !editing::should_pair(typed, before, after) {
        return None;
    }
    let inner: String = text.chars().skip(start).take(end - start).collect();
    Some(Edit {
        start,
        end,
        text: format!("{typed}{inner}{close}"),
        select: (start + 1, end + 1),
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn list_continuation_uses_the_shared_char_offsets() {
        let edit = enter_edit("1. 🧪", 4, 4).unwrap();
        assert_eq!(edit.text, "\n2. ");
        assert_eq!(edit.select, (8, 8));
    }
}
