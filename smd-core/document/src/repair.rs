//! LaTeX and Markdown repairs, shared by the native readers and the engine.
//!
//! A Rust port of the Qt build's `src/mathRepair.ts` plus fixes for the way
//! chat assistants (ChatGPT in particular) export Markdown: escaped math
//! delimiters `\\[ … \\]` and `\\( … \\)`, Markdown escapes inside formulas
//! (`\int\_{0}`, `\\,`), headings wrapped in bold and tracking parameters on
//! source links. Every suggestion carries exact byte offsets and is only
//! offered when the result is structurally valid; code, links and existing
//! valid math are never touched.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repair {
    /// Byte range in the note that `after` replaces.
    pub from: usize,
    pub to: usize,
    pub before: String,
    pub after: String,
    pub reason: &'static str,
}

const LIMIT: usize = 400;

static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\(?:frac|dfrac|tfrac|sqrt|sum|prod|int|iint|oint|lim|boxed|alpha|beta|gamma|theta|pi|sigma|omega|lambda|mu|phi|delta|Delta|Omega|infty|cdot|times|mathbb|mathbf|mathcal|mathrm|vec|hat|bar|begin|left|right|partial|nabla|le|ge|neq|approx|to)\b").unwrap()
});
static FORBIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\(?:gdef|def|newcommand|renewcommand|includegraphics|href|html\w*)\b").unwrap()
});

fn strong(text: &str) -> bool {
    static SCRIPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z][\^_]").unwrap());
    let relation = text.contains(['=', '<', '>'])
        && text.chars().any(|c| c.is_ascii_alphabetic())
        && text.contains(['\\', '^', '_', '+', '*', '/', '-']);
    COMMAND.is_match(text) || SCRIPT.is_match(text) || relation
}

fn explicit_math(text: &str) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]{3,}").unwrap());
    strong(text)
        || text.chars().any(|c| c.is_ascii_alphabetic())
            && text.contains(['+', '*', '/', '=', '<', '>'])
            && !WORD.is_match(text)
}

