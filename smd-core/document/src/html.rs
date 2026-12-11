//! The small subset of raw HTML that notes (and GitHub READMEs) use for
//! layout: pictures with a size, links, centred paragraphs, line breaks,
//! sub/superscripts, emphasis, keys and collapsible `<details>`.
//!
//! Nothing here runs or styles anything. A tag is *supported* when its
//! element is on the list below and it carries nothing risky (an event
//! handler, a `javascript:` URL); every other tag, `<script>`, `<style>`
//! and `<iframe>` included, stays in the note as literal text.

use std::borrow::Cow;
use std::ops::Range;

/// The elements Reze renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    Bold,
    Italic,
    Code,
    Kbd,
    Sub,
    Sup,
    Link,
    Image,
    Break,
    /// `<p>`.
    Paragraph,
    Div,
    /// `<h1>`…`<h6>`.
    Heading(u8),
    Details,
    Summary,
    /// `<picture>`: transparent; its `<img>` is the picture.
    Picture,
    /// `<source>` inside `<picture>`: an alternative file, dropped.
    Source,
}

impl Element {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "b" | "strong" => Self::Bold,
            "i" | "em" => Self::Italic,
            "code" => Self::Code,
            "kbd" => Self::Kbd,
            "sub" => Self::Sub,
            "sup" => Self::Sup,
            "a" => Self::Link,
            "img" => Self::Image,
            "br" => Self::Break,
            "p" => Self::Paragraph,
            "div" => Self::Div,
            "details" => Self::Details,
            "summary" => Self::Summary,
            "picture" => Self::Picture,
            "source" => Self::Source,
            _ => match name.as_bytes() {
                [b'h', level @ b'1'..=b'6'] => Self::Heading(level - b'0'),
                _ => return None,
            },
        })
    }

    /// Elements without content or closing tag.
    pub fn is_void(self) -> bool {
        matches!(self, Self::Image | Self::Break | Self::Source)
    }

    /// Elements that start their own block (only honoured in HTML blocks;
    /// inside a paragraph they stay literal).
    pub fn is_block(self) -> bool {
        matches!(
            self,
            Self::Paragraph | Self::Div | Self::Heading(_) | Self::Details | Self::Summary | Self::Picture | Self::Source
        )
    }
}

/// Horizontal alignment from `align="…"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

impl Align {
    pub fn is_start(&self) -> bool {
        *self == Self::Start
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "center" | "middle" => Some(Self::Center),
            "right" | "end" => Some(Self::End),
            "left" | "start" | "justify" => Some(Self::Start),
            _ => None,
        }
    }
}

/// One parsed tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlTag {
    /// Lower-case element name.
    pub name: String,
    pub closing: bool,
    pub self_closing: bool,
    /// Lower-case names; values with entities decoded.
    pub attributes: Vec<(String, String)>,
}

impl HtmlTag {
    /// Parse one complete tag, `<…>` included. `None` when `raw` is not a
    /// start or end tag (a comment, a declaration, plain text).
    pub fn parse(raw: &str) -> Option<Self> {
        let inner = raw.strip_prefix('<')?.strip_suffix('>')?;
        let (closing, inner) = match inner.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, inner),
        };
        let name_len = inner
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
            .count();
        if name_len == 0 || !inner.as_bytes()[0].is_ascii_alphabetic() {
            return None;
        }
        let name = inner[..name_len].to_ascii_lowercase();
        let mut rest = &inner[name_len..];
        if !rest.is_empty() && !rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '/') {
            return None;
        }
        let mut attributes = Vec::new();
        let mut self_closing = false;
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            if rest == "/" {
                self_closing = true;
                break;
            }
            if let Some(after) = rest.strip_prefix('/') {
                rest = after;
                continue;
            }
            let key_len = rest
                .find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/' || c == '>')
                .unwrap_or(rest.len());
            if key_len == 0 {
                return None;
            }
            let key = rest[..key_len].to_ascii_lowercase();
            rest = rest[key_len..].trim_start();
            let value = if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                let (value, remainder) = match after.chars().next() {
                    Some(quote @ ('"' | '\'')) => {
                        let body = &after[1..];
                        let end = body.find(quote)?;
                        (&body[..end], &body[end + 1..])
                    }
                    _ => {
                        let end = after.find(|c: char| c.is_ascii_whitespace()).unwrap_or(after.len());
                        (&after[..end], &after[end..])
                    }
                };
                rest = remainder;
                decode_entities(value).into_owned()
            } else {
                String::new()
            };
            attributes.push((key, value));
        }
        if closing && (self_closing || !attributes.is_empty()) {
            return None;
        }
        Some(Self { name, closing, self_closing, attributes })
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The element when Reze renders this tag; `None` keeps it literal.
    pub fn supported(&self) -> Option<Element> {
        let element = Element::from_name(&self.name)?;
        if self.closing && element.is_void() && element != Element::Source {
            // `</br>`, `</img>`: not real tags.
            return None;
        }
        for (key, value) in &self.attributes {
            if key.starts_with("on") || matches!(key.as_str(), "srcdoc" | "formaction") {
                return None;
            }
            if !safe_url(key, value, element) {
                return None;
            }
        }
        if element == Element::Image && self.attribute("src").is_none_or(|src| src.trim().is_empty()) {
            return None;
        }
        Some(element)
    }

    pub fn align(&self) -> Option<Align> {
        self.attribute("align").and_then(Align::parse)
    }

    /// `width`/`height` in CSS pixels; percentages and other units are
    /// left to the platform's own fitting (`None`).
    pub fn pixels(&self, name: &str) -> Option<u32> {
        let value = self.attribute(name)?.trim();
        let digits = value.strip_suffix("px").unwrap_or(value).trim();
        let number: f64 = digits.parse().ok()?;
        (number.is_finite() && number >= 1.0).then(|| number.round().min(8192.0) as u32)
    }
}

