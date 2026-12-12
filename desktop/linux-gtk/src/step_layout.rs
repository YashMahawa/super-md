//! How a presented step lays out: its media (pictures, GIFs, SVG and
//! Mermaid diagrams) and its text either side by side, media over a short
//! caption, or text alone, chosen from the content and the media's shape.
use crate::step_cards::Context;
use gtk::gdk_pixbuf;

/// A step's layout in the presenter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    /// Media on the left (about 58%), text on the right, centred.
    MediaLeft,
    /// Text on the left, media on the right.
    MediaRight,
    /// Media across the top, the text as a caption under it.
    Stacked,
    /// Text alone, large, at a comfortable measure.
    TextOnly,
}

impl Shape {
    /// A layout forced for comparison (`SUPERMD_PRESENTER_LAYOUT=a|b|c|d`).
    pub(super) fn forced() -> Option<Self> {
        match std::env::var("SUPERMD_PRESENTER_LAYOUT").ok()?.as_str() {
            "a" => Some(Self::MediaLeft),
            "b" => Some(Self::MediaRight),
            "c" => Some(Self::Stacked),
            "d" => Some(Self::TextOnly),
            _ => None,
        }
    }

    /// The layout for a step with this media (width / height, when known)
    /// and this much text (in characters, markup included).
    pub(super) fn choose(has_media: bool, aspect: Option<f64>, text: usize) -> Self {
        if !has_media {
            return Self::TextOnly;
        }
        if let Some(forced) = Self::forced() {
            return if forced == Self::TextOnly { Self::Stacked } else { forced };
        }
        // A wide picture, or one with nothing to say, takes the full width;
        // a tall or square one sits beside its text.
        // A long explanation sits beside even a wide picture (up to 2:1),
        // rather than shrink under it.
        let aspect = aspect.unwrap_or(1.0);
        if text == 0 || aspect >= 2.0 || (aspect >= 1.45 && text < 220) {
            Self::Stacked
        } else {
            Self::MediaLeft
        }
    }
}

/// Split a step's Markdown into its media blocks and the rest, each in
/// source order. A media block is a paragraph holding only an image (or a
/// linked image), or an `svg` / `mermaid` fence.
pub(super) fn split_media(markdown: &str) -> (String, String) {
    let mut media = Vec::new();
    let mut text = Vec::new();
    let mut block = Vec::new();
    let mut fence: Option<(char, usize, bool)> = None;
    let flush = |block: &mut Vec<&str>, media: &mut Vec<String>, text: &mut Vec<String>, is_media: bool| {
        if !block.is_empty() {
            let joined = block.join("\n");
            if is_media { media.push(joined) } else { text.push(joined) }
            block.clear();
        }
    };
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if let Some((mark, length, is_media)) = fence {
            block.push(line);
            let run = trimmed.chars().take_while(|c| *c == mark).count();
            if run >= length && trimmed[run * mark.len_utf8()..].trim().is_empty() {
                fence = None;
                flush(&mut block, &mut media, &mut text, is_media);
            }
            continue;
        }
        let mark = trimmed.chars().next().filter(|c| *c == '`' || *c == '~');
        if let Some(mark) = mark {
            let length = trimmed.chars().take_while(|c| *c == mark).count();
            if length >= 3 {
                let paragraph = !block.is_empty() && block.iter().all(|line| image_line(line));
                flush(&mut block, &mut media, &mut text, paragraph);
                let language = trimmed[length * mark.len_utf8()..].trim().split_whitespace().next().unwrap_or("");
                let language = smd_document::fence_language(language).to_ascii_lowercase();
                let is_media = matches!(language.as_str(), "svg" | "mermaid")
                    || smd_document::visual::is_visual(&language);
                block.push(line);
                fence = Some((mark, length, is_media));
                continue;
            }
        }
        if line.trim().is_empty() {
            let is_media = !block.is_empty() && block.iter().all(|line| image_line(line));
            flush(&mut block, &mut media, &mut text, is_media);
            continue;
        }
        block.push(line);
    }
    let is_media = fence.is_some_and(|(_, _, is_media)| is_media)
        || (fence.is_none() && !block.is_empty() && block.iter().all(|line| image_line(line)));
    flush(&mut block, &mut media, &mut text, is_media);
    (media.join("\n\n"), text.join("\n\n"))
}

/// A line that is only an image, or a linked image.
fn image_line(line: &str) -> bool {
    let line = line.trim();
    let inner = line.strip_prefix('[').and_then(|rest| rest.rsplit_once("](")).map_or(line, |(image, _)| image);
    inner.starts_with("![") && inner.ends_with(')') && inner.contains("](")
}

