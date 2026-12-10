use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

pub struct Search {
    exact: Regex,
    fuzzy: Option<Fuzzy>,
}

struct Fuzzy {
    squeezed: Option<Regex>,
    words: Vec<Vec<char>>,
}

impl Search {
    pub fn new(query: &str, options: Options) -> Result<Self, regex::Error> {
        let escaped = if options.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        let pattern = if options.word {
            format!(r"\b(?:{escaped})\b")
        } else {
            escaped
        };
        let exact = RegexBuilder::new(&pattern)
            .case_insensitive(!options.case)
            .size_limit(1 << 20)
            .build()?;
        let fuzzy = (!options.regex).then(|| Fuzzy::new(query));
        Ok(Self { exact, fuzzy })
    }

    /// What one match becomes: `with` as written, or with `$1`-style groups
    /// filled in when the search is a regular expression.
    pub fn replacement(&self, matched: &str, with: &str, regex: bool) -> String {
        if regex {
            self.exact.replace(matched, with).into_owned()
        } else {
            with.to_owned()
        }
    }

    /// The whole text with every exact match replaced, and how many there were.
    pub fn replace_all(&self, text: &str, with: &str, regex: bool) -> (String, usize) {
        let count = self.exact.find_iter(text).count();
        let out = if regex {
            self.exact.replace_all(text, with)
        } else {
            self.exact.replace_all(text, regex::NoExpand(with))
        };
        (out.into_owned(), count)
    }

    pub fn matches(&self, text: &str, loose: bool) -> Vec<Range<u32>> {
        let bytes = if loose {
            let Some(fuzzy) = &self.fuzzy else {
                return Vec::new();
            };
            fuzzy.matches(text)
        } else {
            regex_ranges(&self.exact, text)
        };
        let mut previous = 0;
        let mut offset = 0;
        bytes
            .into_iter()
            .map(|range| {
                let start = offset + text[previous..range.start].encode_utf16().count() as u32;
                offset = start + text[range.clone()].encode_utf16().count() as u32;
                previous = range.end;
                start..offset
            })
            .collect()
    }
}

fn regex_ranges(regex: &Regex, text: &str) -> Vec<Range<usize>> {
    regex
        .find_iter(text)
        .filter(|found| !found.is_empty())
        .map(|found| found.range())
        .collect()
}

impl Fuzzy {
    fn new(query: &str) -> Self {
        let letters: Vec<_> = query
            .chars()
            .filter(|c| c.is_alphanumeric())
            .map(|c| regex::escape(&c.to_string()))
            .collect();
        let squeezed = if letters.len() >= 3 {
            RegexBuilder::new(&letters.join(r"[\s\p{P}\p{S}_]{0,3}"))
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .ok()
        } else {
            None
        };
        let words = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| word.chars().flat_map(char::to_lowercase).collect())
            .collect();
        Self { squeezed, words }
    }

    fn matches(&self, text: &str) -> Vec<Range<usize>> {
        if let Some(pattern) = &self.squeezed {
            let found = regex_ranges(pattern, text);
            if !found.is_empty() {
                return found;
            }
        }
        typo_ranges(text, &self.words)
    }
}

fn allowed_edits(length: usize) -> usize {
    match length {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

fn within_distance(a: &[char], b: &[char], limit: usize) -> bool {
    if a.len().abs_diff(b.len()) > limit {
        return false;
    }
    let mut row: Vec<_> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        let mut best = row[0];
        for (j, y) in b.iter().enumerate() {
            let next = (row[j + 1] + 1)
                .min(row[j] + 1)
                .min(previous + usize::from(x != y));
            previous = row[j + 1];
            row[j + 1] = next;
            best = best.min(next);
        }
        if best > limit {
            return false;
        }
    }
    row[b.len()] <= limit
}

fn typo_ranges(text: &str, terms: &[Vec<char>]) -> Vec<Range<usize>> {
    if terms.iter().all(|word| allowed_edits(word.len()) == 0) {
        return Vec::new();
    }

    let mut words = Vec::new();
    let mut current = None;
    for (index, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            current
                .get_or_insert_with(|| (index, Vec::new()))
                .1
                .extend(ch.to_lowercase());
        } else if let Some((start, letters)) = current.take() {
            words.push((start..index, letters));
        }
    }
    if let Some((start, letters)) = current {
        words.push((start..text.len(), letters));
    }

    let mut result = Vec::new();
    let mut first = 0;
    while let Some(window) = words.get(first..first + terms.len()) {
        let matches = window
            .iter()
            .zip(terms)
            .enumerate()
            .all(|(index, ((_, word), term))| {
                let limit = allowed_edits(term.len());
                within_distance(word, term, limit)
                    || (index + 1 == terms.len()
                        && term.len() >= 4
                        && word.len() > term.len()
                        && within_distance(&word[..term.len()], term, limit))
            });
        if matches {
            result.push(window[0].0.start..window[window.len() - 1].0.end);
            first += terms.len();
        } else {
            first += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_use_document_utf16_positions() {
        let query = Search::new("alpha", Options::default()).unwrap();
        assert_eq!(query.matches("😀 Alpha ALPHA", false), [3..8, 9..14]);
    }

    #[test]
    fn matches_case_and_whole_words() {
        let query = Search::new(
            "sin",
            Options {
                case: true,
                word: true,
                regex: false,
            },
        )
        .unwrap();
        assert_eq!(query.matches("SIN single sin", false), [11..14]);
    }

    #[test]
    fn matches_patterns_and_rejects_invalid_ones() {
        let options = Options {
            regex: true,
            ..Options::default()
        };
        let query = Search::new(r"f\d{2}", options).unwrap();
        assert_eq!(query.matches("f9 F65 f12", false), [3..6, 7..10]);
        assert!(Search::new("(", options).is_err());
        assert!(query.matches("f61", true).is_empty());
    }

    #[test]
    fn close_matches_ignore_separators_and_allow_typos() {
        let query = Search::new("timeseries", Options::default()).unwrap();
        assert_eq!(query.matches("😀 time-series", true), [3..14]);
        assert_eq!(query.matches("A timeseres.", true), [2..11]);
    }
}

#[cfg(test)]
mod replace_tests {
    use super::*;

    #[test]
    fn replaces_literally_or_with_groups() {
        let plain = Search::new("a.b", Options::default()).unwrap();
        assert_eq!(plain.replace_all("a.b axb a.b", "$0!", false), ("$0! axb $0!".into(), 2));
        let word = Search::new("cat", Options { word: true, ..Default::default() }).unwrap();
        assert_eq!(word.replace_all("cat concat Cat", "dog", false), ("dog concat dog".into(), 2));
        let groups = Search::new(r"(\w+)@(\w+)", Options { regex: true, case: true, ..Default::default() }).unwrap();
        assert_eq!(groups.replace_all("me@home", "$2 at $1", true).0, "home at me");
        assert_eq!(groups.replacement("you@work", "$2/$1", true), "work/you");
    }
}
