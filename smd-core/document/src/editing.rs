//! Editing transforms shared by the native editors: list continuation,
//! inline toggles, auto-pairing, paste conversion (links, YouTube cards,
//! HTML), note-name matching and scroll mapping. Pure text in, text out;
//! offsets are in characters so hosts can apply them to their buffers.
use regex::Regex;
use std::sync::LazyLock;

/// A replacement of `start..end` (characters into the given text) with
/// `text`, leaving the selection at `select` (characters into the result).
#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub select: (usize, usize),
}

static LIST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([ \t]*)((?:>[ \t]?)*)(?:([-*+]|(\d{1,9})([.)]))([ \t]+)(\[[ xX]\][ \t]+)?)?").unwrap()
});

/// The structure at the start of a line: indent, quote markers and a list
/// marker (with a task box), and how many characters they take.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LinePrefix {
    pub indent: String,
    pub quote: String,
    pub marker: String,
    pub task: bool,
    pub len: usize,
}

pub fn line_prefix(line: &str) -> LinePrefix {
    let Some(caps) = LIST.captures(line) else { return LinePrefix::default() };
    let text = |index| caps.get(index).map_or("", |m| m.as_str());
    let marker = if caps.get(3).is_some() { format!("{}{}", text(3), text(6)) } else { String::new() };
    LinePrefix {
        indent: text(1).into(),
        quote: text(2).into(),
        marker: format!("{marker}{}", text(7)),
        task: caps.get(7).is_some(),
        len: caps[0].chars().count(),
    }
}

/// What Enter does on a Markdown line.
#[derive(Debug, PartialEq, Eq)]
pub enum Enter {
    /// Insert this text (a newline and the continued marker) at the caret.
    Insert(String),
    /// The item was empty: replace the line's first `len` characters.
    Replace { len: usize, with: String },
    /// Not a list or quote: the toolkit's own newline.
    Default,
}

/// Smart Enter: continue bullets, numbers, tasks and quotes; an empty item
/// ends the list (or steps out one level when nested).
pub fn enter(line: &str, caret: usize) -> Enter {
    let prefix = line_prefix(line);
    if prefix.quote.is_empty() && prefix.marker.is_empty() || caret < prefix.len {
        return Enter::Default;
    }
    let content: String = line.chars().skip(prefix.len).collect();
    if content.trim().is_empty() {
        let with = if !prefix.marker.is_empty() && !prefix.indent.is_empty() {
            // Step out a level, keeping the marker.
            format!("{}{}{}", outdented(&prefix.indent), prefix.quote, prefix.marker.replace("[x]", "[ ]").replace("[X]", "[ ]"))
        } else if !prefix.marker.is_empty() {
            format!("{}{}", prefix.indent, prefix.quote)
        } else {
            // An empty quote line ends the quote: drop one level.
            let quote = prefix.quote.trim_end();
            let mut levels: Vec<&str> = quote.split('>').skip(1).collect();
            levels.pop();
            levels.iter().map(|_| "> ").collect()
        };
        return Enter::Replace { len: prefix.len, with };
    }
    let mut marker = prefix.marker.clone();
    if let Some(caps) = LIST.captures(line) {
        if let Some(number) = caps.get(4).and_then(|m| m.as_str().parse::<u64>().ok()) {
            marker = format!("{}{}{}", number + 1, &caps[5], &caps[6]);
            if prefix.task {
                marker.push_str("[ ] ");
            }
        } else if prefix.task {
            marker = format!("{}{}[ ] ", &caps[3], &caps[6]);
        }
    }
    Enter::Insert(format!("\n{}{}{}", prefix.indent, prefix.quote, marker))
}

fn outdented(indent: &str) -> String {
    if let Some(rest) = indent.strip_prefix('\t') {
        return rest.into();
    }
    let spaces = indent.len() - indent.trim_start_matches(' ').len();
    indent[spaces.min(4)..].into()
}

/// Backspace right after a list marker removes the marker (keeping the
/// indent and quote); returns how many characters before the caret go.
pub fn backspace_marker(line: &str, caret: usize) -> Option<usize> {
    let prefix = line_prefix(line);
    (!prefix.marker.is_empty() && caret == prefix.len).then(|| prefix.marker.chars().count())
}