/// No script URLs anywhere; `data:` only as a picture's own pixels. URL
/// attributes follow the shared link allowlist (`links::classify`): web,
/// mail, in-note anchors and local paths, never other schemes or network
/// paths such as `\\host\share`.
fn safe_url(key: &str, value: &str, element: Element) -> bool {
    let squeezed: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .take(16)
        .collect::<String>()
        .to_ascii_lowercase();
    if squeezed.starts_with("javascript:") || squeezed.starts_with("vbscript:") {
        return false;
    }
    let picture = matches!(element, Element::Image | Element::Source) && matches!(key, "src" | "srcset");
    match key {
        "href" | "src" | "xlink:href" | "poster" | "cite" | "background" | "action" | "data" | "lowsrc" | "longdesc" => {
            crate::links::safe_attribute_url(value, picture)
        }
        // `a.png 1x, b.png 2x`: every candidate URL must pass.
        "srcset" => value
            .split(',')
            .filter_map(|candidate| candidate.split_whitespace().next())
            .all(|url| crate::links::safe_attribute_url(url, picture)),
        _ if squeezed.starts_with("data:") => false,
        _ => true,
    }
}

/// A piece of an HTML fragment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    Text(&'a str),
    Tag(&'a str),
    Comment(&'a str),
    /// A tag or comment cut off at the end of the input.
    Unfinished(&'a str),
}

/// Split `html` into text, tags and comments, with byte ranges.
pub fn tokens(html: &str) -> Vec<(Range<usize>, Token<'_>)> {
    let bytes = html.as_bytes();
    let mut out = Vec::new();
    let mut text_start = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'<' {
            at += 1;
            continue;
        }
        let rest = &html[at..];
        let end = if rest.starts_with("<!--") {
            match rest[4..].find("-->") {
                Some(close) => Some((at + 4 + close + 3, true)),
                None => {
                    push_text(&mut out, html, text_start, at);
                    out.push((at..html.len(), Token::Unfinished(rest)));
                    return out;
                }
            }
        } else if rest.len() > 1 && (bytes[at + 1].is_ascii_alphabetic() || (bytes[at + 1] == b'/' && bytes.get(at + 2).is_some_and(u8::is_ascii_alphabetic))) {
            match tag_end(rest) {
                Some(len) => Some((at + len, false)),
                None => {
                    push_text(&mut out, html, text_start, at);
                    out.push((at..html.len(), Token::Unfinished(rest)));
                    return out;
                }
            }
        } else {
            None
        };
        match end {
            Some((end, comment)) => {
                push_text(&mut out, html, text_start, at);
                let raw = &html[at..end];
                out.push((at..end, if comment { Token::Comment(raw) } else { Token::Tag(raw) }));
                at = end;
                text_start = end;
            }
            None => at += 1,
        }
    }
    push_text(&mut out, html, text_start, html.len());
    out
}

fn push_text<'a>(out: &mut Vec<(Range<usize>, Token<'a>)>, html: &'a str, from: usize, to: usize) {
    if from < to {
        out.push((from..to, Token::Text(&html[from..to])));
    }
}

/// Length of the tag at the start of `rest` (through its `>`), quotes respected.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    for (index, byte) in rest.bytes().enumerate().skip(1) {
        match (quote, byte) {
            (Some(open), _) if byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(index + 1),
            (None, b'<') => return None,
            _ => {}
        }
    }
    None
}

/// Whether `html` holds a tag Reze renders (so an HTML block is read as
/// HTML rather than shown as written).
pub fn has_supported_tag(html: &str) -> bool {
    tokens(html).iter().any(|(_, token)| match token {
        Token::Tag(raw) => HtmlTag::parse(raw).and_then(|tag| tag.supported()).is_some(),
        _ => false,
    })
}

