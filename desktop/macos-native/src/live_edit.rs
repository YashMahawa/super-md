//! Which lines an edit in Live touched, so only they are restyled.

fn fence(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("```") || line.starts_with("~~~")
    })
}

fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn ceil(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

/// The byte range of whole lines in `next` that differ from `previous`;
/// to the end when a code fence line was added, removed or edited, since
/// every line after it changes look.
pub fn changed_lines(previous: &str, next: &str) -> (usize, usize) {
    let prefix = previous.bytes().zip(next.bytes()).take_while(|(a, b)| a == b).count();
    let room = previous.len().min(next.len()) - prefix;
    let suffix = previous.bytes().rev().zip(next.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    let start = floor(next, prefix);
    let start = next[..start].rfind('\n').map_or(0, |at| at + 1);
    let end = ceil(next, next.len() - suffix);
    let end = next[end..].find('\n').map_or(next.len(), |at| end + at + 1);
    let old_end = ceil(previous, previous.len() - suffix).max(start);
    let old_end = previous[old_end..].find('\n').map_or(previous.len(), |at| old_end + at + 1);
    if fence(&next[start..end]) || fence(&previous[start..old_end]) {
        return (start, next.len());
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::changed_lines;

    #[test]
    fn an_edit_restyles_its_own_lines() {
        let before = "# Title\n\nOne line.\nTwo line.\n";
        let after = "# Title\n\nOne **line**.\nTwo line.\n";
        let (start, end) = changed_lines(before, after);
        assert_eq!(&after[start..end], "One **line**.\n");
        // A new line, and a deleted one.
        let (start, end) = changed_lines(before, "# Title\n\nOne line.\nNew\nTwo line.\n");
        assert!(start <= 19 && end >= 23);
        let after = "# Title\n\nTwo line.\n";
        let (start, end) = changed_lines(before, after);
        assert!(start <= end && end <= after.len());
        // Multi-byte text keeps to character boundaries.
        let (start, end) = changed_lines("é α\n", "é β\n");
        assert_eq!((start, end), (0, "é β\n".len()));
    }

    #[test]
    fn a_fence_restyles_to_the_end() {
        let before = "a\n\nb\n\nc\n";
        let after = "a\n```\nb\n\nc\n";
        assert_eq!(changed_lines(before, after).1, after.len());
        assert_eq!(changed_lines(after, before).1, before.len());
    }
}