/// A line made only of TeX (no prose words outside commands).
fn math_only(text: &str) -> bool {
    static PROSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?:|[`$]|^\s*(?:#|[-*]\s|\d+\.\s)").unwrap());
    static TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(?:text|mathrm|operatorname)\{[^{}]*\}").unwrap());
    static ENV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(?:begin|end)\{[^{}]*\}").unwrap());
    static CMD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\[A-Za-z]+").unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]{3,}").unwrap());
    if !strong(text) || PROSE.is_match(text) {
        return false;
    }
    let stripped = TEXT.replace_all(text, "");
    let stripped = ENV.replace_all(&stripped, "");
    let stripped = CMD.replace_all(&stripped, "");
    !WORD.is_match(&stripped)
}

/// Structural TeX check standing in for KaTeX: balanced braces, matched
/// environments and `\left`/`\right`, no macro definitions or HTML.
pub fn valid_formula(body: &str) -> bool {
    if body.trim().is_empty() || body.len() > 12_000 || FORBIDDEN.is_match(body) {
        return false;
    }
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut environments: Vec<&str> = Vec::new();
    let mut delimiters = 0i32;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                let rest = &body[index + 1..];
                let name_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
                if name_len == 0 {
                    index += 1 + rest.chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                let name = &rest[..name_len];
                let after = &rest[name_len..];
                match name {
                    "begin" | "end" => {
                        let Some(environment) = after
                            .strip_prefix('{')
                            .and_then(|tail| tail.split_once('}'))
                            .map(|(environment, _)| environment)
                        else {
                            return false;
                        };
                        if name == "begin" {
                            environments.push(environment);
                        } else if environments.pop() != Some(environment) {
                            return false;
                        }
                    }
                    "left" => delimiters += 1,
                    "right" => {
                        delimiters -= 1;
                        if delimiters < 0 {
                            return false;
                        }
                    }
                    _ => {}
                }
                index += 1 + name_len;
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            b'$' => return false,
            _ => {}
        }
        index += 1;
    }
    depth == 0 && environments.is_empty() && delimiters == 0
}

fn clean_formula(body: &str) -> String {
    let mut text = body
        .trim()
        .replace(['\u{a0}', '\u{200b}', '\u{feff}'], " ");
    for (from, to) in [
        ("\\begin{align*}", "\\begin{aligned}"),
        ("\\end{align*}", "\\end{aligned}"),
        ("\\begin{align}", "\\begin{aligned}"),
        ("\\end{align}", "\\end{aligned}"),
        ("\\begin{gather*}", "\\begin{gathered}"),
        ("\\end{gather*}", "\\end{gathered}"),
        ("\\begin{gather}", "\\begin{gathered}"),
        ("\\end{gather}", "\\end{gathered}"),
        ("\\begin{equation*}", ""),
        ("\\end{equation*}", ""),
        ("\\begin{equation}", ""),
        ("\\end{equation}", ""),
    ] {
        text = text.replace(from, to);
    }
    unescape_markdown(text.trim())
}

/// Undo Markdown escaping that chat exports add inside formulas:
/// `\_` and `\*` (escaped for Markdown) and doubled spacing commands such as
/// `\\,`. A real TeX line break `\\` before whitespace is kept.
pub fn unescape_markdown(body: &str) -> String {
    let mut output = String::with_capacity(body.len());
    let mut chars = body.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if ch != '\\' {
            output.push(ch);
            continue;
        }
        match chars.peek().map(|&(_, next)| next) {
            Some('\\') => {
                // `\\,` `\\;` `\\!` `\\:` `\\{` `\\}` `\\|`: one escaped
                // backslash before a TeX command character.
                let rest = &body[at + 2..];
                match rest.chars().next() {
                    Some(c @ (',' | ';' | '!' | ':' | '{' | '}' | '|' | '#' | '%' | '&' | '_')) => {
                        chars.next();
                        output.push('\\');
                        let _ = c;
                    }
                    _ => {
                        chars.next();
                        output.push_str("\\\\");
                    }
                }
            }
            Some('_') | Some('*') => {
                // `\_` is a literal underscore in TeX, but in a formula after
                // a symbol it is always a Markdown-escaped subscript.
                let previous = output.chars().last();
                if previous.is_some_and(|p| p.is_alphanumeric() || matches!(p, '}' | ')' | ']' | '|'))
                    || output.ends_with(|c: char| c.is_ascii_alphabetic())
                {
                    let (_, next) = chars.next().unwrap();
                    output.push(next);
                } else {
                    output.push('\\');
                }
            }
            _ => output.push('\\'),
        }
    }
    output
}

fn repaired_formula(body: &str) -> Option<String> {
    let mut next = clean_formula(body);
    if valid_formula(&next) {
        return Some(next);
    }
    let mut depth = 0i32;
    let mut escaped = false;
    for ch in next.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    if (1..=2).contains(&depth) && COMMAND.is_match(&next) {
        next.push_str(&"}".repeat(depth as usize));
    }
    if valid_formula(&next) {
        return Some(next);
    }
    let left = next.matches("\\left").count();
    let right = next.matches("\\right").count();
    if left != right {
        static PAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(?:left|right)\b").unwrap());
        let without = PAIR.replace_all(&next, "").into_owned();
        if valid_formula(&without) {
            return Some(without);
        }
    }
    None
}

struct Context<'a> {
    markdown: &'a str,
    protected: Vec<(usize, usize)>,
    math: Vec<(usize, usize)>,
    tables: Vec<(usize, usize)>,
    headings: Vec<(usize, usize)>,
    changes: Vec<Repair>,
}

fn overlaps(ranges: &[(usize, usize)], from: usize, to: usize) -> bool {
    ranges.iter().any(|&(start, end)| from < end && to > start)
}

impl Context<'_> {
    fn add(&mut self, from: usize, to: usize, after: String, reason: &'static str, inside_math: bool) {
        if self.changes.len() >= LIMIT
            || to > self.markdown.len()
            || !self.markdown.is_char_boundary(from)
            || !self.markdown.is_char_boundary(to)
            || self.markdown[from..to] == after
            || overlaps(&self.protected, from, to)
            || !inside_math && overlaps(&self.math, from, to)
            || self.changes.iter().any(|change| from < change.to && to > change.from)
        {
            return;
        }
        // Never rewrite a fragment of a longer formula.
        if self
            .math
            .iter()
            .any(|&(start, end)| from < end && to > start && (from != start || to != end))
        {
            return;
        }
        self.changes.push(Repair {
            from,
            to,
            before: self.markdown[from..to].to_owned(),
            after,
            reason,
        });
    }

    /// As `add`, for a span that may swallow whole formulas but never part
    /// of one.
    fn add_covering(&mut self, from: usize, to: usize, after: String, reason: &'static str) {
        let partial = self
            .math
            .iter()
            .any(|&(start, end)| from < end && to > start && (start < from || end > to));
        if partial
            || self.changes.len() >= LIMIT
            || to > self.markdown.len()
            || !self.markdown.is_char_boundary(from)
            || !self.markdown.is_char_boundary(to)
            || self.markdown[from..to] == after
            || overlaps(&self.protected, from, to)
            || self.changes.iter().any(|change| from < change.to && to > change.from)
        {
            return;
        }
        self.changes.push(Repair { from, to, before: self.markdown[from..to].to_owned(), after, reason });
    }

    fn in_table(&self, at: usize) -> bool {
        self.tables.iter().any(|&(start, end)| (start..end).contains(&at))
    }

    /// The text before `at` on its line, and the text after `to` on its line.
    fn line_around(&self, at: usize, to: usize) -> (&str, &str) {
        let start = self.markdown[..at].rfind('\n').map_or(0, |line| line + 1);
        let end = self.markdown[to..].find('\n').map_or(self.markdown.len(), |line| to + line);
        (&self.markdown[start..at], &self.markdown[to..end])
    }

    fn wrap(&self, body: &str, display: bool, from: usize, to: usize) -> String {
        if !display || self.in_table(from) {
            // Inline math never splits a table row; pipes stay in the formula.
            let body = if self.in_table(from) { escape_pipes(body) } else { body.to_owned() };
            return format!("${body}$");
        }
        let (before, after) = self.line_around(from, to);
        let one_line = !body.contains('\n');
        if before.trim().is_empty() && after.trim().is_empty() && before.is_empty() {
            format!("$$\n{body}\n$$")
        } else if one_line {
            // Inside a list item, quote or sentence: keep the block on its line.
            format!("$${body}$$")
        } else {
            format!("$$\n{body}\n$$")
        }
    }
}

fn escape_pipes(body: &str) -> String {
    let mut output = String::with_capacity(body.len());
    let mut previous = '\0';
    for ch in body.chars() {
        if ch == '|' && previous != '\\' {
            output.push('\\');
        }
        output.push(ch);
        previous = ch;
    }
    output
}

fn scan(markdown: &str) -> Context<'_> {
    let mut context = Context {
        markdown,
        protected: Vec::new(),
        math: Vec::new(),
        tables: Vec::new(),
        headings: Vec::new(),
        changes: Vec::new(),
    };
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    // Without math first, so an unfinished `$$` cannot hide later code.
    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::MetadataBlock(_))
            | Event::Code(_)
            | Event::Html(_)
            | Event::InlineHtml(_) => context.protected.push((range.start, range.end)),
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                context.protected.push((range.start, range.end))
            }
            Event::Start(Tag::Table(_)) => context.tables.push((range.start, range.end)),
            Event::Start(Tag::Heading { .. }) => context.headings.push((range.start, range.end)),
            _ => {}
        }
    }
    for (event, range) in Parser::new_ext(markdown, options | Options::ENABLE_MATH).into_offset_iter() {
        if matches!(event, Event::InlineMath(_) | Event::DisplayMath(_)) {
            context.math.push((range.start, range.end));
        }
        if let Event::End(TagEnd::Table) = event {
            let _ = range;
        }
    }
    context
}

/// Validated repairs for `markdown`, ordered by position.
pub fn suggest_repairs(markdown: &str) -> Vec<Repair> {
    let mut context = scan(markdown);
    // First, so no later pass wraps part of a corrupted span again.
    dollar_runs(&mut context);
    dollar_wrapped_delimiters(&mut context);
    escaped_delimiters(&mut context);
    existing_math(&mut context);
    copied_dollars(&mut context);
    standalone_environments(&mut context);
    standalone_lines(&mut context);
    inline_commands(&mut context);
    bold_headings(&mut context);
    tracking_links(&mut context);
    let mut changes = context.changes;
    changes.sort_by_key(|change| change.from);
    changes
}

/// Chat exports that mix both conventions, e.g. `\\[ $\boxed{x}\\]$` or
/// `$\\( x \\)$`: stray dollars glued inside or outside an escaped
/// delimiter pair. The whole span, nested `$` range included, becomes one
/// clean formula.
fn dollar_wrapped_delimiters(context: &mut Context) {
    static MIXED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)(\$\$?)?[ \t]*\\{1,2}([(\[])[ \t]*(\$\$?)?([^$]+?)(\$\$?)?[ \t]*\\{1,2}([)\]])(?:[ \t]*(\$\$?))?").unwrap()
    });
    let markdown = context.markdown;
    for capture in MIXED.captures_iter(markdown) {
        if [1, 3, 5, 7].iter().all(|group| capture.get(*group).is_none()) {
            continue;
        }
        let whole = capture.get(0).unwrap();
        let (mut from, to) = (whole.start(), whole.end());
        // Leading blanks belong to the surrounding text.
        from += markdown[from..to].len() - markdown[from..to].trim_start().len();
        let body = capture[4].trim();
        if body.is_empty() || body.len() > 12_000 || (!strong(body) && !explicit_math(body)) {
            continue;
        }
        let Some(body) = repaired_formula(body) else { continue };
        let display = &capture[2] == "[" || capture.get(1).is_some_and(|m| m.as_str() == "$$");
        let after = context.wrap(&body, display, from, to);
        context.add_covering(from, to, after, "Remove stray dollars around LaTeX delimiters");
    }
}

/// `\\[ … \\]`, `\\( … \\)` (chat exports) and `\[ … \]`, `\( … \)`.
fn escaped_delimiters(context: &mut Context) {
    static DOUBLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)\\\\([(\[])(.+?)\\\\([)\]])").unwrap()
    });
    static SINGLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)\\([(\[])(.+?)\\([)\]])").unwrap()
    });
    let markdown = context.markdown;
    for pattern in [&*DOUBLE, &*SINGLE] {
        for capture in pattern.captures_iter(markdown) {
            let whole = capture.get(0).unwrap();
            let (from, to) = (whole.start(), whole.end());
            if from > 0 && markdown.as_bytes()[from - 1] == b'\\' {
                continue;
            }
            let open = &capture[1];
            let close = &capture[3];
            let body = &capture[2];
            if body.len() > 12_000 {
                continue;
            }
            // A lone single-escaped bracket pair in prose (`\[1\]`) is not math.
            if std::ptr::eq(pattern, &*SINGLE) && !strong(body) && !explicit_math(body) {
                continue;
            }
            let Some(body) = repaired_formula(body) else { continue };
            let display = open == "[";
            let reason = if (open == "[") == (close == "]") {
                "Normalize LaTeX delimiters"
            } else {
                "Match LaTeX opening and closing delimiters"
            };
            let after = context.wrap(&body, display, from, to);
            context.add(from, to, after, reason, false);
        }
    }
}

/// Existing `$…$` and `$$…$$` whose body is invalid or Markdown-escaped.
fn existing_math(context: &mut Context) {
    let markdown = context.markdown;
    let ranges = context.math.clone();
    for (from, to) in ranges {
        let raw = &markdown[from..to];
        let (fence, body) = if let Some(body) = raw.strip_prefix("$$").and_then(|rest| rest.strip_suffix("$$")) {
            ("$$", body)
        } else if let Some(body) = raw.strip_prefix('$').and_then(|rest| rest.strip_suffix('$')) {
            ("$", body)
        } else {
            continue;
        };
        let unescaped = unescape_markdown(body);
        if unescaped == body && valid_formula(body) {
            continue;
        }
        if !strong(body) && !explicit_math(body) && unescaped == body {
            continue;
        }
        let Some(fixed) = repaired_formula(body) else { continue };
        let after = if fence == "$$" {
            if body.starts_with('\n') || body.contains('\n') {
                format!("$$\n{fixed}\n$$")
            } else {
                format!("$${fixed}$$")
            }
        } else {
            let fixed = if context.in_table(from) { escape_pipes(&fixed) } else { fixed };
            format!("${fixed}$")
        };
        let reason = if unescaped != body {
            "Remove Markdown escapes inside a formula"
        } else {
            "Repair formula syntax"
        };
        context.add(from, to, after, reason, true);
    }
}

/// Unescaped `$` on the line (or table cell) before `at`. An odd count
/// means `at` is already inside an opened formula, however malformed.
fn open_dollars_before(context: &Context, at: usize) -> usize {
    let markdown = context.markdown;
    let line = markdown[..at].rfind('\n').map_or(0, |line| line + 1);
    let mut start = line;
    if context.in_table(at) {
        // The cell starts after the last unescaped pipe outside a formula.
        let mut dollars = 0;
        let mut previous = '\0';
        for (offset, ch) in markdown[line..at].char_indices() {
            if ch == '$' && previous != '\\' {
                dollars += 1;
            } else if ch == '|' && previous != '\\' && dollars % 2 == 0 {
                start = line + offset + 1;
            }
            previous = ch;
        }
    }
    let mut count = 0;
    let mut previous = '\0';
    for ch in markdown[start..at].chars() {
        if ch == '$' && previous != '\\' {
            count += 1;
        }
        previous = if previous == '\\' && ch == '\\' { '\0' } else { ch };
    }
    count
}

/// Corrupted delimiters left by earlier repair runs or by pasting, all on
/// one line: a run of dollars before a formula closed by a single `$`
/// (`$$$$$$$\dfrac{2a}{b}$`, `$$\dfrac{1}{\|a\|}$`), a stray character
/// between them (`($.$$\frac{a}{b}$)`) and a bare `$\displaystyle$` split
/// from the formula it styles. Each becomes one inline formula, so a
/// second application finds nothing to change.
fn dollar_runs(context: &mut Context) {
    static RUN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\$(\\(?:displaystyle|textstyle)[ \t]*)?(?:[. \t]*\$)+").unwrap()
    });
    let markdown = context.markdown;
    let bytes = markdown.as_bytes();
    for found in RUN.find_iter(markdown) {
        let (from, open_end) = (found.start(), found.end());
        let style = RUN.captures(found.as_str()).and_then(|c| c.get(1)).map_or("", |m| m.as_str().trim());
        // A boundary before the run: not the closing `$` of another formula.
        let lead = markdown[..from].chars().next_back();
        if lead.is_some_and(|c| !(c.is_whitespace() || matches!(c, '|' | '(' | '[' | ':' | ','))) {
            continue;
        }
        if !markdown[open_end..].starts_with('\\') || !bytes.get(open_end + 1).is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        // The formula runs to the next unescaped `$` on the line; inside a
        // table an unescaped pipe would end the cell first.
        let table = context.in_table(from);
        let mut end = None;
        let mut index = open_end;
        while index < markdown.len() {
            match bytes[index] {
                b'\n' => break,
                b'\\' => {
                    index += 1 + markdown[index + 1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                b'|' if table => break,
                b'$' => {
                    end = Some(index);
                    break;
                }
                _ => {}
            }
            index += 1;
        }
        let Some(close) = end else { continue };
        // `$$…$$` is a real display formula; leave it alone.
        if bytes.get(close + 1) == Some(&b'$') {
            continue;
        }
        let body = &markdown[open_end..close];
        if !strong(body) || !valid_formula(body) {
            continue;
        }
        let after = format!("${style}{body}$");
        let to = close + 1;
        if context.changes.len() >= LIMIT
            || overlaps(&context.protected, from, to)
            || context.changes.iter().any(|change| from < change.to && to > change.from)
            || markdown[from..to] == after
        {
            continue;
        }
        context.changes.push(Repair {
            from,
            to,
            before: markdown[from..to].to_owned(),
            after,
            reason: "Collapse repeated math dollar delimiters",
        });
        // Later passes must not wrap the inside of this span.
        context.math.push((from, to));
    }
}

/// The note as readers should parse it: each corrupted dollar run that
/// "Collapse repeated math dollar delimiters" would fix is neutralised with
/// the same byte length, so source offsets stay valid. `$$$\frac{a}{b}$`
/// reads as `${} \frac{a}{b}$`, and `$\displaystyle$$\frac…$` keeps its
/// style instead of printing `\displaystyle` as text.
pub fn mask_dollar_runs(markdown: &str) -> std::borrow::Cow<'_, str> {
    static CANDIDATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$[. \t]*\$\\[A-Za-z]").unwrap());
    if !CANDIDATE.is_match(markdown) {
        return markdown.into();
    }
    let mut context = scan(markdown);
    dollar_runs(&mut context);
    if context.changes.is_empty() {
        return markdown.into();
    }
    let mut text = markdown.to_owned();
    for change in context.changes.iter().rev() {
        let Some(body_and_close) = change.after.strip_prefix('$') else { continue };
        let removed = change.before.len() - change.after.len();
        let style_len = body_and_close.find(|c: char| c != '\\' && !c.is_ascii_alphabetic()).filter(|_| body_and_close.starts_with("\\displaystyle") || body_and_close.starts_with("\\textstyle")).map_or(0, |_| {
            if body_and_close.starts_with("\\displaystyle") { "\\displaystyle".len() } else { "\\textstyle".len() }
        });
        let (style, rest) = body_and_close.split_at(style_len);
        // Padding that is valid inside TeX and never starts the formula
        // with a blank (`$ x$` is not math): empty groups, then one space.
        let padding = if removed == 1 && style.is_empty() {
            None
        } else {
            Some(format!("{}{}", "{}".repeat(removed / 2), if removed % 2 == 1 { " " } else { "" }))
        };
        let replacement = match padding {
            Some(padding) => format!("${style}{padding}{rest}"),
            // One extra dollar: the blank goes after the closing one.
            None => format!("{} ", change.after),
        };
        debug_assert_eq!(replacement.len(), change.before.len());
        if replacement.len() == change.before.len() {
            text.replace_range(change.from..change.to, &replacement);
        }
    }
    text.into()
}

/// `\$x^2\$`: copied math whose dollars were escaped.
fn copied_dollars(context: &mut Context) {
    static ESCAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\\$([^\n$]+)\\\$").unwrap());
    let markdown = context.markdown;
    for capture in ESCAPED.captures_iter(markdown) {
        if !math_only(&capture[1]) {
            continue;
        }
        let whole = capture.get(0).unwrap();
        if let Some(body) = repaired_formula(&capture[1]) {
            let after = context.wrap(&body, false, whole.start(), whole.end());
            context.add(whole.start(), whole.end(), after, "Restore copied math dollar delimiters", false);
        }
    }
}

fn standalone_environments(context: &mut Context) {
    static ENVIRONMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[ \t]*\\begin\{(aligned|align\*?|equation\*?|gather\*?|cases|matrix|pmatrix|bmatrix)\}").unwrap()
    });
    let markdown = context.markdown;
    for capture in ENVIRONMENT.captures_iter(markdown) {
        let whole = capture.get(0).unwrap();
        let name = &capture[1];
        let end_marker = format!("\\end{{{name}}}");
        let Some(end) = markdown[whole.end()..].find(&end_marker).map(|at| whole.end() + at + end_marker.len()) else {
            continue;
        };
        if end - whole.start() > 12_000 || !markdown[end..].split('\n').next().unwrap_or("").trim().is_empty() {
            continue;
        }
        let start = whole.start() + (whole.as_str().len() - whole.as_str().trim_start().len());
        if let Some(body) = repaired_formula(&markdown[start..end]) {
            let after = format!("$$\n{body}\n$$");
            context.add(start, end, after, "Enclose a standalone LaTeX environment", false);
        }
    }
}

fn standalone_lines(context: &mut Context) {
    let markdown = context.markdown;
    let mut offset = 0;
    for line in markdown.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let content = line.trim_end_matches(['\n', '\r']);
        let quote_len = content.len() - content.trim_start_matches(|c: char| c == '>' || c == ' ' || c == '\t').len();
        let quote = &content[..quote_len];
        let mut expression = content[quote_len..].trim();
        if expression.is_empty() {
            continue;
        }
        let mut reason = "Enclose a standalone formula missing dollar signs";
        let mut delimited = false;
        let leading = expression.len() - expression.trim_start_matches('$').len();
        let trailing = expression.len() - expression.trim_end_matches('$').len();
        if leading > 0 || trailing > 0 {
            if leading == trailing {
                continue;
            }
            let inner = expression.trim_matches('$').trim();
            if !math_only(inner) {
                continue;
            }
            expression = inner;
            delimited = true;
            reason = if leading > 0 {
                "Complete an unfinished math dollar delimiter"
            } else {
                "Restore a missing opening math dollar delimiter"
            };
        }
        if !math_only(expression) {
            continue;
        }
        let Some(body) = repaired_formula(expression) else { continue };
        let from = start + content.find(content[quote_len..].trim()).unwrap_or(quote_len).max(quote_len);
        let to = start + content.len();
        let after = if quote.contains('>') { format!("$${body}$$") } else { format!("$$\n{body}\n$$") };
        context.add(from, to, after, reason, delimited);
    }
}

/// `\frac{a}{b}` in prose without dollars: take balanced TeX arguments and
/// stop at prose. A lone Greek command in a sentence is not guessed.
fn inline_commands(context: &mut Context) {
    static START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\(?:frac|dfrac|tfrac|sqrt|boxed|mathbb|mathbf|vec)\b").unwrap());
    let markdown = context.markdown;
    let bytes = markdown.as_bytes();
    for found in START.find_iter(markdown) {
        let from = found.start();
        if overlaps(&context.protected, from, found.end()) || overlaps(&context.math, from, found.end()) {
            continue;
        }
        // Already after an opening `$` (however malformed the formula is):
        // wrapping it again added one more `$` on every application.
        if open_dollars_before(context, from) % 2 == 1 {
            continue;
        }
        let limit = markdown.len().min(from + 2000);
        let (mut end, mut depth) = (from, 0i32);
        while end < limit {
            let ch = bytes[end];
            if matches!(ch, b'\n' | b'$' | b'`') || depth == 0 && matches!(ch, b',' | b';' | b':' | b'!' | b'?') {
                break;
            }
            if ch == b'\\' {
                let rest = &markdown[end + 1..];
                let length = rest.bytes().take_while(u8::is_ascii_alphabetic).count().max(
                    rest.chars().next().filter(|c| *c != '\n').map_or(0, char::len_utf8),
                );
                if length == 0 {
                    break;
                }
                end += 1 + length;
                continue;
            }
            if ch == b'{' {
                depth += 1;
            } else if ch == b'}' {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            if depth == 0 && ch.is_ascii_alphabetic() {
                let word: String = markdown[end..].chars().take_while(char::is_ascii_alphabetic).collect();
                if word.len() > 1 && !["sin", "cos", "tan", "log", "ln", "exp"].contains(&word.as_str()) {
                    break;
                }
                end += word.len();
                continue;
            }
            if depth == 0 && ch == b'.' && !bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
                break;
            }
            end += 1;
        }
        if !markdown.is_char_boundary(end) {
            continue;
        }
        let raw = markdown[from..end].trim_end();
        if raw.is_empty() {
            continue;
        }
        let closing = markdown[from + raw.len()..].bytes().take_while(|&b| b == b'$').count().min(2);
        if let Some(body) = repaired_formula(raw) {
            let to = from + raw.len() + closing;
            let after = context.wrap(&body, false, from, to);
            context.add(from, to, after, "Enclose an inline formula missing dollar signs", false);
        }
    }
}

