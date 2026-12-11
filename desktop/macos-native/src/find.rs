//! Find and replace in the open note, as the GTK app's find bar
//! (`linux-gtk/src/find.rs`): match case, whole word and regular
//! expression; close matches when there is no exact one; the match count;
//! next and previous that wrap; replace one or all, with `$1` groups when
//! the search is a regular expression. Offsets are UTF-16 units, as AppKit
//! counts them.

use regex::Regex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    /// The match at or after the current one (the words changed).
    Update,
    Next,
    Previous,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to find.
    Empty,
    Invalid,
    /// Matches as UTF-16 (start, end), in order; `loose` when they are
    /// only close ones. Empty when nothing matched.
    Found { ranges: Vec<(usize, usize)>, loose: bool },
}

/// The search as a regular expression, as the bar's options say.
pub fn find_regex(term: &str, options: Options) -> Result<Regex, regex::Error> {
    let source = if options.regex { term.to_owned() } else { regex::escape(term) };
    let source = if options.word { format!(r"\b(?:{source})\b") } else { source };
    regex::RegexBuilder::new(&source).case_insensitive(!options.case).size_limit(1 << 20).build()
}

/// Byte ranges of `regex` in `text`, empty matches left out.
fn regex_ranges(regex: &Regex, text: &str) -> Vec<(usize, usize)> {
    regex.find_iter(text).filter(|found| !found.is_empty()).map(|found| (found.start(), found.end())).collect()
}

/// UTF-16 offsets of the sorted byte offsets `bytes` in `text`.
pub fn utf16_offsets(text: &str, bytes: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(bytes.len());
    let (mut byte, mut units) = (0usize, 0usize);
    for &target in bytes {
        let target = target.min(text.len());
        if target < byte {
            // Not sorted: count from the start.
            out.push(text[..target].encode_utf16().count());
            continue;
        }
        units += text[byte..target].encode_utf16().count();
        byte = target;
        out.push(units);
    }
    out
}

/// The byte offset of UTF-16 offset `unit` in `text` (the end if past it;
/// inside a surrogate pair, the character's start).
pub fn byte_offset(text: &str, unit: usize) -> usize {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        if units >= unit {
            return at;
        }
        units += c.len_utf16();
        if units > unit {
            return at;
        }
    }
    text.len()
}

fn to_utf16(text: &str, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut flat: Vec<usize> = ranges.iter().flat_map(|&(a, b)| [a, b]).collect();
    let sorted = flat.windows(2).all(|pair| pair[0] <= pair[1]);
    if !sorted {
        return ranges.iter().map(|&(a, b)| (text[..a].encode_utf16().count(), text[..b].encode_utf16().count())).collect();
    }
    flat = utf16_offsets(text, &flat);
    flat.chunks(2).map(|pair| (pair[0], pair[1])).collect()
}

/// Every match of `term` in `text`: exact ones, else (not for a regular
/// expression) close ones.
pub fn search(text: &str, term: &str, options: Options) -> Outcome {
    if term.trim().is_empty() {
        return Outcome::Empty;
    }
    let Ok(regex) = find_regex(term, options) else { return Outcome::Invalid };
    let exact = regex_ranges(&regex, text);
    if !exact.is_empty() || options.regex {
        return Outcome::Found { ranges: to_utf16(text, &exact), loose: false };
    }
    let loose = loose_ranges(term)(text);
    let found = !loose.is_empty();
    Outcome::Found { ranges: to_utf16(text, &loose), loose: found }
}

/// Which match to show: `current` is the shown match (or the caret, as an
/// empty range). Wraps at either end.
pub fn choose(ranges: &[(usize, usize)], current: (usize, usize), movement: Movement) -> Option<usize> {
    if ranges.is_empty() {
        return None;
    }
    let count = ranges.len();
    let first_from = |at: usize| ranges.partition_point(|found| found.0 < at);
    Some(match movement {
        Movement::Update => first_from(current.0) % count,
        // The first one starting at or after the shown one's end (past it
        // when the caret is an empty range on a match's start).
        Movement::Next => {
            let end = if current.1 > current.0 { current.1 } else { current.0 + 1 };
            first_from(end) % count
        }
        Movement::Previous => (first_from(current.0) + count - 1) % count,
    })
}

/// The bar's count: "2 / 7", or for close matches GTK's wording.
pub fn status(index: usize, count: usize, loose: bool) -> String {
    let position = format!("{} / {count}", index + 1);
    if loose {
        format!("No exact match · close {position}")
    } else {
        position
    }
}

/// One replacement, in UTF-16 units of the text before any is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub length: usize,
    pub text: String,
}

