//! Spell and grammar checking rules shared with the GTK app (`spell.rs`
//! there): what is never proofread (front matter, code, maths, links), which
//! words are judged, the note's `lang:` property, and the English grammar
//! checks (repeated words, a/an). The words themselves are judged by macOS
//! (`crate::spell`); this part is plain Rust, tested on every system.
//!
//! Ranges handed to and from AppKit count UTF-16 units, as NSString does.

use std::ops::Range;
use std::sync::OnceLock;

/// Byte ranges that are never proofread: front matter, fenced and inline
/// code (fences in quotes, callouts and lists too), maths, links, URLs,
/// HTML tags (across lines as well), comments, and the insides of `<svg>`,
/// `<style>`, `<script>`, `<math>`, `<pre>` and `<code>` (GTK's `protected`).
pub fn protected(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut fence: Option<usize> = None;
    let mut offset = 0;
    let mut first = true;
    let mut front = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if first && trimmed == "---" {
            front = true;
        }
        // A fence may sit in a quote or callout (`> ```svg`) or a list item.
        let bare = trimmed.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
        if front {
            ranges.push(offset..offset + line.len());
            if !first && (trimmed == "---" || trimmed == "...") {
                front = false;
            }
        } else if bare.starts_with("```") || bare.starts_with("~~~") {
            match fence.take() {
                Some(start) => ranges.push(start..offset + line.len()),
                None => fence = Some(offset),
            }
        }
        first = false;
        offset += line.len();
    }
    if let Some(start) = fence {
        ranges.push(start..text.len());
    }
    static PATTERN: OnceLock<[regex::Regex; 3]> = OnceLock::new();
    let [plain, elements, tags] = PATTERN.get_or_init(|| {
        [
            regex::Regex::new(r"(?s)`[^`\n]+`|\$\$.+?\$\$|\$[^$\n]+\$|\\\(.+?\\\)|\\\[.+?\\\]|\]\([^)\s]*\)|<!--.*?-->|<[^>\n]+>|https?://\S+|www\.\S+|\[\[[^\]]*\]\]|!\[[^\]]*\]").unwrap(),
            regex::Regex::new(r"(?is)<(?:svg|style|script|math|pre|code)\b.*?</(?:svg|style|script|math|pre|code)\s*>").unwrap(),
            regex::Regex::new(r"<[A-Za-z/!?][^<>]*>").unwrap(),
        ]
    });
    ranges.extend(plain.find_iter(text).map(|found| found.range()));
    ranges.extend(elements.find_iter(text).map(|found| found.range()));
    // A tag may wrap its attributes over lines, never over a blank one.
    ranges.extend(tags.find_iter(text).map(|found| found.range()).filter(|range| !text[range.clone()].contains("\n\n")));
    ranges.sort_by_key(|range| range.start);
    ranges
}

