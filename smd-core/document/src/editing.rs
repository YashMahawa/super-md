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

/// Keep the quote leader in place. Whitespace after its last marker is
/// indentation inside the quote, not indentation of the quote itself.
fn indent_parts(line: &str) -> (&str, &str, &str) {
    let prefix = LIST.find(line).unwrap().as_str();
    let quote_end = prefix.rfind('>').map_or(0, |i| {
        i + 1 + usize::from(line[i + 1..].starts_with([' ', '\t']))
    });
    let rest = &line[quote_end..];
    let body = rest.trim_start_matches([' ', '\t']);
    (&line[..quote_end], &rest[..rest.len() - body.len()], body)
}

/// Tab and Shift+Tab on a line: the prefix length and its replacement.
pub fn shift_indent(line: &str, outdent: bool) -> (usize, String) {
    let (quote, indent, _) = indent_parts(line);
    let next = if outdent { outdented(indent) } else { format!("    {indent}") };
    (quote.len() + indent.len(), format!("{quote}{next}"))
}

/// Tab on whole lines selected by the host. The selection is in characters
/// relative to these lines. Return None to let the editor handle literal Tab.
pub fn indent_lines(before: &str, lines: &str, after: &str, selection: (usize, usize), out: bool) -> Option<Edit> {
    use pulldown_cmark::{Event, Parser, Tag};

    let first = lines.split('\n').next()?;
    let (quote, indent, body) = indent_parts(first);
    let marker = line_prefix(body).marker;
    let listed = !marker.is_empty();
    if !listed && !lines.contains('\n') && !(out && !indent.is_empty()) {
        return None;
    }
    // Use Markdown's fence lengths, nesting and quote rules. Do not treat
    // list-shaped code as a list or replace a selection spanning a fence.
    let context = format!("{before}{lines}");
    let code = Parser::new(&context).into_offset_iter().any(|(event, range)| {
        matches!(event, Event::Start(Tag::CodeBlock(_))) && range.end > before.len()
    });
    let unchanged = || Edit { start: 0, end: lines.chars().count(), text: lines.into(), select: selection };
    if code {
        return (selection.0 != selection.1 || out).then(unchanged);
    }

    let mut level = indent.len();
    let mut previous = None;
    let mut parent = None;
    let mut last_child = None;
    if listed {
        for line in before.lines().rev() {
            let (q, spaces, content) = indent_parts(line);
            if q != quote || line.trim().is_empty() { break; }
            let prefix = line_prefix(content);
            if spaces.len() > level {
                if !prefix.marker.is_empty() && last_child.as_ref().is_none_or(|(depth, _)| spaces.len() < *depth) {
                    last_child = Some((spaces.len(), prefix.marker));
                }
                continue;
            }
            if prefix.marker.is_empty() { break; }
            if spaces.len() == level {
                if previous.is_none() { previous = Some(prefix.marker); }
                if !out { break; }
            } else {
                parent = Some((spaces.len(), prefix.marker));
                break;
            }
        }
        // The first item has no parent to nest under. Four spaces there
        // would turn a top-level list into an indented code block.
        if !out && previous.is_none() { return Some(unchanged()); }
        level = if out {
            parent.as_ref().map_or_else(|| outdented(indent).len(), |p| p.0)
        } else {
            let width = previous.as_deref()?.split('[').next()?.len();
            last_child.as_ref().map_or(level + width.max(4), |p| p.0)
        };
        if level == indent.len() { return Some(unchanged()); }
    }

    let number = |s: &str| -> Option<(usize, char)> {
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        let delimiter = s[digits..].chars().next()?;
        matches!(delimiter, '.' | ')').then_some((s[..digits].parse().ok()?, delimiter))
    };
    let mut next = if out { parent } else { last_child }
        .and_then(|(_, marker)| number(&marker)).map_or(1, |(n, _)| n + 1);
    let mut replacement = Vec::new();
    let mut caret = selection.0;
    for line in lines.split('\n') {
        let (q, spaces, content) = indent_parts(line);
        let mut result = if listed && q == quote && spaces.len() >= indent.len() {
            let mut tail = content.to_owned();
            if spaces.len() == indent.len() && !line_prefix(content).marker.is_empty() {
                if let Some((_, delimiter)) = number(content) {
                    let digits = content.find(delimiter)?;
                    tail.replace_range(..digits, &next.to_string());
                    next += 1;
                }
            }
            format!("{q}{}{}{tail}", " ".repeat(level), &spaces[indent.len()..])
        } else {
            let (width, prefix) = shift_indent(line, out);
            format!("{prefix}{}", &line[width..])
        };
        if line.is_empty() { result.clear(); }
        if replacement.is_empty() {
            caret = (caret + result.chars().count()).saturating_sub(line.chars().count());
        }
        replacement.push(result);
    }
    let mut text = replacement.join("\n");
    let select = if selection.0 == selection.1 { (caret, caret) } else { (0, text.chars().count()) };
    let mut end = lines.chars().count();
    // Move the item's indented continuation and children with it. Once
    // back at the outer level only update adjacent ordered siblings.
    if listed {
        let mut following = after.split('\n').skip(1).peekable();
        while let Some(line) = following.peek() {
            let Some(rest) = line.strip_prefix(quote) else { break };
            let Some(child) = rest.strip_prefix(indent) else { break };
            if !child.starts_with([' ', '\t']) || child.trim().is_empty() { break; }
            text.push_str(&format!("\n{quote}{}{child}", " ".repeat(level)));
            end += 1 + line.chars().count();
            following.next();
        }
        if let Some((start, delimiter)) = number(&marker) {
            let mut n = if out { next } else { start };
            for line in following {
                let (q, spaces, body) = indent_parts(line);
                let Some((_, sep)) = number(&line_prefix(body).marker) else { break };
                if q != quote || spaces.len() != level.min(indent.len()) || sep != delimiter { break; }
                text.push_str(&format!("\n{q}{spaces}{n}{}", &body[body.find(sep)?..]));
                end += 1 + line.chars().count();
                n += 1;
            }
        }
    }
    Some(Edit { start: 0, end, text, select })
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

/// Match the innermost parsed span of this kind around a caret or selection.
/// The parser resolves nesting and escaped markers. Slice the original source
/// to retain any inline formatting inside a link or another span.
fn unwrap_span(text: &str, start: usize, end: usize, marker: &str) -> Option<Edit> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let options = Options::ENABLE_MATH | Options::ENABLE_STRIKETHROUGH;
    let byte = |at| text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    let selected = byte(start)..byte(end);
    let mut found = None;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        if range.start > selected.start || range.end < selected.end { continue; }
        let raw = &text[range.clone()];
        let (left, right) = match (&event, marker) {
            (Event::Start(Tag::Link { .. }), "[]()") if raw.starts_with('[') => {
                let mut depth = 0;
                let mut escape = false;
                let close = raw.char_indices().find_map(|(index, ch)| {
                    if escape { escape = false; return None; }
                    match ch {
                        '\\' => escape = true,
                        '[' => depth += 1,
                        ']' => { depth -= 1; if depth == 0 { return Some(index); } }
                        _ => {}
                    }
                    None
                })?;
                (1, close)
            }
            (Event::Start(Tag::Strong), "**" | "__")
            | (Event::Start(Tag::Emphasis), "*" | "_")
            | (Event::Start(Tag::Strikethrough), "~~")
            | (Event::InlineMath(_), "$")
            | (Event::Code(_), "`") if raw.starts_with(marker) && raw.ends_with(marker) => {
                let width = if marker == "`" { raw.bytes().take_while(|&b| b == b'`').count() } else { marker.len() };
                (width, raw.len() - width)
            }
            _ => continue,
        };
        let from = text[..range.start].chars().count();
        let to = from + raw.chars().count();
        if !(from <= start && end <= to) || (start == end && (start == from || start == to)) {
            continue;
        }
        let body = &raw[left..right];
        let len = body.chars().count();
        let offset = |pos: usize| from + pos.saturating_sub(from + left).min(len);
        found = Some(Edit {
            start: from,
            end: to,
            text: body.into(),
            select: (offset(start), offset(end)),
        });
    }
    found
}