/// The replacements for "Replace" (the match at or after `from`, else the
/// first) or, with `all`, "Replace all", in order; `$1` groups expand for
/// a regular expression. Close matches are never replaced.
pub fn plan_replace(text: &str, term: &str, options: Options, with: &str, from: usize, all: bool) -> Vec<Edit> {
    if term.trim().is_empty() {
        return Vec::new();
    }
    let Ok(regex) = find_regex(term, options) else { return Vec::new() };
    let expand = |found: &regex::Captures| {
        let mut out = String::new();
        if options.regex {
            found.expand(with, &mut out);
        } else {
            out.push_str(with);
        }
        out
    };
    let chosen: Vec<regex::Captures> = if all {
        regex.captures_iter(text).filter(|found| !found[0].is_empty()).collect()
    } else {
        let byte = byte_offset(text, from);
        let first = regex
            .captures_iter(&text[..])
            .filter(|found| !found[0].is_empty())
            .find(|found| found.get(0).is_some_and(|whole| whole.start() >= byte))
            .or_else(|| regex.captures_iter(text).find(|found| !found[0].is_empty()));
        first.into_iter().collect()
    };
    let bounds: Vec<(usize, usize)> = chosen.iter().filter_map(|found| found.get(0)).map(|whole| (whole.start(), whole.end())).collect();
    to_utf16(text, &bounds)
        .into_iter()
        .zip(&chosen)
        .map(|((start, end), found)| Edit { start, length: end - start, text: expand(found) })
        .collect()
}

/// `text` with `edits` made (for tests and checks).
#[cfg(test)]
fn apply(text: &str, edits: &[Edit]) -> String {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    for edit in edits.iter().rev() {
        units.splice(edit.start..edit.start + edit.length, edit.text.encode_utf16());
    }
    String::from_utf16(&units).unwrap()
}

// ---- Close matches (GTK's `loose_ranges`) ---------------------------------

/// Close matches when there is no exact one, so a half-remembered phrase
/// still lands somewhere: first ignoring spacing and punctuation
/// ("timeseries" finds "time-series"), then allowing small typos per word
/// (one edit up to 7 letters, two beyond; the last word may be a prefix).
/// Byte ranges.
fn loose_ranges(term: &str) -> impl Fn(&str) -> Vec<(usize, usize)> {
    let letters: Vec<String> = term.chars().filter(|c| c.is_alphanumeric()).map(|c| regex::escape(&c.to_string())).collect();
    let squeezed = (letters.len() >= 3)
        .then(|| {
            regex::RegexBuilder::new(&letters.join(r"[\s\p{P}\p{S}_]{0,3}"))
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .ok()
        })
        .flatten();
    let words: Vec<Vec<char>> = term
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase().chars().collect())
        .collect();
    move |text: &str| {
        if let Some(regex) = squeezed.as_ref() {
            let found = regex_ranges(regex, text);
            if !found.is_empty() {
                return found;
            }
        }
        typo_ranges(text, &words)
    }
}