/// `## **Title**`: headings are already bold, and the markers break anchors.
fn bold_headings(context: &mut Context) {
    static BOLD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^(#{1,6}[ \t]+)(\*\*|__)([^*_\n](?:[^\n]*?[^*_\n])?)(\*\*|__)[ \t]*$").unwrap()
    });
    let markdown = context.markdown;
    for capture in BOLD.captures_iter(markdown) {
        if capture[2] != capture[4] || capture[3].contains("**") || capture[3].contains("__") {
            continue;
        }
        let whole = capture.get(0).unwrap();
        let after = format!("{}{}", &capture[1], capture[3].trim());
        context.add(whole.start(), whole.end(), after, "Remove bold markers wrapping a heading", false);
    }
}

/// `?utm_source=chatgpt.com` on cited links.
fn tracking_links(context: &mut Context) {
    static TRACKING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\]\((https?://[^)\s]*?)([?&])utm_source=chatgpt\.com(&[^)\s]*)?\)").unwrap()
    });
    let markdown = context.markdown;
    // Links themselves are protected; this repair only edits the URL tail.
    let protected = std::mem::take(&mut context.protected);
    let mut kept = Vec::new();
    for capture in TRACKING.captures_iter(markdown) {
        let whole = capture.get(0).unwrap();
        let rest = capture.get(3).map_or("", |rest| rest.as_str());
        let url = if capture[2] == *"?" {
            match rest.strip_prefix('&') {
                Some(tail) if !tail.is_empty() => format!("{}?{tail}", &capture[1]),
                _ => capture[1].to_owned(),
            }
        } else {
            format!("{}{rest}", &capture[1])
        };
        kept.push((whole.start(), whole.end(), format!("]({url})")));
    }
    // Restore protection for every other repair, but allow these URL edits.
    context.protected = protected
        .into_iter()
        .filter(|&(start, end)| !kept.iter().any(|&(from, to, _)| from >= start && to <= end))
        .collect();
    for (from, to, after) in kept {
        context.add(from, to, after, "Remove chat tracking from a cited link", false);
    }
}