/// Tab and Shift+Tab on a line: the new indent.
pub fn shift_indent(line: &str, outdent: bool) -> (usize, String) {
    let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let width = indent.chars().count();
    (width, if outdent { outdented(&indent) } else { format!("    {indent}") })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\'' || c == '-'
}

fn word_at(chars: &[char], caret: usize) -> (usize, usize) {
    let mut start = caret;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = caret;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    (start, end)
}

/// Bold, italic, code, strike, maths, highlight: wrap the selection (or the
/// word at the caret) in `marker`, or unwrap it when it is already wrapped.
pub fn toggle_inline(text: &str, start: usize, end: usize, marker: &str) -> Edit {
    let chars: Vec<char> = text.chars().collect();
    let k = marker.chars().count();
    let first = marker.chars().next().unwrap_or('*');
    let (mut start, mut end) = (start.min(end), start.max(end).min(chars.len()));
    let caret = (start == end).then_some(start);
    if start == end {
        (start, end) = word_at(&chars, start);
    } else {
        // "word " → "**word** ": markers hug the text.
        while start < end && chars[start].is_whitespace() {
            start += 1;
        }
        while end > start && chars[end - 1].is_whitespace() {
            end -= 1;
        }
    }
    let run = |mut at: usize, step: isize| {
        let mut count = 0;
        loop {
            let index = if step < 0 { at.checked_sub(1) } else { Some(at).filter(|i| *i < chars.len()) };
            match index {
                Some(i) if chars[i] == first => {
                    count += 1;
                    at = if step < 0 { i } else { i + 1 };
                }
                _ => return count,
            }
        }
    };
    let single = |n: usize| if k == 1 && "*_".contains(first) { n == 1 || n == 3 } else { n >= k };
    let (left, right) = (run(start, -1), run(end, 1));
    let inner: String = chars[start..end].iter().collect();
    let shift = caret.map(|c| c - start);
    if single(left.min(right)) && left.min(right) >= k {
        let select = shift.map_or((start - k, end - k), |s| (start - k + s, start - k + s));
        return Edit { start: start - k, end: end + k, text: inner, select };
    }
    let selected = &chars[start..end];
    if selected.len() >= 2 * k
        && selected[..k].iter().all(|c| *c == first)
        && selected[selected.len() - k..].iter().all(|c| *c == first)
    {
        let stripped: String = selected[k..selected.len() - k].iter().collect();
        let length = stripped.chars().count();
        return Edit { start, end, text: stripped, select: (start, start + length) };
    }
    let length = end - start;
    let text = format!("{marker}{inner}{marker}");
    let select = match shift {
        Some(s) => (start + k + s, start + k + s),
        None => (start + k, start + k + length),
    };
    Edit { start, end, text, select }
}

/// Ctrl+K: `[selection](|)`, or `[|](url)` when the selection is a URL.
pub fn make_link(text: &str, start: usize, end: usize) -> Edit {
    let chars: Vec<char> = text.chars().collect();
    let (start, end) = if start == end { word_at(&chars, start) } else { (start.min(end), start.max(end)) };
    let inner: String = chars[start..end].iter().collect();
    if is_url(inner.trim()) {
        return Edit { start, end, text: format!("[]({})", inner.trim()), select: (start + 1, start + 1) };
    }
    let at = start + 3 + inner.chars().count();
    let select = if inner.is_empty() { (start + 1, start + 1) } else { (at, at) };
    Edit { start, end, text: format!("[{inner}]()"), select }
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})[ \t]+").unwrap());

/// Ctrl+1…6: make the line a heading of `level`, or plain text when it
/// already is one. Returns the new line.
pub fn set_heading(line: &str, level: usize) -> String {
    let (current, body) = match HEADING.captures(line) {
        Some(caps) => (caps[1].len(), &line[caps[0].len()..]),
        None => (0, line),
    };
    if current == level || level == 0 {
        body.into()
    } else {
        format!("{} {body}", "#".repeat(level.min(6)))
    }
}