/// Bold, italic, code, strike, maths, highlight: wrap the selection (or the
/// word at the caret) in `marker`, or unwrap it when it is already wrapped.
pub fn toggle_inline(text: &str, start: usize, end: usize, marker: &str) -> Edit {
    let chars: Vec<char> = text.chars().collect();
    let k = marker.chars().count();
    let first = marker.chars().next().unwrap_or('*');
    let (mut start, mut end) = (start.min(end).min(chars.len()), start.max(end).min(chars.len()));
    // Markdown spans cannot cross list-item boundaries. Apply the toggle
    // inside each selected item, leaving its structural prefix untouched.
    if chars[start..end].contains(&'\n') && text.lines().any(|l| !line_prefix(l).marker.is_empty()) {
        let mut at = 0;
        let mut result = String::new();
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\r', '\n']);
            let len = body.chars().count();
            let from = start.saturating_sub(at).max(line_prefix(body).len);
            let to = end.saturating_sub(at).min(len);
            if from < to && !body.trim().is_empty() {
                let edit = toggle_inline(body, from, to, marker);
                result.extend(line.chars().take(edit.start));
                result.push_str(&edit.text);
                result.extend(line.chars().skip(edit.end));
            } else {
                result.push_str(line);
            }
            at += line.chars().count();
        }
        let to = (result.chars().count() + end).saturating_sub(chars.len());
        return Edit { start: 0, end: chars.len(), text: result, select: (start, to) };
    }
    let caret = (start == end).then_some(start);
    let prefix = line_prefix(text);
    if start < end && start < prefix.len && end > prefix.len {
        start = prefix.len;
    }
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
    if let Some(edit) = unwrap_span(text, caret.unwrap_or(start), caret.unwrap_or(end), marker) { return edit; }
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
    let (start, end) = (start.min(end).min(chars.len()), start.max(end).min(chars.len()));
    if let Some(edit) = unwrap_span(text, start, end, "[]()") { return edit; }
    let prefix = line_prefix(text).len;
    let (start, end) = if start == end { word_at(&chars, start) } else { (start.max(prefix.min(end)), end) };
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
    if !prefix.marker.is_empty() {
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

/// An auto-pair edit around the caret: `delete_before` characters before it
/// and `delete_after` after it become `insert`, with the caret `caret`
/// characters into `insert`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairEdit {
    pub delete_before: usize,
    pub delete_after: usize,
    pub insert: String,
    pub caret: usize,
}