/// Apply `repairs` (from `suggest_repairs` on the same text), last first.
pub fn apply_repairs(markdown: &str, repairs: &[Repair]) -> String {
    let mut ordered: Vec<&Repair> = repairs.iter().collect();
    ordered.sort_by_key(|repair| std::cmp::Reverse(repair.from));
    let mut text = markdown.to_owned();
    for repair in ordered {
        if text.get(repair.from..repair.to) == Some(repair.before.as_str()) {
            text.replace_range(repair.from..repair.to, &repair.after);
        }
    }
    text
}

/// Repairs for pasted text (Qt's `repairPastedMath`): only changes inside
/// the paste, and none when the caret is already inside math or code.
pub fn repair_pasted(text: &str, before: &str) -> String {
    if !text.contains(['\\', '$', '^', '#', '*']) {
        return text.to_owned();
    }
    let line = before.rsplit('\n').next().unwrap_or("");
    let open_dollars = line.matches('$').count() - line.matches("\\$").count();
    if open_dollars % 2 == 1
        || before.matches("```").count() % 2 == 1
        || before.rfind("\\(") > before.rfind("\\)")
        || before.rfind("\\[") > before.rfind("\\]")
    {
        return text.to_owned();
    }
    let repairs: Vec<Repair> = suggest_repairs(text)
        .into_iter()
        .map(|mut repair| {
            // A one-line formula pasted mid-sentence stays inline.
            if repair.reason == "Enclose a standalone formula missing dollar signs"
                && (repair.from == 0 && !line.trim().is_empty())
            {
                if let Some(inner) = repair.after.strip_prefix("$$\n").and_then(|rest| rest.strip_suffix("\n$$")) {
                    if !inner.contains('\n') {
                        repair.after = format!("${inner}$");
                    }
                }
            }
            repair
        })
        .collect();
    apply_repairs(text, &repairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(markdown: &str) -> String {
        apply_repairs(markdown, &suggest_repairs(markdown))
    }

    #[test]
    fn chatgpt_display_and_inline_math() {
        let note = "For a signal \\\\(x(t)\\\\), its transform is:\n\n\\\\[ \\boxed{ X(f)=\\int\\_{-\\infty}^{\\infty} x(t)e^{-j2\\pi ft}\\\\,dt } \\\\]\n";
        let out = fixed(note);
        assert!(out.contains("For a signal $x(t)$, its"), "{out}");
        assert!(out.contains("$$\n\\boxed{ X(f)=\\int_{-\\infty}^{\\infty} x(t)e^{-j2\\pi ft}\\,dt }\n$$"), "{out}");
    }

    #[test]
    fn stray_dollars_around_escaped_delimiters() {
        let note = "Its transform is:\n\n\\\\[ $\\boxed{ X(f)=\\frac12[\\delta(f-5)+\\delta(f+5)] } \\\\]$\n\nHere, \\\\(\\delta\\\\) is it.\n";
        let out = fixed(note);
        assert!(out.contains("$$\n\\boxed{ X(f)=\\frac12[\\delta(f-5)+\\delta(f+5)] }\n$$"), "{out}");
        assert!(!out.contains("\\\\["), "{out}");
        assert!(!out.contains("\\\\]"), "{out}");
        assert!(out.contains("Here, $\\delta$ is it."), "{out}");
        assert_eq!(fixed("Say $\\\\( x^2 + \\frac{1}{2} \\\\)$ now.\n"), "Say $x^2 + \\frac{1}{2}$ now.\n");
    }

    #[test]
    fn chatgpt_table_cells_stay_in_one_cell() {
        let note = "| Term | Meaning |\n| --- | --- |\n| \\\\(|X(f)|\\\\) | Magnitude |\n";
        let out = fixed(note);
        assert!(out.contains("| $\\|X(f)\\|$ | Magnitude |"), "{out}");
    }

    #[test]
    fn bold_headings_and_tracking() {
        let note = "## **1. The basic idea**\n\n[medium.com](https://medium.com/a?utm_source=chatgpt.com)\n[x](https://x.org/p?a=1&utm_source=chatgpt.com)\n";
        let out = fixed(note);
        assert!(out.starts_with("## 1. The basic idea\n"), "{out}");
        assert!(out.contains("(https://medium.com/a)"), "{out}");
        assert!(out.contains("(https://x.org/p?a=1)"), "{out}");
    }

    #[test]
    fn escaped_subscripts_in_existing_math() {
        let out = fixed("Area $\\int\\_0^1 x\\,dx$ here.\n");
        assert_eq!(out, "Area $\\int_0^1 x\\,dx$ here.\n");
    }

    #[test]
    fn leaves_code_links_currency_and_valid_math() {
        for note in [
            "Costs $5 and $10 today.\n",
            "`\\\\[ x \\\\]` in code\n",
            "```\n\\\\[ x^2 \\\\]\n```\n",
            "Fine $x^2 + y_1$ math.\n",
            "A [link \\(x\\)](https://a.b) here.\n",
            "Line break $$\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}$$\n",
        ] {
            assert_eq!(fixed(note), note, "{note}");
        }
    }

    #[test]
    fn standalone_formula_and_environment() {
        assert_eq!(fixed("x^2 + y^2 = z^2\n"), "$$\nx^2 + y^2 = z^2\n$$\n");
        assert_eq!(
            fixed("\\begin{align*}\na &= b\n\\end{align*}\n"),
            "$$\n\\begin{aligned}\na &= b\n\\end{aligned}\n$$\n"
        );
    }

    #[test]
    fn paste_inside_math_is_untouched() {
        assert_eq!(repair_pasted("\\\\(x\\\\)", "Value $a + "), "\\\\(x\\\\)");
        assert_eq!(repair_pasted("\\\\(x_1\\\\)", "Value "), "$x_1$");
    }
}

#[cfg(test)]
mod idempotence {
    use super::*;

    const TABLE: &str = "| A | B |\n| --- | --- |\n";

    fn once(markdown: &str) -> String {
        apply_repairs(markdown, &suggest_repairs(markdown))
    }

    /// Applying the repairs N times equals applying them once.
    fn assert_idempotent(markdown: &str) -> String {
        let first = once(markdown);
        let mut text = first.clone();
        for round in 2..=6 {
            text = once(&text);
            assert_eq!(text, first, "round {round} changed the note again:\n{markdown}");
        }
        first
    }

    #[test]
    fn the_corrupted_ece_rows_collapse_to_one_formula() {
        for (row, expected) in [
            (
                r"| $e^{-a|t|}$ ($a > 0$) | $$$$$$$\dfrac{2a}{a^2 + \omega^2}$ |",
                r"| $e^{-a|t|}$ ($a > 0$) | $\dfrac{2a}{a^2 + \omega^2}$ |",
            ),
            (
                r"| $x(at)$ ($a \ne 0$) | $$\dfrac{1}{\|a\|} X\!\left(j\dfrac{\omega}{a}\right)$ |",
                r"| $x(at)$ ($a \ne 0$) | $\dfrac{1}{\|a\|} X\!\left(j\dfrac{\omega}{a}\right)$ |",
            ),
            (
                r"| $\displaystyle\int_{-\infty}^{\infty} |x(t)|^2\,dt$ | $\displaystyle$$$$$$\frac{1}{2\pi}\int_{-\infty}^{\infty} \|X(j\omega)\|^2\,d\omega$ |",
                r"| $\displaystyle\int_{-\infty}^{\infty} |x(t)|^2\,dt$ | $\displaystyle\frac{1}{2\pi}\int_{-\infty}^{\infty} \|X(j\omega)\|^2\,d\omega$ |",
            ),
            (
                r"| $\infty$ | Fastest rate ($.$$\frac{dv_o}{dt}\|_{\max}$) |",
                r"| $\infty$ | Fastest rate ($\frac{dv_o}{dt}\|_{\max}$) |",
            ),
        ] {
            let note = format!("{TABLE}{row}\n");
            assert_eq!(assert_idempotent(&note), format!("{TABLE}{expected}\n"));
        }
    }

    #[test]
    fn repairs_are_idempotent_on_mixed_notes() {
        let cases = [
            "Inline \\frac{a}{b} in prose and $x$ here.\n",
            "Chat \\\\( x^2 \\\\) and \\\\[ \\frac{1}{2} \\\\] done.\n",
            "| T | M |\n| --- | --- |\n| \\\\(|X(f)|\\\\) | Mag |\n| $\\dfrac{1}{2}$ | $$\\frac{a}{b}$$ |\n",
            "$$\n\\frac{a}{b}\n$$\n\n\\begin{aligned}\nx &= 1\n\\end{aligned}\n",
            "Two $a$ $\\frac{b}{c}$ and $x$$\\frac{1}{2}$ adjacent.\n",
            "\\$x^2\\$ copied and \\sqrt{2 broken.\n",
            "Unclosed $\\frac{1}{2} then \\frac{3}{4} on one line.\n",
            "$$$\\frac{1}{2}$ and ($.$$\\sqrt{x}$)\n",
        ];
        for case in cases {
            assert_idempotent(case);
        }
    }

    #[test]
    fn readers_parse_corrupted_runs_as_one_formula_with_the_same_length() {
        for (row, expected) in [
            ("| x | $$$$$$$\\dfrac{2a}{b}$ |", "| x | ${}{}{}\\dfrac{2a}{b}$ |"),
            ("| x | $$\\dfrac{1}{\\|a\\|}$ |", "| x | $\\dfrac{1}{\\|a\\|}$  |"),
            ("| x | $\\displaystyle$$$$$$\\frac{1}{2}$ |", "| x | $\\displaystyle{}{}{}\\frac{1}{2}$ |"),
            ("| x | ($.$$\\frac{a}{b}$) |", "| x | (${} \\frac{a}{b}$) |"),
        ] {
            let note = format!("{TABLE}{row}\n");
            let masked = mask_dollar_runs(&note);
            assert_eq!(masked.len(), note.len());
            assert_eq!(masked, format!("{TABLE}{expected}\n"));
        }
        let clean = "Plain $\\frac{a}{b}$ and $$x$$.\n";
        assert!(matches!(mask_dollar_runs(clean), std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn balanced_formulas_are_never_given_more_dollars() {
        for note in [
            "Two $a$ $\\frac{b}{c}$ formulas.\n",
            "Display $$\\frac{a}{b}$$ inline.\n",
            "| A | B |\n| --- | --- |\n| $\\frac{a}{b}$ | $|x|$ |\n",
        ] {
            assert_eq!(once(note), note, "{note}");
        }
    }
}
