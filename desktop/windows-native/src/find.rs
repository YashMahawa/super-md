use std::ops::Range;

/// Find case-insensitive matches and return their UTF-16 ranges for Win32 and
/// DirectWrite. Map the folded text back to the original character boundaries.
pub fn matches(text: &str, needle: &str) -> Vec<Range<u32>> {
    if needle.is_empty() {
        return Vec::new();
    }
    let needle = needle.to_lowercase();
    let mut folded = String::with_capacity(text.len());
    let mut offsets = Vec::new();
    let mut offset = 0;
    for ch in text.chars() {
        offsets.push((folded.len(), offset));
        folded.extend(ch.to_lowercase());
        offset += ch.len_utf16() as u32;
    }
    offsets.push((folded.len(), offset));
    folded
        .match_indices(&needle)
        .filter_map(|(start, found)| {
            let a = offsets
                .binary_search_by_key(&start, |&(byte, _)| byte)
                .ok()?;
            let b = offsets
                .binary_search_by_key(&(start + found.len()), |&(byte, _)| byte)
                .ok()?;
            Some(offsets[a].1..offsets[b].1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_use_document_utf16_positions() {
        assert_eq!(matches("😀 Alpha ALPHA", "alpha"), [3..8, 9..14]);
    }
}