/// Markdown delimiters that pair as runs (`**`, `$$`, ```` ``` ````), with
/// the longest run that still grows as a pair.
fn run_cap(c: char) -> Option<usize> {
    match c {
        '`' | '*' | '_' => Some(3),
        '$' | '~' | '=' => Some(2),
        _ => None,
    }
}

/// Where a delimiter run may open: line start, space or an opening bracket.
fn opens_run(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || "([{<\"'".contains(c))
}

fn free_after(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || ")]}.,;:!?".contains(c))
}

/// Whether the line after `before` is inside a fenced code block (fences on
/// earlier lines only, so the fence being typed does not count).
fn in_fence(before: &str) -> bool {
    let earlier = before.rfind('\n').map_or("", |at| &before[..at]);
    earlier
        .lines()
        .filter(|line| line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~"))
        .count()
        % 2
        == 1
}

/// What typing `typed` (no selection) between `before` and `after` does
/// beyond inserting it, or `None` for a plain insert. Brackets and quotes
/// pair; `**`, `__`, `~~`, `==` and `$$` grow as balanced pairs from inside
/// an empty pair or after the first delimiter; a closer already next to the
/// caret is stepped over; three backticks or tildes alone on a line open a
/// fenced block with its closing fence. Inside a fenced block only brackets
/// and quotes pair.
pub fn type_pair(typed: char, before: &str, after: &str) -> Option<PairEdit> {
    let prev = before.chars().next_back();
    let next = after.chars().next();
    let step = || PairEdit { delete_before: 0, delete_after: 1, insert: typed.to_string(), caret: 1 };
    if prev == Some('\\') {
        return None;
    }
    let fenced = in_fence(before);
    match typed {
        ')' | ']' | '}' => return (next == Some(typed)).then(step),
        '(' | '[' | '{' => {
            let close = pair(typed)?;
            return free_after(next).then(|| PairEdit { delete_before: 0, delete_after: 0, insert: format!("{typed}{close}"), caret: 1 });
        }
        '"' => {
            if next == Some('"') {
                return Some(step());
            }
            let word_before = prev.is_some_and(char::is_alphanumeric);
            return (free_after(next) && !word_before)
                .then(|| PairEdit { delete_before: 0, delete_after: 0, insert: "\"\"".into(), caret: 1 });
        }
        _ => {}
    }
    let cap = run_cap(typed)?;
    let line_before = before.rsplit('\n').next().unwrap_or_default();
    let line_after = after.split('\n').next().unwrap_or_default();
    // Inside inline code only the backtick itself is Markdown.
    let inline_code = line_before.matches('`').count() % 2 == 1;
    if fenced || (inline_code && typed != '`') {
        return None;
    }
    let b = line_before.chars().rev().take_while(|&c| c == typed).count();
    let a = line_after.chars().take_while(|&c| c == typed).count();
    let run_start = line_before.chars().rev().nth(b);
    let after_run = line_after.chars().nth(a);
    let double = |count: usize| PairEdit {
        delete_before: 0,
        delete_after: 0,
        insert: typed.to_string().repeat(1 + count),
        caret: 1,
    };
    if a > 0 {
        let empty = a == b && opens_run(run_start) && run_start != Some('\\');
        if !empty {
            // `**bold|**` or `$x|$`: step over the closer, unless the run
            // after the caret opens something (`$5 and |$x$`).
            return (b > 0 || !opens_run(prev)).then(step);
        }
        let alone = line_before.chars().rev().skip(b).all(|c| c == ' ' || c == '\t')
            && line_after.chars().skip(a).all(char::is_whitespace);
        if b == 2 && alone {
            let indent: String = line_before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            return Some(match typed {
                // ``|`` alone on a line: a fenced block, caret on the info string.
                '`' | '~' => PairEdit {
                    delete_before: 0,
                    delete_after: a,
                    insert: format!("{typed}\n{indent}{}", typed.to_string().repeat(3)),
                    caret: 1,
                },
                // `***`, `___` or `===` alone: a rule or heading underline.
                _ => PairEdit { delete_before: 0, delete_after: a, insert: typed.to_string(), caret: 1 },
            });
        }
        // Growing an empty pair: `$|$` to `$$|$$`, `**|**` to `***|***`.
        return (b < cap).then(|| double(1));
    }
    match b {
        // A lone delimiter: only code and maths pair at once (`*` stays
        // single for bullets and italics, `_` for snake_case).
        0 => {
            let word_before = prev.is_some_and(char::is_alphanumeric);
            (matches!(typed, '`' | '$') && free_after(next) && !word_before).then(|| double(1))
        }
        // The second delimiter of `**`, `__`, `~~`, `==` or `$$`: both closers.
        1 => (opens_run(run_start) && free_after(after_run)).then(|| double(2)),
        _ => None,
    }
}

/// Characters to delete before and after the caret for a Backspace inside
/// an empty auto-paired pair (`(|)`, `"|"`, `$$|$$`, `**|**`), or `None`
/// for an ordinary Backspace. An empty fenced block typed as one goes whole.
pub fn backspace_pair(before: &str, after: &str) -> Option<(usize, usize)> {
    let prev = before.chars().next_back()?;
    let next = after.chars().next()?;
    let line_before = before.rsplit('\n').next().unwrap_or_default();
    if matches!((prev, next), ('(', ')') | ('[', ']') | ('{', '}') | ('"', '"')) {
        let escaped = line_before.chars().rev().nth(1) == Some('\\');
        return (!escaped).then_some((1, 1));
    }
    if prev != next && next == '\n' && (prev == '`' || prev == '~') {
        let indent: String = line_before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let fence = prev.to_string().repeat(3);
        let closing = format!("\n{indent}{fence}");
        let rest = after.strip_prefix(&closing)?;
        return (line_before == format!("{indent}{fence}") && rest.chars().next().is_none_or(|c| c == '\n'))
            .then(|| (3, closing.chars().count()));
    }
    run_cap(prev)?;
    if prev != next || in_fence(before) {
        return None;
    }
    let line_after = after.split('\n').next().unwrap_or_default();
    let b = line_before.chars().rev().take_while(|&c| c == prev).count();
    let a = line_after.chars().take_while(|&c| c == prev).count();
    let run_start = line_before.chars().rev().nth(b);
    (a == b && opens_run(run_start)).then_some((1, 1))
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
        assert_eq!(shift_indent("> - a", false), (2, ">     ".into()));
        assert_eq!(shift_indent(">     - a", true), (6, "> ".into()));
        assert_eq!(shift_indent("      - a", true), (6, "  ".into()));
    }

    #[test]
    fn tab_respects_markdown_structure() {
        let change = |before: &str, line: &str, after: &str, out| {
            let caret = line.chars().count();
            indent_lines(before, line, after, (caret, caret), out)
        };
        let nested = change("1. A\n", "2. β", "\n3. C\n\nBody", false).unwrap();
        assert_eq!(nested.text, "    1. β\n2. C");
        assert_eq!(nested.end, 9);
        let children = change("1. A\n", "2. B", "\n    - child\n3. C", false).unwrap();
        assert_eq!(children.text, "    1. B\n        - child\n2. C");
        let multiple = indent_lines("1. A\n", "2. B\n3. C", "\n4. D", (0, 9), false).unwrap();
        assert_eq!(multiple.text, "    1. B\n    2. C\n2. D");
        assert_eq!(multiple.select, (0, 17));
        assert_eq!(nested.select, (8, 8));
        let lifted = change("1. A\n", "    1. β", "\n2. C", true).unwrap();
        assert_eq!(lifted.text, "2. β\n3. C");
        assert_eq!(change("> 1. A\n", "> 2. B", "", false).unwrap().text, ">     1. B");
        assert_eq!(change("1) A\n    1) B\n", "2) C", "", false).unwrap().text, "    2) C");
        assert_eq!(change("", "- first", "", false).unwrap().text, "- first");
        assert!(change("~~~~rust\n~~~\n", "- code", "", false).is_none());
        assert!(change("> ```\n", "> 2. code", "", false).is_none());
        assert_eq!(change("```\n    - code\n```\n- a\n", "- b", "", false).unwrap().text, "    - b");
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
    fn toggles_enclosing_span_and_link_without_splitting_words() {
        let bold = toggle_inline("🙂 **one two**!", 9, 9, "**");
        assert_eq!((bold.start, bold.end, bold.text.as_str(), bold.select), (2, 13, "one two", (7, 7)));
        assert_eq!(toggle_inline("$a + b$", 5, 5, "$").text, "a + b");
        assert_eq!(toggle_inline("~~a value~~", 4, 7, "~~").text, "a value");
        assert_eq!(toggle_inline("`one two`", 4, 4, "`").text, "one two");
        let link = make_link("🙂 [one two](a(b)c)", 9, 9);
        assert_eq!((link.start, link.text.as_str(), link.select), (2, "one two", (8, 8)));
        assert_eq!(make_link("[one two](url)", 1, 8).text, "one two");
        assert_eq!(make_link("[a](url)", 0, 8).text, "a");
        assert_eq!(toggle_task("> 2) work"), "> 2) [ ] work");
        assert_eq!(toggle_task("2. [x] done"), "2. [ ] done");
        assert_eq!(toggle_inline("- a\n- b", 0, 7, "**").text, "- **a**\n- **b**");
        assert_eq!(toggle_inline("- **a**\n- **b**", 0, 15, "**").text, "- a\n- b");
        assert_eq!(toggle_inline("- [ ] work", 0, 10, "**").text, "**work**");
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

    /// Types `keys` into `start` (caret at `|`) as an editor with
    /// auto-pairing does, Backspace as `\u{8}`.
    fn typed(start: &str, keys: &str) -> String {
        let at = start.find('|').unwrap();
        let (mut before, mut after) = (start[..at].to_owned(), start[at + 1..].to_owned());
        for key in keys.chars() {
            if key == '\u{8}' {
                let (back, forward) = backspace_pair(&before, &after).unwrap_or((1, 0));
                for _ in 0..back {
                    before.pop();
                }
                after = after.chars().skip(forward).collect();
                continue;
            }
            match type_pair(key, &before, &after) {
                Some(edit) => {
                    for _ in 0..edit.delete_before {
                        before.pop();
                    }
                    after = after.chars().skip(edit.delete_after).collect();
                    let head: String = edit.insert.chars().take(edit.caret).collect();
                    let tail: String = edit.insert.chars().skip(edit.caret).collect();
                    before.push_str(&head);
                    after = tail + &after;
                }
                None => before.push(key),
            }
        }
        format!("{before}|{after}")
    }

    #[test]
    fn auto_pairs_markdown_runs_as_balanced_pairs() {
        assert_eq!(typed("|", "**"), "**|**");
        assert_eq!(typed("|", "**bold**"), "**bold**|");
        assert_eq!(typed("a |", "*it*"), "a *it*|");
        assert_eq!(typed("|", "* item"), "* item|");
        assert_eq!(typed("|", "$"), "$|$");
        assert_eq!(typed("|", "$$"), "$$|$$");
        assert_eq!(typed("|", "$$x$$"), "$$x$$|");
        assert_eq!(typed("|", "$x$"), "$x$|");
        assert_eq!(typed("costs |", "5$"), "costs 5$|");
        assert_eq!(typed("|", "~~"), "~~|~~");
        assert_eq!(typed("|", "~~gone~~"), "~~gone~~|");
        assert_eq!(typed("|", "==hi=="), "==hi==|");
        assert_eq!(typed("|", "__b__"), "__b__|");
        assert_eq!(typed("|", "snake_case"), "snake_case|");
        assert_eq!(typed("|", "`code`"), "`code`|");
        assert_eq!(typed("|", "``"), "``|``");
        assert_eq!(typed("|", "```"), "```|\n```");
        assert_eq!(typed("  |", "```py"), "  ```py|\n  ```");
        assert_eq!(typed("say |", "```"), "say ```|```");
        assert_eq!(typed("|", "***"), "***|");
        assert_eq!(typed("|", "___"), "___|");
        assert_eq!(typed("|", "~~~"), "~~~|\n~~~");
        assert_eq!(typed("|", "(x)"), "(x)|");
        assert_eq!(typed("|", "[["), "[[|]]");
        assert_eq!(typed("|", "\"q\""), "\"q\"|");
        assert_eq!(typed("don|", "'t"), "don't|");
        assert_eq!(typed("\\|", "*"), "\\*|");
        assert_eq!(typed("\\|", "$"), "\\$|");
        // Inside a fence or inline code, Markdown delimiters stay literal.
        assert_eq!(typed("```\n|", "**$"), "```\n**$|");
        assert_eq!(typed("```\nx\n|", "```"), "```\nx\n```|");
        assert_eq!(typed("`a |", "*"), "`a *|");
        assert_eq!(typed("```\n|", "("), "```\n(|)");
    }

    #[test]
    fn backspace_deletes_empty_pairs_only() {
        assert_eq!(typed("|", "(\u{8}"), "|");
        assert_eq!(typed("|", "**\u{8}"), "*|*");
        assert_eq!(typed("|", "**\u{8}\u{8}"), "|");
        assert_eq!(typed("|", "$$\u{8}\u{8}"), "|");
        assert_eq!(typed("|", "```\u{8}"), "|");
        assert_eq!(typed("|", "~~\u{8}"), "~|~");
        assert_eq!(typed("**b|**", "\u{8}"), "**|**");
        assert_eq!(typed("**b*|*", "\u{8}"), "**b|*");
        assert_eq!(typed("\\(|)", "\u{8}"), "\\|)");
        assert_eq!(backspace_pair("a", "b"), None);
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