/// Character references: the named ones notes use, and numeric ones.
pub fn decode_entities(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest[1..].find(';').filter(|end| *end <= 32).and_then(|end| {
            let name = &rest[1..1 + end];
            let character = if let Some(number) = name.strip_prefix('#') {
                let value = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(value).filter(|c| *c != '\0')?
            } else {
                named_entity(name)?
            };
            Some((character, end + 2))
        });
        match decoded {
            Some((character, len)) => {
                out.push(character);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "middot" => '·',
        "bull" => '•',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "times" => '×',
        "divide" => '÷',
        "rarr" => '→',
        "larr" => '←',
        "uarr" => '↑',
        "darr" => '↓',
        "harr" => '↔',
        "check" => '✓',
        "deg" => '°',
        "plusmn" => '±',
        "laquo" => '«',
        "raquo" => '»',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "emsp" => '\u{2003}',
        "ensp" => '\u{2002}',
        "thinsp" => '\u{2009}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        _ => return None,
    })
}

/// A collapsible `<details>` section, on its summary block: the `body`
/// blocks right after the summary are what it shows and hides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    /// `<details open>`: shown at first.
    pub open: bool,
    pub body: usize,
}

/// A picture's size from `<img width height>`, in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSize {
    /// Index of the picture's run in its block.
    pub run: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_parse_with_quoted_and_bare_attributes() {
        let tag = HtmlTag::parse(r#"<img src="docs/a b.svg" width=112 height='64px' alt="Reze &amp; co">"#).unwrap();
        assert_eq!(tag.name, "img");
        assert_eq!(tag.attribute("src"), Some("docs/a b.svg"));
        assert_eq!(tag.attribute("alt"), Some("Reze & co"));
        assert_eq!((tag.pixels("width"), tag.pixels("height")), (Some(112), Some(64)));
        assert_eq!(tag.supported(), Some(Element::Image));
        let closing = HtmlTag::parse("</P>").unwrap();
        assert!(closing.closing && closing.name == "p");
        assert!(HtmlTag::parse("<br/>").unwrap().self_closing);
        assert_eq!(HtmlTag::parse("<details open>").unwrap().attribute("open"), Some(""));
        assert_eq!(HtmlTag::parse(r#"<p align="CENTER">"#).unwrap().align(), Some(Align::Center));
        assert_eq!(HtmlTag::parse("<img src=a.png width=100%>").unwrap().pixels("width"), None);
        assert!(HtmlTag::parse("<!-- note -->").is_none());
        assert!(HtmlTag::parse("< b>").is_none());
        assert!(HtmlTag::parse("<a+b>").is_none());
    }

    #[test]
    fn risky_tags_and_attributes_are_not_supported() {
        for raw in [
            "<script>",
            "<style>",
            "<iframe src=x>",
            "<object>",
            "<span>",
            r#"<img src="a.png" onerror="alert(1)">"#,
            r#"<a href="javascript:alert(1)">"#,
            r#"<a href=" JaVa&#x53;cript:alert(1)">"#,
            r#"<a href="data:text/html,hi">"#,
            r#"<img src="data:text/html,hi">"#,
            "<img alt=nothing>",
            "<b onclick=x>",
            "</br>",
        ] {
            let tag = HtmlTag::parse(raw);
            assert!(tag.as_ref().and_then(HtmlTag::supported).is_none(), "{raw} → {tag:?}");
        }
        assert!(HtmlTag::parse(r#"<img src="data:image/png;base64,AAAA">"#).unwrap().supported().is_some());
        assert!(HtmlTag::parse(r#"<a href="https://example.com" target="_blank">"#).unwrap().supported().is_some());
    }

    #[test]
    fn tokens_split_text_tags_and_comments() {
        let html = "a <b>bold</b> 1 < 2 <!-- hidden --> <img src=\"x>y\"> <br";
        let pieces: Vec<_> = tokens(html).into_iter().map(|(_, token)| token).collect();
        assert_eq!(
            pieces,
            vec![
                Token::Text("a "),
                Token::Tag("<b>"),
                Token::Text("bold"),
                Token::Tag("</b>"),
                Token::Text(" 1 < 2 "),
                Token::Comment("<!-- hidden -->"),
                Token::Text(" "),
                Token::Tag("<img src=\"x>y\">"),
                Token::Text(" "),
                Token::Unfinished("<br"),
            ]
        );
        assert!(has_supported_tag("<p align=center>"));
        assert!(!has_supported_tag("<table><tr><td>x</td></tr></table>"));
    }

    #[test]
    fn entities_decode() {
        assert_eq!(decode_entities("a &amp; b &middot; &#169; &#x2192; &nbsp;"), "a & b · © → \u{a0}");
        assert_eq!(decode_entities("AT&T &unknown; &#0;"), "AT&T &unknown; &#0;");
    }
}