/// Ctrl+Enter: tick or untick a task; a list item or plain line becomes one.
pub fn toggle_task(line: &str) -> String {
    let prefix = line_prefix(line);
    let start = prefix.indent.len() + prefix.quote.len();
    let rest = &line[start..];
    if prefix.task {
        let marker_end = prefix.marker.find('[').unwrap_or(0);
        let (head, tail) = rest.split_at(marker_end);
        let toggled = if tail.starts_with("[ ]") { tail.replacen("[ ]", "[x]", 1) } else { format!("[ ]{}", &tail[3..]) };
        return format!("{}{}{head}{toggled}", prefix.indent, prefix.quote);
    }
    if !prefix.marker.is_empty() && !prefix.marker.starts_with(|c: char| c.is_ascii_digit()) {
        let marker_len = prefix.marker.len();
        return format!("{}{}{}[ ] {}", prefix.indent, prefix.quote, &rest[..marker_len], &rest[marker_len..]);
    }
    format!("{}{}- [ ] {}", prefix.indent, prefix.quote, rest.trim_start())
}

/// The closing partner of an auto-paired character.
pub fn pair(open: char) -> Option<char> {
    Some(match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        '`' => '`',
        '$' => '$',
        '*' => '*',
        '_' => '_',
        '~' => '~',
        '=' => '=',
        '\'' => '\'',
        _ => return None,
    })
}

/// Whether typing `open` between `before` and `after` (no selection)
/// should also insert its partner. Quotes and maths only pair at a word
/// boundary ("don't", "$5"), emphasis only as `**`.
pub fn should_pair(open: char, before: Option<char>, after: Option<char>) -> bool {
    let free_after = after.is_none_or(|c| c.is_whitespace() || ")]}.,;:!?".contains(c));
    let word_before = before.is_some_and(char::is_alphanumeric);
    match open {
        '(' | '[' | '{' => free_after,
        '"' | '`' => free_after && !word_before,
        '$' => free_after && !word_before && before != Some('\\'),
        // The second `*` of `**` (the first stays, so `* ` bullets work).
        '*' => free_after && before == Some('*'),
        _ => false,
    }
}

/// Typing a closer that is already the next character steps over it.
pub fn steps_over(typed: char, after: Option<char>) -> bool {
    after == Some(typed) && ")]}\"`$*'".contains(typed)
}

pub fn is_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && text.len() > 10
        && text.len() < 4096
        && !text.chars().any(|c| c.is_whitespace() || c.is_control() || c == '<' || c == '>')
        && text.split("://").nth(1).is_some_and(|rest| rest.split('/').next().is_some_and(|host| host.contains('.')))
}

/// A YouTube video: its id and start time in seconds.
#[derive(Debug, PartialEq, Eq)]
pub struct YouTube {
    pub id: String,
    pub start: Option<u32>,
}

pub fn youtube(url: &str) -> Option<YouTube> {
    if !is_url(url) {
        return None;
    }
    let rest = url.split_once("://")?.1;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let host = host.trim_start_matches("www.").trim_start_matches("m.").trim_start_matches("music.");
    let (path, query) = path.split_once('?').map_or((path, ""), |(p, q)| (p, q));
    let path = path.split('#').next().unwrap_or_default();
    let param = |name: &str| {
        query.split(['&', '#']).find_map(|pair| pair.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
    };
    let id = match host {
        "youtu.be" => path.split('/').next(),
        "youtube.com" | "youtube-nocookie.com" => match path.split_once('/') {
            Some(("shorts" | "embed" | "live" | "v", id)) => id.split('/').next(),
            _ if path == "watch" => param("v"),
            _ => None,
        },
        _ => None,
    }?;
    if id.len() != 11 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    let start = param("t").or_else(|| param("start")).and_then(seconds);
    Some(YouTube { id: id.into(), start })
}

fn seconds(text: &str) -> Option<u32> {
    if let Ok(plain) = text.trim_end_matches('s').parse() {
        return Some(plain);
    }
    let (mut total, mut number) = (0u32, 0u32);
    for c in text.chars() {
        match c {
            '0'..='9' => number = number.checked_mul(10)?.checked_add(c as u32 - '0' as u32)?,
            'h' => (total, number) = (total + number * 3600, 0),
            'm' => (total, number) = (total + number * 60, 0),
            's' => (total, number) = (total + number, 0),
            _ => return None,
        }
    }
    Some(total + number)
}

/// The thumbnail URL of a YouTube video.
pub fn youtube_thumbnail(id: &str) -> String {
    format!("https://img.youtube.com/vi/{id}/hqdefault.jpg")
}

/// The video id when `target` is a YouTube thumbnail image URL.
pub fn youtube_thumbnail_id(target: &str) -> Option<&str> {
    let rest = target
        .strip_prefix("https://img.youtube.com/vi/")
        .or_else(|| target.strip_prefix("https://i.ytimg.com/vi/"))?;
    let (id, _) = rest.split_once('/')?;
    (id.len() == 11).then_some(id)
}

/// Portable Markdown for a YouTube card: a thumbnail image that links to
/// the video, as GitHub and Obsidian render it.
pub fn youtube_markdown(url: &str, title: &str) -> Option<String> {
    let video = youtube(url)?;
    let title = escape_brackets(if title.trim().is_empty() { "YouTube video" } else { title.trim() });
    Some(format!("[![{title}]({})]({url})", youtube_thumbnail(&video.id)))
}

fn escape_brackets(text: &str) -> String {
    text.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]")
}