fn allowed_edits(length: usize) -> usize {
    match length {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Levenshtein distance, or `None` once it must exceed `limit`.
fn distance(a: &[char], b: &[char], limit: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        let mut best = row[0];
        for (j, y) in b.iter().enumerate() {
            let next = (row[j + 1] + 1).min(row[j] + 1).min(previous + usize::from(x != y));
            previous = row[j + 1];
            row[j + 1] = next;
            best = best.min(next);
        }
        if best > limit {
            return None;
        }
    }
    (row[b.len()] <= limit).then_some(row[b.len()])
}

fn typo_ranges(text: &str, terms: &[Vec<char>]) -> Vec<(usize, usize)> {
    if terms.is_empty() || terms.iter().all(|word| allowed_edits(word.len()) == 0) {
        return Vec::new();
    }
    // (byte start, byte end, lowercase chars) of each word in the text.
    let mut words = Vec::new();
    let mut current: Option<(usize, Vec<char>)> = None;
    for (index, c) in text.char_indices() {
        if c.is_alphanumeric() {
            current.get_or_insert_with(|| (index, Vec::new())).1.extend(c.to_lowercase());
        } else if let Some((start, chars)) = current.take() {
            words.push((start, index, chars));
        }
    }
    if let Some((start, chars)) = current.take() {
        words.push((start, text.len(), chars));
    }
    let last = terms.len() - 1;
    let fits = |word: &[char], term: &[char], is_last: bool| {
        let limit = allowed_edits(term.len());
        if distance(word, term, limit).is_some() {
            return true;
        }
        // The last word may still be being typed.
        is_last && term.len() >= 4 && word.len() > term.len() && distance(&word[..term.len()], term, limit).is_some()
    };
    let mut found = Vec::new();
    let mut index = 0;
    while index + terms.len() <= words.len() {
        if terms.iter().enumerate().all(|(k, term)| fits(&words[index + k].2, term, k == last)) {
            found.push((words[index].0, words[index + last].1));
            index += terms.len();
        } else {
            index += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Options = Options { case: false, word: false, regex: false };

    fn shown(text: &str, outcome: &Outcome) -> Vec<String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        match outcome {
            Outcome::Found { ranges, .. } => ranges.iter().map(|&(a, b)| String::from_utf16(&units[a..b]).unwrap()).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn options_match_case_whole_words_and_patterns() {
        let text = "Cat concat cat CAT";
        assert_eq!(shown(text, &search(text, "cat", PLAIN)), ["Cat", "cat", "cat", "CAT"]);
        assert_eq!(shown(text, &search(text, "cat", Options { case: true, ..PLAIN })), ["cat", "cat"]);
        assert_eq!(shown(text, &search(text, "cat", Options { word: true, ..PLAIN })), ["Cat", "cat", "CAT"]);
        assert_eq!(shown(text, &search(text, "c[ao]n?", Options { regex: true, case: true, ..PLAIN })), ["con", "ca", "ca"]);
        assert_eq!(search(text, "(", Options { regex: true, ..PLAIN }), Outcome::Invalid);
        assert_eq!(search(text, "(", PLAIN), Outcome::Found { ranges: vec![], loose: false }, "plain words are taken literally");
        assert_eq!(search(text, "  ", PLAIN), Outcome::Empty);
    }

    #[test]
    fn offsets_are_utf16() {
        let text = "𝑥 = αβ heap; HEAP";
        let Outcome::Found { ranges, loose } = search(text, "heap", PLAIN) else { panic!() };
        assert!(!loose);
        assert_eq!(ranges, [(8, 12), (14, 18)]);
        assert_eq!(byte_offset(text, 8), text.find("heap").unwrap());
        assert_eq!(byte_offset(text, 1), 0, "inside a surrogate pair: the character's start");
        assert_eq!(byte_offset(text, 999), text.len());
    }

    #[test]
    fn close_matches_when_nothing_is_exact() {
        let text = "A time-series model; the silhouette score";
        let outcome = search(text, "timeseries", PLAIN);
        assert_eq!(shown(text, &outcome), ["time-series"]);
        assert!(matches!(outcome, Outcome::Found { loose: true, .. }));
        assert_eq!(shown(text, &search(text, "silhoutte", PLAIN)), ["silhouette"]);
        assert_eq!(shown("use gradient descent here", &search("use gradient descent here", "gradiant decent", PLAIN)), ["gradient descent"]);
        assert!(shown("a car", &search("a car", "cat", PLAIN)).is_empty(), "short words need an exact match");
        assert_eq!(search(text, "timeseries", Options { regex: true, ..PLAIN }), Outcome::Found { ranges: vec![], loose: false }, "never for a pattern");
    }

    #[test]
    fn next_and_previous_wrap() {
        let ranges = [(0, 3), (10, 13), (20, 23)];
        assert_eq!(choose(&ranges, (5, 5), Movement::Update), Some(1), "from the caret");
        assert_eq!(choose(&ranges, (10, 13), Movement::Update), Some(1), "the shown match stays");
        assert_eq!(choose(&ranges, (10, 13), Movement::Next), Some(2));
        assert_eq!(choose(&ranges, (20, 23), Movement::Next), Some(0), "wraps to the first");
        assert_eq!(choose(&ranges, (0, 3), Movement::Previous), Some(2), "wraps to the last");
        assert_eq!(choose(&ranges, (10, 10), Movement::Next), Some(2), "a caret on a match's start moves past it");
        assert_eq!(choose(&ranges, (30, 30), Movement::Update), Some(0));
        assert_eq!(choose(&[], (0, 0), Movement::Next), None);
        assert_eq!(status(1, 7, false), "2 / 7");
        assert_eq!(status(0, 2, true), "No exact match · close 1 / 2");
    }

    #[test]
    fn replaces_one_then_all() {
        let text = "cat concat Cat cat";
        let word = Options { word: true, ..PLAIN };
        let one = plan_replace(text, "cat", word, "dog", 1, false);
        assert_eq!(one, [Edit { start: 11, length: 3, text: "dog".into() }], "the next whole word after the caret");
        let text = apply(text, &one);
        assert_eq!(text, "cat concat dog cat");
        let all = plan_replace(&text, "cat", word, "$0!", 0, true);
        assert_eq!(apply(&text, &all), "$0! concat dog $0!", "groups expand only for a pattern");
        let wrapped = plan_replace("cat dog", "cat", PLAIN, "x", 5, false);
        assert_eq!(wrapped[0].start, 0, "past the last match: the first");
        let groups = plan_replace("me@home, αβ@γ", r"(\w+)@(\w+)", Options { regex: true, case: true, word: false }, "$2 at $1", 0, true);
        assert_eq!(apply("me@home, αβ@γ", &groups), "home at me, γ at αβ");
        assert!(plan_replace("abc", "(", Options { regex: true, ..PLAIN }, "x", 0, true).is_empty());
        assert!(plan_replace("time-series", "timeseries", PLAIN, "x", 0, true).is_empty(), "close matches are never replaced");
    }
}