/// The note with everything `protected` blanked to spaces, the same length
/// in UTF-16 units, so the system checker skips it and its ranges still
/// fit the note.
pub fn masked(text: &str) -> String {
    let skip = protected(text);
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    for (at, c) in text.char_indices() {
        while index < skip.len() && skip[index].end <= at {
            index += 1;
        }
        let hidden = skip.get(index).is_some_and(|zone| zone.start <= at) && c != '\n';
        if hidden {
            for _ in 0..c.len_utf16() {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The note's languages from its front matter `lang:` (one tag or a list
/// such as `[en, hi]`); empty when it names none.
pub fn note_languages(text: &str) -> Vec<String> {
    let front = text.strip_prefix("---\n").and_then(|rest| rest.split("\n---").next()).unwrap_or("");
    front
        .lines()
        .find_map(|line| line.strip_prefix("lang:").or_else(|| line.strip_prefix("language:")))
        .map(|value| {
            value
                .trim()
                .trim_matches(['[', ']'])
                .split(',')
                .map(|tag| tag.trim().trim_matches(['"', '\'']).to_owned())
                .filter(|tag| !tag.is_empty() && tag.len() <= 16)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a word is judged at all: not one letter, not an acronym, not
/// camelCase (GTK's rule).
pub fn checkable(token: &str) -> bool {
    token.chars().count() > 1 && !token.chars().all(|c| c.is_uppercase()) && !token.chars().skip(1).any(|c| c.is_uppercase())
}

/// UTF-16 offset of every char boundary: `table[i]` for byte offset `i`
/// where `i` is a boundary (other entries are unspecified).
fn utf16_at_bytes(text: &str) -> Vec<usize> {
    let mut table = vec![0; text.len() + 1];
    let mut units = 0;
    for (at, c) in text.char_indices() {
        table[at] = units;
        units += c.len_utf16();
    }
    table[text.len()] = units;
    table
}

/// Byte offset of a UTF-16 offset (rounded down to a char boundary).
fn byte_at_utf16(text: &str, units: usize) -> usize {
    let mut count = 0;
    for (at, c) in text.char_indices() {
        if count >= units {
            return at;
        }
        count += c.len_utf16();
    }
    text.len()
}

/// The misspellings worth underlining among those the system reported
/// (UTF-16 ranges over `text`): judged words only, a trailing apostrophe off.
pub fn keep_misspellings(text: &str, found: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for range in found {
        let (start, end) = (byte_at_utf16(text, range.start), byte_at_utf16(text, range.end));
        if start >= end {
            continue;
        }
        let token = text[start..end].trim_end_matches(['\'', '’']);
        if !token.chars().next().is_some_and(char::is_alphabetic) || !checkable(token) {
            continue;
        }
        out.push(range.start..range.start + token.encode_utf16().count());
    }
    out
}

/// Ranges flagged in every one of `lists` (a word is wrong only when no
/// chosen dictionary knows it).
pub fn flagged_by_all(lists: &[Vec<Range<usize>>]) -> Vec<Range<usize>> {
    let Some((first, rest)) = lists.split_first() else { return Vec::new() };
    first.iter().filter(|range| rest.iter().all(|other| other.contains(range))).cloned().collect()
}

/// English grammar (GTK's): a word repeated ("the the") and a/an by sound
/// ("a hour", "an useful"). UTF-16 ranges of what to underline.
pub fn grammar(text: &str) -> Vec<Range<usize>> {
    static WORD: OnceLock<regex::Regex> = OnceLock::new();
    let word = WORD.get_or_init(|| regex::Regex::new(r"[\p{L}][\p{L}\p{M}'’]*").unwrap());
    let skip = protected(text);
    let units = utf16_at_bytes(text);
    let mut skip_index = 0;
    let mut previous: Option<(String, usize)> = None;
    let mut out = Vec::new();
    for found in word.find_iter(text) {
        let range = found.range();
        while skip_index < skip.len() && skip[skip_index].end <= range.start {
            skip_index += 1;
        }
        if skip.get(skip_index).is_some_and(|zone| zone.start <= range.start) {
            previous = None;
            continue;
        }
        let token = text[range.clone()].trim_end_matches(['\'', '’']);
        let token_end = range.start + token.len();
        if let Some((last, last_end)) = &previous {
            let gap = &text[*last_end..range.start];
            if gap.chars().all(|c| c == ' ' || c == '\t') {
                if last.eq_ignore_ascii_case(token) && token.chars().count() > 1 {
                    out.push(units[range.start]..units[token_end]);
                }
                if last.eq_ignore_ascii_case("a") || last.eq_ignore_ascii_case("an") {
                    // By sound: "an hour", "a useful", "a one-off".
                    let lower = token.to_ascii_lowercase();
                    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| lower.starts_with(prefix));
                    let vowel_sound = if lower.starts_with(['a', 'e', 'i', 'o', 'u']) {
                        !starts(&["one", "once", "uni", "use", "usu", "uti", "eu", "ewe", "ubiq", "uran", "uro"])
                    } else {
                        starts(&["hour", "honest", "honor", "honour", "heir"])
                    };
                    let wrong = if last.eq_ignore_ascii_case("a") { vowel_sound } else { !vowel_sound };
                    if wrong && token.chars().count() > 1 {
                        out.push(units[*last_end - last.len()]..units[*last_end]);
                    }
                }
            }
        }
        previous = Some((token.to_owned(), token_end));
    }
    out.sort_by_key(|range| range.start);
    out
}

/// Whether the grammar checks apply: English is among the note's languages.
pub fn is_english(languages: &[String]) -> bool {
    languages.iter().any(|tag| tag.to_ascii_lowercase().starts_with("en"))
}

/// Move marks after an edit from `before` to `after` (UTF-16 ranges): marks
/// past the edit shift with it; marks it touched go until the next check.
pub fn shift(marks: &mut Vec<Range<usize>>, before: &str, after: &str) {
    let (old, new): (Vec<u16>, Vec<u16>) = (before.encode_utf16().collect(), after.encode_utf16().collect());
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    marks.retain(|range| range.end < prefix || range.start > old_end);
    for range in marks.iter_mut() {
        if range.start > old_end {
            range.start = range.start + new_end - old_end;
            range.end = range.end + new_end - old_end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, range: &Range<usize>) -> String {
        String::from_utf16(&text.encode_utf16().collect::<Vec<_>>()[range.clone()]).unwrap()
    }

    #[test]
    fn code_maths_links_and_front_matter_are_blanked() {
        let note = "---\nlang: en\n---\nSome teh `codez` and $x_tehh$ [link](http://exmaple.com) ok\n```\nfn mian()\n```\nEnd";
        let blank = masked(note);
        assert_eq!(blank.encode_utf16().count(), note.encode_utf16().count());
        assert!(!blank.contains("lang"));
        assert!(!blank.contains("codez") && !blank.contains("tehh") && !blank.contains("exmaple") && !blank.contains("mian"));
        assert!(blank.contains("Some teh") && blank.contains("[link") && blank.ends_with("End"));
        // Wide characters keep their UTF-16 length.
        let wide = "a `𝑥` b";
        assert_eq!(masked(wide).encode_utf16().count(), wide.encode_utf16().count());
    }

    #[test]
    fn acronyms_camel_case_and_single_letters_are_not_judged() {
        let note = "NASA iPhone x wrold don’t";
        let found = vec![0..4, 5..11, 12..13, 14..19, 20..25];
        let kept: Vec<String> = keep_misspellings(note, &found).iter().map(|r| utf16(note, r)).collect();
        assert_eq!(kept, vec!["wrold", "don’t"]);
        assert_eq!(keep_misspellings("dogs'", &[0..5]), vec![0..4]);
    }

    #[test]
    fn repeated_words_and_articles() {
        let note = "It was the the best, a hour and an useful one, a honest an apple a one-off.";
        let marked: Vec<String> = grammar(note).iter().map(|r| utf16(note, r)).collect();
        assert_eq!(marked, vec!["the", "a", "an", "a"]);
        // Not across lines, code or punctuation.
        assert!(grammar("the\nthe, `a a` and. And").is_empty());
        // UTF-16 offsets after wide text.
        let wide = "𝑥 is is";
        let r = &grammar(wide)[0];
        assert_eq!(utf16(wide, r), "is");
    }

    #[test]
    fn front_matter_lang_lists() {
        assert_eq!(note_languages("---\nlang: [en, hi]\n---\nText"), vec!["en", "hi"]);
        assert_eq!(note_languages("---\nlang: \"de-DE\"\n---\n"), vec!["de-DE"]);
        assert!(note_languages("No front matter").is_empty());
        assert!(is_english(&["en_GB".into()]) && !is_english(&["de".into()]));
    }

    #[test]
    fn a_word_wrong_in_every_language_is_wrong() {
        assert_eq!(flagged_by_all(&[vec![0..3, 5..8], vec![5..8]]), vec![5..8]);
        assert!(flagged_by_all(&[]).is_empty());
    }

    #[test]
    fn marks_follow_edits() {
        let mut marks = vec![0..3, 10..14, 20..24];
        // Typing before the second mark moves it and the third.
        shift(&mut marks, "teh quick wrod over thee", "teh very quick wrod over thee");
        assert_eq!(marks, vec![0..3, 15..19, 25..29]);
        // An edit inside a mark drops it until the next check.
        let mut marks = vec![0..3, 4..8];
        shift(&mut marks, "teh wrod", "teh word");
        assert_eq!(marks, vec![0..3]);
        // Deleting shifts back.
        let mut marks = vec![6..10];
        shift(&mut marks, "a b c wrod", "a c wrod");
        assert_eq!(marks, vec![4..8]);
    }

    #[test]
    fn html_svg_and_quoted_fences_are_blanked() {
        let note = "Words here.\n\n> [!info] A callout\n> ```svg\n> <svg xmlns=\"x\"><rect rx=\"8\"/></svg>\n> ```\n\n<svg\n  xmlns=\"http://www.w3.org/2000/svg\"\n  viewBox=\"0 0 9 9\">\n  <circle cx=\"1\" cy=\"2\" r=\"3\"/>\n  <text>labell</text>\n</svg>\n\n<div\n  class=\"wrapr\">Teh text</div>\n<!-- a commnt\nover lines -->\nSee www.exmaple.com and a < b then c > d ok.";
        let blank = masked(note);
        assert_eq!(blank.encode_utf16().count(), note.encode_utf16().count());
        for hidden in ["svg", "xmlns", "rx", "cy", "viewBox", "labell", "wrapr", "commnt", "exmaple"] {
            assert!(!blank.contains(hidden), "{hidden} left in {blank}");
        }
        for kept in ["Words here", "A callout", "Teh text", " ok."] {
            assert!(blank.contains(kept), "{kept} hidden in {blank}");
        }
    }
}