/// Whether the caret after `before` sits in a code block or inline code,
/// where pasted text stays verbatim.
pub fn in_code(before: &str) -> bool {
    let fences = before.lines().filter(|line| line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~")).count();
    let line = before.rsplit('\n').next().unwrap_or_default();
    fences % 2 == 1 || line.matches('`').count() % 2 == 1
}

/// Text to insert for a plain-text paste, or `None` for a verbatim paste:
/// a URL over a selection becomes `[selection](url)`, a YouTube URL a
/// thumbnail card (when `cards`), a bare URL an autolink.
pub fn paste_text(clip: &str, selection: &str, before: &str, cards: bool) -> Option<String> {
    let url = clip.trim();
    if !is_url(url) || in_code(before) {
        return None;
    }
    let selection = selection.trim();
    if !selection.is_empty() && !selection.contains('\n') && !is_url(selection) {
        return Some(format!("[{}]({url})", escape_brackets(selection)));
    }
    // Inside an existing link destination `](…` or `<…`: verbatim.
    if before.ends_with("](") || before.ends_with('<') {
        return None;
    }
    if cards {
        if let Some(card) = youtube_markdown(url, "") {
            return Some(card);
        }
    }
    Some(format!("<{url}>"))
}

/// Rich clipboard HTML as clean Markdown: headings, emphasis, code, links,
/// images, lists, quotes and paragraphs; scripts, styles and attributes go.
pub fn html_to_markdown(html: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<!--.*?-->|<(/?)([a-zA-Z][a-zA-Z0-9]*)((?:[^>"']|"[^"]*"|'[^']*')*)>"#).unwrap()
    });
    static ATTR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\b(href|src|alt)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap());
    let html = html.split_once("<!--StartFragment-->").map_or(html, |(_, rest)| rest);
    let html = html.split_once("<!--EndFragment-->").map_or(html, |(fragment, _)| fragment);
    let mut out = String::new();
    let mut links: Vec<String> = Vec::new();
    let mut lists: Vec<Option<u32>> = Vec::new();
    let (mut quote, mut pre, mut skip) = (0usize, false, 0usize);
    let mut last = 0;
    let newline = |out: &mut String, quote: usize, blank: bool| {
        while out.ends_with([' ', '\t']) {
            out.pop();
        }
        if out.is_empty() {
            return;
        }
        let prefix = "> ".repeat(quote);
        if blank && !out.ends_with("\n\n") && !out.ends_with(&format!("\n{}\n", prefix.trim_end())) {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(prefix.trim_end());
            out.push('\n');
        } else if !out.ends_with('\n') {
            out.push('\n');
        }
    };
    let start_line = |out: &mut String, quote: usize| {
        if out.is_empty() || out.ends_with('\n') {
            out.push_str(&"> ".repeat(quote));
        }
    };
    for caps in TAG.captures_iter(html) {
        let whole = caps.get(0).unwrap();
        if skip == 0 {
            let text = decode_entities(&html[last..whole.start()]);
            if pre {
                out.push_str(&text);
            } else {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let spaced = html[last..whole.start()].starts_with(char::is_whitespace) && !out.ends_with([' ', '\n']) && !out.is_empty();
                if !text.is_empty() {
                    start_line(&mut out, quote);
                    if spaced {
                        out.push(' ');
                    }
                    out.push_str(&escape_inline(&text));
                    if html[..whole.start()].ends_with(char::is_whitespace) {
                        out.push(' ');
                    }
                }
            }
        }
        last = whole.end();
        let Some(name) = caps.get(2) else { continue };
        let name = name.as_str().to_ascii_lowercase();
        let closing = !caps[1].is_empty();
        let attr = |key: &str| {
            ATTR.captures_iter(&caps[3])
                .find(|a| a[1].eq_ignore_ascii_case(key))
                .and_then(|a| a.get(2).or(a.get(3)).or(a.get(4)))
                .map(|m| decode_entities(m.as_str()))
        };
        match (name.as_str(), closing) {
            ("script" | "style" | "head" | "title", false) => skip += 1,
            ("script" | "style" | "head" | "title", true) => skip = skip.saturating_sub(1),
            _ if skip > 0 => {}
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) => {
                newline(&mut out, quote, true);
                start_line(&mut out, quote);
                out.push_str(&"#".repeat(usize::from(name.as_bytes()[1] - b'0')));
                out.push(' ');
            }
            ("p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "table", _) | ("ul" | "ol", true) if lists.is_empty() || !closing => {
                if name == "ul" || name == "ol" {
                    lists.pop();
                }
                newline(&mut out, quote, name != "div");
            }
            ("ul", false) => {
                newline(&mut out, quote, lists.is_empty());
                lists.push(None);
            }
            ("ol", false) => {
                newline(&mut out, quote, lists.is_empty());
                lists.push(Some(1));
            }
            ("ul" | "ol", true) => {
                lists.pop();
                newline(&mut out, quote, lists.is_empty());
            }
            ("li", false) => {
                newline(&mut out, quote, false);
                start_line(&mut out, quote);
                out.push_str(&"    ".repeat(lists.len().saturating_sub(1)));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str("- "),
                }
            }
            ("tr", true) => newline(&mut out, quote, false),
            ("td" | "th", true) => out.push(' '),
            ("br", _) => {
                out.push('\n');
            }
            ("hr", _) => {
                newline(&mut out, quote, true);
                out.push_str("---\n\n");
            }
            ("blockquote", false) => {
                newline(&mut out, quote, true);
                quote += 1;
            }
            ("blockquote", true) => {
                quote = quote.saturating_sub(1);
                newline(&mut out, quote, true);
            }
            ("strong" | "b", _) => out.push_str("**"),
            ("em" | "i", _) => out.push('*'),
            ("s" | "del" | "strike", _) => out.push_str("~~"),
            ("code", _) if !pre => out.push('`'),
            ("pre", false) => {
                newline(&mut out, quote, true);
                out.push_str("```\n");
                pre = true;
            }
            ("pre", true) => {
                pre = false;
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("```\n\n");
            }
            ("a", false) => {
                links.push(attr("href").unwrap_or_default());
                out.push('[');
            }
            ("a", true) => {
                let href = links.pop().unwrap_or_default();
                if href.is_empty() || href.starts_with("javascript:") {
                    if let Some(at) = out.rfind('[') {
                        out.remove(at);
                    }
                } else {
                    out.push_str(&format!("]({})", link_destination(&href)));
                }
            }
            ("img", _) => {
                if let Some(src) = attr("src").filter(|src| !src.starts_with("data:") || src.len() < 2_000_000) {
                    start_line(&mut out, quote);
                    out.push_str(&format!("![{}]({})", escape_brackets(&attr("alt").unwrap_or_default()), link_destination(&src)));
                }
            }
            _ => {}
        }
    }
    if skip == 0 {
        let tail = decode_entities(&html[last..]);
        out.push_str(&escape_inline(&tail.split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    // Empty emphasis left by styled spaces.
    let out = out.replace("****", "").replace("** **", " ");
    let mut lines: Vec<&str> = out.lines().map(str::trim_end).collect();
    // A quote's closing paragraph gap leaves a bare `>` before the blank.
    for index in 0..lines.len() {
        if lines[index] == ">" && lines.get(index + 1).is_none_or(|next| next.is_empty()) {
            lines[index] = "";
        }
    }
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n").trim().to_string()
}

fn link_destination(href: &str) -> String {
    if href.contains([' ', '(', ')']) { format!("<{href}>") } else { href.into() }
}

fn escape_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "*_`[]<>\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest[..rest.len().min(12)].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|n| n.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A note name as links compare it: no folder, no extension, case and
/// runs of spaces, dashes and underscores folded.
pub fn note_key(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = name.to_lowercase();
    let stem = [".md", ".smd", ".markdown", ".fmd"]
        .iter()
        .find_map(|suffix| lower.strip_suffix(suffix))
        .unwrap_or(&lower);
    stem.split(|c: char| c.is_whitespace() || c == '_' || c == '-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Fuzzy match for `[[` completion and the switcher: every query character
/// in order; contiguous runs, word starts and a prefix score higher.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    let query: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if query.is_empty() {
        return Some(0);
    }
    let lower: Vec<char> = candidate.to_lowercase().chars().collect();
    let (mut score, mut at, mut previous) = (0i64, 0usize, None::<usize>);
    for q in &query {
        let found = (at..lower.len()).find(|i| lower[*i] == *q)?;
        score += 10;
        if previous == Some(found.wrapping_sub(1)) {
            score += 15;
        }
        if found == 0 || !lower[found - 1].is_alphanumeric() {
            score += 20;
        }
        score -= (found - at) as i64;
        previous = Some(found);
        at = found + 1;
    }
    Some(score - lower.len() as i64 / 4)
}

/// The character offset of the line carrying block id `^id`.
pub fn block_offset(text: &str, id: &str) -> Option<usize> {
    let id = id.trim_start_matches('^');
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end();
        if let Some(head) = trimmed.strip_suffix(id).and_then(|head| head.strip_suffix('^')) {
            if head.is_empty() || head.ends_with(char::is_whitespace) {
                return Some(offset);
            }
        }
        offset += line.chars().count();
    }
    None
}

/// Map a position through sorted anchor pairs (source → rendered), linear
/// between neighbours; before the first and after the last, offset.
pub fn interpolate(anchors: &[(f64, f64)], x: f64) -> f64 {
    let Some(first) = anchors.first() else { return x };
    let after = anchors.partition_point(|(from, _)| *from <= x);
    if after == 0 {
        return first.1 - (first.0 - x);
    }
    let (a, b) = (anchors[after - 1], anchors.get(after).copied());
    match b {
        Some(b) if b.0 > a.0 => a.1 + (x - a.0) * (b.1 - a.1) / (b.0 - a.0),
        _ => a.1 + (x - a.0),
    }
}

/// A file name for a pasted or dropped image: `stem-YYYYMMDD-HHMMSS.ext`,
/// safe for `.smd` assets (ASCII letters, digits, `-`, `_`, `.`).
pub fn asset_file_name(stem: &str, stamp: &str, extension: &str) -> String {
    let mut clean: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .collect();
    while clean.contains("--") {
        clean = clean.replace("--", "-");
    }
    let clean = clean.trim_matches('-');
    let clean = if clean.is_empty() { "image" } else { &clean[..clean.len().min(60)] };
    format!("{clean}-{stamp}.{}", extension.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continues_and_ends_lists_and_quotes() {
        assert_eq!(enter("- item", 6), Enter::Insert("\n- ".into()));
        assert_eq!(enter("  * nested", 10), Enter::Insert("\n  * ".into()));
        assert_eq!(enter("9. nine", 7), Enter::Insert("\n10. ".into()));
        assert_eq!(enter("3) three", 8), Enter::Insert("\n4) ".into()));
        assert_eq!(enter("- [x] done", 10), Enter::Insert("\n- [ ] ".into()));
        assert_eq!(enter("> quoted", 8), Enter::Insert("\n> ".into()));
        assert_eq!(enter("> - in quote", 12), Enter::Insert("\n> - ".into()));
        assert_eq!(enter("- ", 2), Enter::Replace { len: 2, with: String::new() });
        assert_eq!(enter("- [ ] ", 6), Enter::Replace { len: 6, with: String::new() });
        assert_eq!(enter("    - ", 6), Enter::Replace { len: 6, with: "- ".into() });
        assert_eq!(enter("> ", 2), Enter::Replace { len: 2, with: String::new() });
        assert_eq!(enter("> > ", 4), Enter::Replace { len: 4, with: "> ".into() });
        assert_eq!(enter("plain", 5), Enter::Default);
        assert_eq!(enter("-not a list", 11), Enter::Default);
        assert_eq!(enter("- item", 1), Enter::Default);
        assert_eq!(backspace_marker("  - [ ] ", 8), Some(6));
        assert_eq!(backspace_marker("- x", 3), None);
        assert_eq!(shift_indent("- a", false), (0, "    ".into()));
        assert_eq!(shift_indent("      - a", true), (6, "  ".into()));
    }

    #[test]
    fn toggles_inline_markers_on_selection_or_word() {
        let e = toggle_inline("say hello now", 6, 6, "**");
        assert_eq!((e.start, e.end, e.text.as_str(), e.select), (4, 9, "**hello**", (8, 8)));
        let e = toggle_inline("say **hello** now", 8, 8, "**");
        assert_eq!((e.start, e.end, e.text.as_str(), e.select), (4, 13, "hello", (6, 6)));
        let e = toggle_inline("a **b** c", 2, 7, "**");
        assert_eq!((e.text.as_str(), e.select), ("b", (2, 3)));
        // Italic inside bold is not "already italic".
        let e = toggle_inline("**bold**", 2, 6, "*");
        assert_eq!(e.text, "*bold*");
        let e = toggle_inline("***both***", 3, 7, "*");
        assert_eq!(e.text, "both");
        let e = toggle_inline("x  ", 2, 2, "`");
        assert_eq!((e.text.as_str(), e.select), ("``", (3, 3)));
        let e = toggle_inline("word ", 0, 5, "~~");
        assert_eq!((e.start, e.end, e.text.as_str()), (0, 4, "~~word~~"));
        let e = make_link("see docs", 4, 8);
        assert_eq!((e.text.as_str(), e.select), ("[docs]()", (11, 11)));
        let e = make_link("https://a.io/x", 0, 14);
        assert_eq!((e.text.as_str(), e.select), ("[](https://a.io/x)", (1, 1)));
        assert_eq!(set_heading("Title", 2), "## Title");
        assert_eq!(set_heading("## Title", 2), "Title");
        assert_eq!(set_heading("### Title", 1), "# Title");
        assert_eq!(toggle_task("- [ ] a"), "- [x] a");
        assert_eq!(toggle_task("  - [x] a"), "  - [ ] a");
        assert_eq!(toggle_task("- a"), "- [ ] a");
        assert_eq!(toggle_task("plain"), "- [ ] plain");
        assert_eq!(toggle_task("> - b"), "> - [ ] b");
    }

    #[test]
    fn pairs_brackets_quotes_and_emphasis_only_where_natural() {
        assert!(should_pair('(', Some(' '), None));
        assert!(!should_pair('(', Some(' '), Some('x')));
        assert!(!should_pair('"', Some('a'), None));
        assert!(should_pair('$', Some(' '), Some(' ')));
        assert!(!should_pair('$', Some('\\'), None));
        assert!(should_pair('*', Some('*'), None));
        assert!(!should_pair('*', Some(' '), None));
        assert!(steps_over(')', Some(')')));
        assert!(!steps_over(')', Some('x')));
    }

    #[test]
    fn pastes_links_cards_and_verbatim_code() {
        assert_eq!(paste_text("https://example.com/a", "docs", "", true).unwrap(), "[docs](https://example.com/a)");
        assert_eq!(paste_text(" https://example.com ", "", "", true).unwrap(), "<https://example.com>");
        assert_eq!(paste_text("https://example.com", "", "```\n", true), None);
        assert_eq!(paste_text("https://example.com", "", "see `", true), None);
        assert_eq!(paste_text("not a url", "x", "", true), None);
        assert_eq!(paste_text("https://example.com", "", "[a](", true), None);
        let card = paste_text("https://youtu.be/dQw4w9WgXcQ?t=42", "", "", true).unwrap();
        assert_eq!(card, "[![YouTube video](https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg)](https://youtu.be/dQw4w9WgXcQ?t=42)");
        assert_eq!(paste_text("https://youtu.be/dQw4w9WgXcQ", "", "", false).unwrap(), "<https://youtu.be/dQw4w9WgXcQ>");
        for (url, start) in [
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s", Some(90)),
            ("https://m.youtube.com/watch?feature=share&v=dQw4w9WgXcQ", None),
            ("https://youtube.com/shorts/dQw4w9WgXcQ?si=abc", None),
            ("https://www.youtube.com/embed/dQw4w9WgXcQ?start=12", Some(12)),
            ("https://youtu.be/dQw4w9WgXcQ?t=75s", Some(75)),
        ] {
            assert_eq!(youtube(url), Some(YouTube { id: "dQw4w9WgXcQ".into(), start }), "{url}");
        }
        for url in ["https://youtube.com/watch?v=short", "https://example.com/watch?v=dQw4w9WgXcQ", "https://www.youtube.com/@channel"] {
            assert_eq!(youtube(url), None, "{url}");
        }
        assert_eq!(youtube_thumbnail_id("https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg"), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_markdown("https://youtu.be/dQw4w9WgXcQ", "A [live] set").unwrap(), "[![A \\[live\\] set](https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg)](https://youtu.be/dQw4w9WgXcQ)");
    }

    #[test]
    fn converts_rich_html_to_clean_markdown() {
        let html = r#"<html><head><style>p{}</style></head><body><!--StartFragment--><h2>Title &amp; more</h2><p>Some <b>bold</b>, <em>italic</em> and <a href="https://x.io/a b">a link</a>.</p><ul><li>one</li><li>two<ol><li>sub</li></ol></li></ul><blockquote><p>quoted</p></blockquote><pre><code>let x = 1 &lt; 2;</code></pre><img src="https://x.io/p.png" alt="pic"><script>alert(1)</script><!--EndFragment--></body></html>"#;
        let md = html_to_markdown(html);
        assert_eq!(
            md,
            "## Title & more\n\nSome **bold**, *italic* and [a link](<https://x.io/a b>).\n\n- one\n- two\n    1. sub\n\n> quoted\n\n```\nlet x = 1 < 2;\n```\n\n![pic](https://x.io/p.png)"
        );
        assert_eq!(html_to_markdown("<meta charset='utf-8'><span>a_b</span>"), "a\\_b");
    }

    #[test]
    fn matches_note_names_blocks_and_maps_scroll() {
        assert_eq!(note_key("Course/Linear_Algebra  Notes.smd"), "linear algebra notes");
        assert_eq!(note_key("linear-algebra notes"), "linear algebra notes");
        let near = fuzzy_score("lin alg", "Linear Algebra").unwrap();
        let far = fuzzy_score("lin alg", "Calling all lines again").unwrap_or(i64::MIN);
        assert!(near > far);
        assert_eq!(fuzzy_score("xyz", "Linear"), None);
        let text = "# A\npara ^intro\nnot^x\n- item ^li-2\n";
        assert_eq!(block_offset(text, "^intro"), Some(4));
        assert_eq!(block_offset(text, "x"), None);
        assert_eq!(block_offset(text, "li-2"), Some(22));
        let anchors = [(0.0, 0.0), (100.0, 300.0), (200.0, 350.0)];
        assert_eq!(interpolate(&anchors, 50.0), 150.0);
        assert_eq!(interpolate(&anchors, 150.0), 325.0);
        assert_eq!(interpolate(&anchors, 250.0), 400.0);
        assert_eq!(interpolate(&[], 7.0), 7.0);
        assert_eq!(asset_file_name("My Photo (1)", "20261204-101500", "PNG"), "my-photo-1-20261204-101500.png");
        assert_eq!(asset_file_name("", "1", "gif"), "image-1.gif");
    }
}
