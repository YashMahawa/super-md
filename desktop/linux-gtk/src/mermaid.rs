use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn render(markdown: &str, dark: bool) -> Option<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64()
        * 1000.0;
    let rendered = ondine::render(markdown, r#"{"fontSize":18,"links":false,"images":false,"responsive":false,"autoDirection":false,"outputLimit":1000000}"#, now).ok()?;
    inline_theme(&rendered.svg, dark)
}

fn inline_theme(source: &str, dark: bool) -> Option<String> {
    let parsed = roxmltree::Document::parse(source).ok()?;
    let root = parsed.root_element();
    if root.tag_name().name() != "svg" {
        return None;
    }
    let (background, foreground, surface, alternate, accent) = if dark {
        ("#211a14", "#f6e7d9", "#342820", "#514033", "#f1bf8d")
    } else {
        ("#fffaf5", "#291e15", "#f6ebe1", "#ecdccf", "#805326")
    };
    let mut variables: HashMap<&str, &str> = HashMap::from([
        ("--ondine-bg", background),
        ("--ondine-fg", foreground),
        ("--ondine-surface", surface),
        ("--ondine-surface-alt", alternate),
        ("--ondine-accent", accent),
        ("--ondine-radius", "8px"),
    ]);
    for declaration in root.attribute("style").unwrap_or("").split(';') {
        if let Some((name, value)) = declaration.split_once(':') {
            if name.trim().starts_with("--") {
                variables.entry(name.trim()).or_insert(value.trim());
            }
        }
    }
    let mut result = String::with_capacity(source.len());
    let mut offset = 0;
    // Only replace attribute values so a literal label such as var(--example)
    // survives compilation and layout.
    for node in root.descendants().filter(|node| node.is_element()) {
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.value().contains("var("))
        {
            let raw = attribute.value();
            let mut style = String::new();
            let input = if attribute.name() == "style" {
                for declaration in raw
                    .split(';')
                    .filter(|item| !item.trim_start().starts_with("--"))
                {
                    style.push_str(declaration);
                    style.push(';');
                }
                &style
            } else {
                raw
            };
            let value = resolve(input, &variables, 0)?;
            let range = attribute.range_value();
            result.push_str(&source[offset..range.start]);
            for ch in value.chars() {
                match ch {
                    '&' => result.push_str("&amp;"),
                    '<' => result.push_str("&lt;"),
                    '>' => result.push_str("&gt;"),
                    '"' => result.push_str("&quot;"),
                    '\'' => result.push_str("&apos;"),
                    _ => result.push(ch),
                }
            }
            offset = range.end;
        }
    }
    result.push_str(&source[offset..]);
    (result.len() <= 1_000_000).then_some(result)
}

fn resolve(mut input: &str, variables: &HashMap<&str, &str>, depth: usize) -> Option<String> {
    if depth > 12 || input.len() > 100_000 {
        return None;
    }
    let mut result = String::new();
    while let Some(start) = input.find("var(") {
        result.push_str(&input[..start]);
        let arguments = &input[start + 4..];
        let mut nesting = 1;
        let mut comma = None;
        let end = arguments.char_indices().find_map(|(index, ch)| {
            match ch {
                '(' => nesting += 1,
                ')' => nesting -= 1,
                ',' if nesting == 1 && comma.is_none() => comma = Some(index),
                _ => {}
            }
            (nesting == 0).then_some(index)
        })?;
        let name = arguments[..comma.unwrap_or(end)].trim();
        let value = variables
            .get(name)
            .copied()
            .or_else(|| comma.map(|index| arguments[index + 1..end].trim()))?;
        result.push_str(&resolve(value, variables, depth + 1)?);
        if result.len() > 1_000_000 {
            return None;
        }
        input = &arguments[end + 1..];
    }
    result.push_str(input);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_flowchart_is_drawable_and_keeps_label_literals() {
        let svg = render("flowchart LR\nA[\"var(--example)\"] --> B[Done]", true).unwrap();
        assert!(svg.contains("<text") && svg.contains("var(--example)") && svg.contains("Done"));
        let xml = roxmltree::Document::parse(&svg).unwrap();
        assert!(xml
            .descendants()
            .filter(|node| node.is_element())
            .all(|node| {
                node.attributes()
                    .all(|attribute| !attribute.value().contains("var("))
            }));
        let layout = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).unwrap();
        assert!(!layout.root().children().is_empty());
    }

    #[test]
    fn nested_fallbacks_resolve_and_cycles_fail() {
        let variables = HashMap::from([("--x", "var(--y, rgb(1,2,3))"), ("--loop", "var(--loop)")]);
        assert_eq!(
            resolve("fill: var(--x)", &variables, 0).as_deref(),
            Some("fill: rgb(1,2,3)")
        );
        assert!(resolve("var(--loop)", &variables, 0).is_none());
    }

    #[test]
    fn sequence_messages_use_visible_ink_in_each_theme() {
        let source = "sequenceDiagram\nA->>B: Open diagram";
        for (dark, ink) in [(true, "#f6e7d9"), (false, "#291e15")] {
            let svg = render(source, dark).unwrap();
            let xml = roxmltree::Document::parse(&svg).unwrap();
            let label = xml
                .descendants()
                .find(|node| node.has_tag_name("text") && node.text() == Some("Open diagram"))
                .unwrap();
            assert_eq!(
                label.ancestors().find_map(|node| node.attribute("fill")),
                Some(ink)
            );
        }
    }
}