/// The first media block's width / height, from its SVG size or the
/// picture file's header (`None` for Mermaid or when unknown).
/// The target of a Markdown image: `<path with spaces>` or a bare path,
/// without its optional title.
fn image_target(image: &str) -> Option<&str> {
    let target = image.rsplit_once("](")?.1;
    match target.strip_prefix('<') {
        Some(rest) => Some(&rest[..rest.find('>')?]),
        None => target[..target.find(')')?].split_whitespace().next(),
    }
}

pub(super) fn aspect(media: &str, context: &Context) -> Option<f64> {
    let svg = |source: &str| -> Option<f64> {
        let tag = source.find("<svg").map(|at| &source[at..])?;
        let tag = &tag[..tag.find('>')?];
        let attribute = |name: &str| -> Option<&str> {
            let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
            Some(&tag[at..at + tag[at..].find('"')?])
        };
        if let Some(view) = attribute("viewBox") {
            let numbers: Vec<f64> = view.split([' ', ',']).filter_map(|part| part.trim().parse().ok()).collect();
            if numbers.len() == 4 && numbers[2] > 0.0 && numbers[3] > 0.0 {
                return Some(numbers[2] / numbers[3]);
            }
        }
        let number = |value: &str| value.trim_end_matches("px").parse::<f64>().ok().filter(|value| *value > 0.0);
        Some(number(attribute("width")?)? / number(attribute("height")?)?)
    };
    let first = media.split("\n\n").next()?.trim();
    if first.starts_with("```") || first.starts_with("~~~") {
        return if first.contains("<svg") { svg(first) } else { None };
    }
    let target = image_target(first)?;
    match crate::assets::Image::resolve_titled(&context.file, &context.format, target, "")? {
        crate::assets::Image::Svg(source) => svg(&source),
        crate::assets::Image::Local(path) => {
            if path.extension().is_some_and(|suffix| suffix.eq_ignore_ascii_case("svg")) {
                svg(&std::fs::read_to_string(path).ok()?)
            } else {
                let (_, width, height) = gdk_pixbuf::Pixbuf::file_info(&path)?;
                (height > 0).then(|| f64::from(width) / f64::from(height))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{image_target, split_media, Shape};

    #[test]
    fn image_targets_lose_brackets_and_titles() {
        assert_eq!(image_target("![a](<assets/my tree.svg>)"), Some("assets/my tree.svg"));
        assert_eq!(image_target("![a](assets/t.svg \"Tree\")"), Some("assets/t.svg"));
        assert_eq!(image_target("![a](t.png)"), Some("t.png"));
    }

    #[test]
    fn media_blocks_split_from_text_in_order() {
        let step = "Choose the **last** element.\n\n![Quicksort](assets/q.gif)\n\nMore text.\n\n```mermaid\nflowchart TD\n  A --> B\n```\n\n```python\nprint(1)\n```\n\n[![Linked](a.png)](https://x)";
        let (media, text) = split_media(step);
        assert_eq!(media, "![Quicksort](assets/q.gif)\n\n```mermaid\nflowchart TD\n  A --> B\n```\n\n[![Linked](a.png)](https://x)");
        assert_eq!(text, "Choose the **last** element.\n\nMore text.\n\n```python\nprint(1)\n```");
        let (media, text) = split_media("Inline ![x](y.png) in a sentence.");
        assert!(media.is_empty());
        assert_eq!(text, "Inline ![x](y.png) in a sentence.");
    }

    #[test]
    fn shapes_follow_the_media_and_the_text() {
        let long = 200;
        assert_eq!(Shape::choose(false, None, long), Shape::TextOnly);
        assert_eq!(Shape::choose(true, Some(2.4), long), Shape::Stacked);
        assert_eq!(Shape::choose(true, Some(0.8), long), Shape::MediaLeft);
        assert_eq!(Shape::choose(true, None, long), Shape::MediaLeft);
        assert_eq!(Shape::choose(true, Some(0.8), 40), Shape::MediaLeft);
        assert_eq!(Shape::choose(true, Some(0.8), 0), Shape::Stacked);
        // A 16:9 GIF: over a short caption, beside a long explanation.
        assert_eq!(Shape::choose(true, Some(1.78), 80), Shape::Stacked);
        assert_eq!(Shape::choose(true, Some(1.78), 400), Shape::MediaLeft);
    }
}
