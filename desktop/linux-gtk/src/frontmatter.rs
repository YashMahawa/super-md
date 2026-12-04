//! The reader's document properties card (`src/components/DocumentProperties.tsx`).
//! Only the common YAML shapes Super MD notes use are understood: scalars,
//! quoted strings, flow lists `[a, b]` and block lists of `- item`.
use gtk::prelude::*;
use crate::i18n::tr;

#[derive(Debug, Default, PartialEq)]
pub(super) struct Properties {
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
pub(super) fn parse(markdown: &str) -> Option<Properties> {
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

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(false)
        .css_classes([class])
        .build();
    label.set_halign(gtk::Align::Start);
    label
}

fn badges(items: &[String], subtle: bool) -> gtk::FlowBox {
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(6)
        .row_spacing(6)
        .min_children_per_line(1)
        .max_children_per_line(64)
        .homogeneous(false)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .css_classes(["document-property-badges"])
        .build();
    for item in items {
        let badge = label(item, "document-property-badge");
        if subtle {
            badge.add_css_class("document-property-badge--subtle");
        }
        flow.insert(&badge, -1);
    }
    flow
}

pub(super) fn widget(properties: &Properties) -> gtk::Widget {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .css_classes(["document-properties"])
        .build();
    card.update_property(&[gtk::accessible::Property::Label(tr("Document properties"))]);
    if properties.title.is_some() || properties.subtitle.is_some() {
        let heading = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .css_classes(["document-properties-heading"])
            .build();
        if let Some(title) = &properties.title {
            heading.append(&label(title, "document-properties-title"));
        }
        if let Some(subtitle) = &properties.subtitle {
            heading.append(&label(subtitle, "document-properties-subtitle"));
        }
        card.append(&heading);
    }
    let rows: Vec<(&str, gtk::Widget)> = [
        (!properties.authors.is_empty())
            .then(|| (tr("Author"), label(&properties.authors.join(", "), "document-property-value").upcast())),
        properties
            .date
            .as_ref()
            .map(|date| (tr("Date"), label(date, "document-property-value").upcast())),
        properties
            .description
            .as_ref()
            .map(|text| (tr("Description"), label(text, "document-property-value").upcast())),
        (!properties.tags.is_empty()).then(|| (tr("Tags"), badges(&properties.tags, false).upcast())),
        (!properties.aliases.is_empty()).then(|| (tr("Aliases"), badges(&properties.aliases, true).upcast())),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !rows.is_empty() {
        if let Some(heading) = card.first_child() {
            heading.add_css_class("with-rows");
        }
        let grid = gtk::Grid::builder()
            .row_spacing(8)
            .column_spacing(10)
            .css_classes(["document-properties-list"])
            .build();
        for (row, (name, value)) in rows.into_iter().enumerate() {
            let name = label(&name.to_uppercase(), "document-property-label");
            name.set_valign(gtk::Align::Baseline);
            name.set_width_request(76);
            value.set_hexpand(true);
            grid.attach(&name, 0, row as i32, 1, 1);
            grid.attach(&value, 1, row as i32, 1, 1);
        }
        card.append(&grid);
    }
    card.upcast()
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
