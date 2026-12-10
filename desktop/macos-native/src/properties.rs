//! A note's front matter as the properties GTK's card shows: title and
//! subtitle, then author, date, description, tags and aliases (a port of
//! `linux-gtk/src/frontmatter.rs`'s reading, without its widgets).

#[derive(Debug, Default, PartialEq)]
pub struct Properties {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub date: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
}

enum Value {
    Scalar(String),
    List(Vec<String>),
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return value[1..value.len() - 1].to_owned();
        }
    }
    value.to_owned()
}

fn entries(yaml: &str) -> Vec<(String, Value)> {
    let mut entries: Vec<(String, Value)> = Vec::new();
    for line in yaml.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if indented {
            if let Some(item) = line.trim_start().strip_prefix("- ").or_else(|| (line.trim() == "-").then_some("")) {
                if let Some((_, value)) = entries.last_mut() {
                    match value {
                        Value::List(items) => items.push(unquote(item)),
                        Value::Scalar(text) if text.is_empty() => *value = Value::List(vec![unquote(item)]),
                        _ => {}
                    }
                }
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let value = if let Some(inner) = value.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            Value::List(
                inner
                    .split(',')
                    .map(unquote)
                    .filter(|item| !item.is_empty())
                    .collect(),
            )
        } else {
            Value::Scalar(unquote(value))
        };
        entries.push((key.trim().to_ascii_lowercase(), value));
    }
    entries
}

fn lookup<'a>(entries: &'a [(String, Value)], keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|key| entries.iter().find(|(name, _)| name == key).map(|(_, value)| value))
}

fn scalar(entries: &[(String, Value)], keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| match lookup(entries, &[key]) {
        Some(Value::Scalar(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    })
}

fn list(entries: &[(String, Value)], keys: &[&str]) -> Vec<String> {
    match lookup(entries, keys) {
        Some(Value::List(items)) => items.clone(),
        Some(Value::Scalar(text)) if !text.is_empty() => text
            .split(',')
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// Parse the leading `---` block of a note, if it shows any properties.
pub fn parse(markdown: &str) -> Option<Properties> {
    let body = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let rest = body.strip_prefix("---\n").or_else(|| body.strip_prefix("---\r\n"))?;
    let end = rest
        .match_indices('\n')
        .map(|(at, _)| at + 1)
        .chain(std::iter::once(0))
        .find(|&at| {
            let line = rest[at..].lines().next().unwrap_or("");
            matches!(line.trim_end(), "---" | "...")
        })?;
    let entries = entries(&rest[..end]);
    let author_name = |value: String| value.split('<').next().unwrap_or("").trim().to_owned();
    let properties = Properties {
        title: scalar(&entries, &["title"]),
        subtitle: scalar(&entries, &["subtitle"]),
        authors: list(&entries, &["author", "authors", "creator"])
            .into_iter()
            .map(author_name)
            .filter(|name| !name.is_empty())
            .collect(),
        date: scalar(&entries, &["date"]),
        description: scalar(&entries, &["description", "subject", "abstract"]),
        tags: list(&entries, &["tags", "tag", "keywords"])
            .into_iter()
            .map(|tag| tag.trim_start_matches('#').to_owned())
            .filter(|tag| !tag.is_empty())
            .collect(),
        aliases: list(&entries, &["aliases", "alias"]),
    };
    (properties != Properties::default()).then_some(properties)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_common_frontmatter() {
        let note = "---\ntitle: \"dsa quiz 3 notes\"\ncourse: CSL2020\ndate: 2026-11-02\ntags: [DSA, heaps, '#graphs']\naliases:\n  - Quiz 3\n  - DSA\nauthor: Ada <ada@example.com>\n---\n\n# Body";
        let properties = parse(note).unwrap();
        assert_eq!(properties.title.as_deref(), Some("dsa quiz 3 notes"));
        assert_eq!(properties.date.as_deref(), Some("2026-11-02"));
        assert_eq!(properties.tags, ["DSA", "heaps", "graphs"]);
        assert_eq!(properties.aliases, ["Quiz 3", "DSA"]);
        assert_eq!(properties.authors, ["Ada"]);
    }

    #[test]
    fn ignores_notes_without_properties() {
        assert!(parse("# Title\n\n---\n").is_none());
        assert!(parse("---\ncourse: X\n---\n").is_none());
    }
}
