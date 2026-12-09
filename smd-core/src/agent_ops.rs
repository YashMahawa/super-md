//! Agent document operations on a note's Markdown, shared by the native
//! apps (Android calls them through JNI). A port of the web reader's
//! `agentOperations.ts`: offsets are Unicode code points, as the Python CLI
//! and MCP clients expect. Revisions (SHA-256) stay with the caller.
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

type Result<T> = std::result::Result<T, String>;

/// Runs one request (`action` plus its arguments) against `content`.
/// Patches and LaTeX repairs return `patchedContent` for the caller to commit.
pub fn handle(request: &Value, content: &str) -> Result<Value> {
    let int = |key: &str| request.get(key).filter(|value| !value.is_null());
    match request["action"].as_str().unwrap_or_default() {
        "read_tab" => read(content, int("offset"), int("limit"), int("heading"), request.get("view").and_then(Value::as_str).unwrap_or("prose"), None),
        "outline_tab" => outline_page(content, int("offset"), int("limit")),
        "search_tab" => search(content, request),
        "list_diagrams" => {
            let diagrams = diagrams(content);
            let offset = bounded(int("offset"), 0, 0, diagrams.len())?;
            let limit = bounded(int("limit"), 80, 1, 80)?;
            let end = diagrams.len().min(offset + limit);
            Ok(json!({ "diagrams": diagrams[offset..end].iter().map(Diagram::metadata).collect::<Vec<_>>(),
                "total": diagrams.len(), "nextOffset": (end < diagrams.len()).then_some(end), "truncated": end < diagrams.len() }))
        }
        "get_diagram" => {
            let diagram = find_diagram(content, request)?;
            let mut value = diagram.metadata();
            merge(&mut value, read(&diagram.source, int("offset"), int("limit"), None, "source", None)?);
            Ok(value)
        }
        "diagram_source" => {
            let diagram = find_diagram(content, request)?;
            Ok(json!({ "id": diagram.id, "kind": diagram.kind, "source": diagram.source, "url": diagram.url }))
        }
        "patch_tab" => {
            let (text, applied, operations) = patch(content, &request["operations"])?;
            Ok(json!({ "changed": text != content, "applied": applied, "operations": operations,
                "sourceLength": text.chars().count(), "patchedContent": text }))
        }
        "latex_review" => {
            let repairs = smd_document::repair::suggest_repairs(content);
            let (mut remaining, mut view) = (48_000usize, Vec::new());
            for (index, repair) in repairs.iter().take(40).enumerate() {
                let clip = |text: &str| text.chars().take(2000).collect::<String>();
                let item = json!({ "index": index, "before": clip(&repair.before), "after": clip(&repair.after), "reason": repair.reason });
                let size = item.to_string().len();
                if size > remaining { break; }
                remaining -= size;
                view.push(item);
            }
            Ok(json!({ "repairs": view, "total": repairs.len(), "truncated": view.len() < repairs.len() }))
        }
        "latex_apply" => {
            let repairs = smd_document::repair::suggest_repairs(content);
            let mut indices: Vec<usize> = request["repairIndices"].as_array()
                .filter(|list| (1..=40).contains(&list.len()))
                .ok_or("Choose 1–40 repairIndices from latex_review")?
                .iter().map(|value| value.as_u64().map(|index| index as usize)).collect::<Option<_>>()
                .ok_or("Choose 1–40 repairIndices from latex_review")?;
            indices.sort_unstable();
            indices.dedup();
            if indices.iter().any(|&index| index >= repairs.len()) { return Err("A selected repair is no longer available".into()); }
            let chosen: Vec<_> = indices.iter().map(|&index| repairs[index].clone()).collect();
            let text = smd_document::repair::apply_repairs(content, &chosen);
            Ok(json!({ "changed": text != content, "applied": indices.len(), "sourceLength": text.chars().count(), "patchedContent": text }))
        }
        "get_context" => context(content, request),
        "export_section" => {
            let (start, end, length) = section(content, &request["heading"])?;
            Ok(json!({ "text": slice(content, start, end), "sectionStart": start, "sectionEnd": end, "documentLength": length }))
        }
        other => Err(format!("Unsupported agent action: {}", other.chars().take(60).collect::<String>())),
    }
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(into), Value::Object(from)) = (into.as_object_mut(), from) { into.extend(from); }
}

fn bounded(value: Option<&Value>, fallback: usize, min: usize, max: usize) -> Result<usize> {
    let Some(value) = value else { return Ok(fallback) };
    value.as_u64().map(|v| v as usize).filter(|v| (min..=max).contains(v))
        .ok_or_else(|| format!("Expected an integer between {min} and {max}"))
}

/// Byte index of code point `offset` (clamped to the end).
fn byte_at(text: &str, offset: usize) -> usize {
    text.char_indices().nth(offset).map_or(text.len(), |(byte, _)| byte)
}

fn slice(text: &str, start: usize, end: usize) -> &str {
    let from = byte_at(text, start);
    &text[from..from + byte_at(&text[from..], end.saturating_sub(start))]
}

fn is_break(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Lines with their terminators (`\r\n` is one), as the desktop splits them.
fn lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, bytes) = (0, text.as_bytes());
    let mut iter = text.char_indices().peekable();
    while let Some((index, character)) = iter.next() {
        if is_break(character) {
            let mut end = index + character.len_utf8();
            if character == '\r' && bytes.get(end) == Some(&b'\n') { end += 1; iter.next(); }
            out.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() { out.push(&text[start..]); }
    out
}

// ---------- Outline and sections ----------

struct Heading { index: usize, level: usize, title: String, line: usize, start: usize, end: usize }

fn outline(text: &str) -> (Vec<Heading>, usize) {
    let heading = regex::Regex::new(r"^ {0,3}(#{1,6})[\t ]+(.+?)\s*#*\s*$").unwrap();
    let fence_open = regex::Regex::new(r"^ {0,3}(`{3,}|~{3,})").unwrap();
    let (mut headings, mut position, mut fence) = (Vec::<Heading>::new(), 0usize, None::<(char, usize)>);
    for (number, line) in lines(text).into_iter().enumerate() {
        let body = line.trim_end_matches(is_break);
        if let Some(found) = fence_open.captures(body) {
            let marker = &found[1];
            let (kind, length) = (marker.chars().next().unwrap(), marker.len());
            match fence {
                None => fence = Some((kind, length)),
                Some((open, size)) if open == kind && length >= size && body[found[0].len()..].trim().is_empty() => fence = None,
                _ => {}
            }
        } else if fence.is_none() {
            if let Some(found) = heading.captures(body) {
                headings.push(Heading { index: headings.len(), level: found[1].len(), title: found[2].chars().take(300).collect(),
                    line: number + 1, start: position, end: 0 });
            }
        }
        position += line.chars().count();
    }
    // A section runs to the next heading of the same or a higher level.
    for index in 0..headings.len() {
        let level = headings[index].level;
        headings[index].end = headings[index + 1..].iter().find(|next| next.level <= level).map_or(position, |next| next.start);
    }
    (headings, position)
}

fn heading_json(heading: &Heading) -> Value {
    json!({ "index": heading.index, "level": heading.level, "title": heading.title, "line": heading.line,
        "start": heading.start, "sectionStart": heading.start, "sectionEnd": heading.end })
}

fn outline_page(text: &str, offset: Option<&Value>, limit: Option<&Value>) -> Result<Value> {
    let (headings, length) = outline(text);
    let offset = bounded(offset, 0, 0, headings.len()).map_err(|_| format!("outline offset must be between 0 and {}", headings.len()))?;
    let limit = bounded(limit, 80, 1, 80).map_err(|_| "outline limit must be between 1 and 80".to_string())?;
    let end = headings.len().min(offset + limit);
    Ok(json!({ "headings": headings[offset..end].iter().map(heading_json).collect::<Vec<_>>(), "offset": offset,
        "total": headings.len(), "nextOffset": (end < headings.len()).then_some(end), "truncated": end < headings.len(), "documentLength": length }))
}

pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for character in title.nfkd().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() { out.push(character) } else if !out.ends_with('-') { out.push('-') }
    }
    out.trim_matches('-').to_string()
}

/// `(sectionStart, sectionEnd, documentLength)` for an outline index, exact
/// title, slug or numbered prefix such as `2.1`.
fn section(text: &str, selector: &Value) -> Result<(usize, usize, usize)> {
    let (headings, length) = outline(text);
    let pick = |matches: Vec<&Heading>, query: &str| -> Result<Option<(usize, usize)>> {
        match matches.len() {
            0 => Ok(None),
            1 => Ok(Some((matches[0].start, matches[0].end))),
            count => Err(format!("Heading selector '{}' is ambiguous ({count} matches); candidates: {}. Use an outline index or a more specific exact title/slug.",
                query.chars().take(80).collect::<String>(),
                matches.iter().take(5).map(|h| format!("{}: {} (line {})", h.index, h.title.chars().take(80).collect::<String>(), h.line)).collect::<Vec<_>>().join("; "))),
        }
    };
    if let Some(index) = selector.as_u64() {
        let heading = headings.get(index as usize).ok_or(format!("Heading index {index} is not present in this document"))?;
        return Ok((heading.start, heading.end, length));
    }
    let query = selector.as_str().map(str::trim).filter(|q| !q.is_empty() && q.len() <= 300)
        .ok_or("heading must be an outline index or exact title, slug, or numbered heading prefix")?;
    let found = pick(headings.iter().filter(|h| h.title == query).collect(), query)?
        .or(pick(headings.iter().filter(|h| slug(&h.title) == slug(query)).collect(), query)?)
        .or(if query.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())) {
            let numbered = regex::Regex::new(&format!(r"^{}(?:$|[\s:)\-—]|\.\s)", regex::escape(query))).unwrap();
            pick(headings.iter().filter(|h| numbered.is_match(&h.title)).collect(), query)?
        } else { None });
    let (start, end) = found.ok_or(format!("No heading matches '{}'; use an exact title, slug, or outline index", query.chars().take(80).collect::<String>()))?;
    Ok((start, end, length))
}

// ---------- Reading ----------

struct Span { start: usize, end: usize, line_start: usize, line_end: usize }

/// Fenced blocks of SVG (and, with `diagrams`, Mermaid and charts), as code
/// point ranges of their bodies.
fn fence_spans(text: &str, diagrams: bool) -> Vec<Span> {
    let fence = regex::Regex::new(r"^ {0,3}(`{3,}|~{3,})").unwrap();
    let (mut spans, mut position) = (Vec::new(), 0usize);
    let mut open: Option<(char, usize, usize, usize, bool, String)> = None;
    let total = lines(text);
    for (number, line) in total.iter().enumerate() {
        let body = line.trim_end_matches(is_break);
        let chars = line.chars().count();
        if let Some(found) = fence.captures(body) {
            let marker = &found[1];
            let (kind, length) = (marker.chars().next().unwrap(), marker.len());
            match &open {
                None => {
                    let language = body[found[0].len()..].trim().split_whitespace().next().unwrap_or("").to_lowercase();
                    let svg = matches!(language.as_str(), "svg" | "svg+xml" | "image/svg+xml");
                    let matched = svg || (diagrams && matches!(language.as_str(), "mermaid" | "smd-chart"));
                    open = Some((kind, length, position + chars, number + 2, matched, String::new()));
                }
                Some((mark, size, start, first, matched, probe)) if *mark == kind && length >= *size => {
                    if *matched || probe.trim_start().to_lowercase().starts_with("<svg") {
                        spans.push(Span { start: *start, end: position, line_start: *first, line_end: (*first).max(number) });
                    }
                    open = None;
                }
                _ => {}
            }
        } else if let Some((_, _, _, _, false, probe)) = &mut open {
            if probe.len() < 2048 { probe.extend(body.chars().take(512)); }
        }
        position += chars;
    }
    if let Some((_, _, start, first, matched, probe)) = open {
        if matched || probe.trim_start().to_lowercase().starts_with("<svg") {
            spans.push(Span { start, end: position, line_start: first, line_end: first.max(total.len()) });
        }
    }
    spans
}

fn read(text: &str, offset: Option<&Value>, limit: Option<&Value>, heading: Option<&Value>, view: &str, max_end: Option<usize>) -> Result<Value> {
    if view != "prose" && view != "source" { return Err("view must be prose or source".into()); }
    let length = text.chars().count();
    let requested = bounded(offset, 0, 0, length)?;
    let (mut section_start, mut section_end) = (0, length);
    if let Some(heading) = heading { (section_start, section_end, _) = section(text, heading)?; }
    if let Some(max) = max_end { section_end = section_end.min(max.max(section_start)); }
    if requested > section_end { return Err(format!("offset must be within the selected section (sectionEnd {section_end})")); }
    let start = if heading.is_some() { section_start.max(requested) } else { requested };
    let count = bounded(limit, 12_000, 1, 12_000)?;
    let spans = if view == "prose" { fence_spans(text, false) } else { Vec::new() };
    // SVG source is replaced by a short marker and does not use the page budget.
    let (mut finish, mut remaining) = (start, count);
    for span in &spans {
        if span.end <= finish || span.start >= section_end || remaining == 0 { continue; }
        if span.start > finish {
            let take = (span.start.min(section_end) - finish).min(remaining);
            finish += take;
            remaining -= take;
            if remaining == 0 { break; }
        }
        finish = section_end.min(finish.max(span.end));
    }
    if remaining > 0 { finish = section_end.min(finish + remaining); }
    let (mut page, mut omissions, mut cursor) = (String::new(), Vec::new(), start);
    for span in &spans {
        let (left, right) = (start.max(span.start), finish.min(span.end));
        if left >= right { continue; }
        page.push_str(slice(text, cursor, left));
        let item = json!({ "source_start": span.start, "source_end": span.end, "line_start": span.line_start, "line_end": span.line_end,
            "omitted_chars": span.end - span.start, "omitted_lines": (span.line_end + 1).saturating_sub(span.line_start).max(1) });
        page.push_str(&format!("[SVG omitted: {} chars, source lines {}–{}]\n", span.end - span.start, span.line_start, span.line_end));
        omissions.push(item);
        cursor = right;
    }
    page.push_str(slice(text, cursor, finish));
    Ok(json!({ "returned_chars": page.chars().count(), "text": page, "svg_omissions": omissions, "start": start, "end": finish,
        "total_chars": section_end - section_start, "next_offset": (finish < section_end).then_some(finish), "truncated": finish < section_end,
        "view": view, "sectionStart": section_start, "sectionEnd": section_end, "documentLength": length }))
}

// ---------- Search ----------

/// Literals, dot, classes and anchors only: no pattern can backtrack.
fn safe_regex(query: &str) -> Result<regex::Regex> {
    let (mut in_class, mut escaped) = (false, false);
    for character in query.chars() {
        if escaped {
            if character.is_ascii_digit() && character != '0' || character == 'k' { return Err("regex supports no backreferences".into()); }
            if !in_class && (character == 'b' || character == 'B') { return Err("regex supports no zero-width word-boundary assertions".into()); }
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '[' => in_class = true,
            ']' => in_class = false,
            '*' | '+' | '?' | '{' | '}' | '(' | ')' | '|' if !in_class => return Err("regex supports literals, dot, character classes and anchors only; quantifiers, groups and alternation are not supported".into()),
            _ => {}
        }
    }
    if escaped { return Err("regex ends with an incomplete escape".into()); }
    let compiled = regex::RegexBuilder::new(query).multi_line(true).size_limit(1 << 20).build()
        .map_err(|_| "regex is not valid in the supported safe subset".to_string())?;
    if compiled.is_match("") { return Err("regex must match at least one character".into()); }
    Ok(compiled)
}

fn search(text: &str, request: &Value) -> Result<Value> {
    let query = request["query"].as_str().filter(|q| !q.is_empty() && q.chars().count() <= 500).ok_or("query must contain 1–500 characters")?;
    let length = text.chars().count();
    let get = |key: &str| request.get(key).filter(|value| !value.is_null());
    let maximum = bounded(get("limit"), 10, 1, 25)?;
    let around = bounded(get("context"), 100, 0, 500)?;
    let offset = bounded(get("offset"), 0, 0, length)?;
    let mut flags = [false; 4];
    for (slot, key) in ["caseSensitive", "wholeWord", "regex", "excludeDiagrams"].iter().enumerate() {
        if let Some(value) = get(key) { flags[slot] = value.as_bool().ok_or(format!("{key} must be a boolean"))?; }
    }
    let [case_sensitive, whole_word, use_regex, exclude] = flags;
    let matcher = if use_regex { safe_regex(query)? } else {
        regex::RegexBuilder::new(&regex::escape(query)).case_insensitive(!case_sensitive).build().map_err(|e| e.to_string())?
    };
    let spans = if exclude { fence_spans(text, true) } else { Vec::new() };
    let word = |character: Option<char>| character.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let (mut matches, mut total, mut remaining) = (Vec::new(), 0usize, 0usize);
    let (mut cursor_byte, mut cursor_cp, mut line, mut line_byte) = (0usize, 0usize, 1usize, 0usize);
    for found in matcher.find_iter(text) {
        if found.is_empty() { continue; }
        cursor_cp += text[cursor_byte..found.start()].chars().count();
        cursor_byte = found.start();
        let (start, end) = (cursor_cp, cursor_cp + found.as_str().chars().count());
        if whole_word && (word(text[..found.start()].chars().next_back()) || word(text[found.end()..].chars().next())) { continue; }
        if spans.iter().any(|span| start < span.end && end > span.start) { continue; }
        total += 1;
        if start < offset { continue; }
        remaining += 1;
        if matches.len() < maximum {
            line += text[line_byte..found.start()].matches('\n').count();
            line_byte = found.start();
            let snippet = start.saturating_sub(around);
            matches.push(json!({ "offset": start, "line": line, "text": slice(text, snippet, (end + around).min(length)),
                "matchOffset": start, "matchLength": end - start, "snippetOffset": snippet }));
        }
    }
    let truncated = remaining > matches.len();
    let next = matches.last().filter(|_| truncated).map(|last| last["matchOffset"].as_u64().unwrap() + last["matchLength"].as_u64().unwrap());
    Ok(json!({ "matches": matches, "truncated": truncated, "totalMatches": total, "remainingMatches": remaining, "nextOffset": next }))
}

// ---------- Patching ----------

fn patch(source: &str, operations: &Value) -> Result<(String, usize, Vec<Value>)> {
    let list = operations.as_array().filter(|list| (1..=100).contains(&list.len()) && operations.to_string().len() <= 64_000)
        .ok_or("Provide 1–100 patch operations within 64 KB")?;
    let mut text = source.to_string();
    let mut summaries = Vec::new();
    for (index, operation) in list.iter().enumerate() {
        let fail = |message: String| format!("operations[{index}]: {message}");
        let op = operation.as_object().ok_or_else(|| fail("Each patch must be an object".into()))?;
        let allow = |keys: &[&str]| -> Result<()> {
            match op.keys().find(|key| !keys.contains(&key.as_str())) {
                Some(key) => Err(fail(format!("Unknown field '{key}'; expected {}", keys.join(", ")))),
                None => Ok(()),
            }
        };
        let kind = op.get("type").and_then(Value::as_str).unwrap_or_default();
        let (start, end, delta);
        match kind {
            "replace" => {
                allow(&["type", "old", "new", "count", "expectedCount"])?;
                let old = op.get("old").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| fail("replace.old must be non-empty text".into()))?;
                let new = op.get("new").and_then(Value::as_str).ok_or_else(|| fail("replace.new must be text".into()))?;
                let expected = match op.get("expectedCount") {
                    None => None,
                    Some(value) => Some(value.as_u64().filter(|&n| n >= 1).ok_or_else(|| fail("replace.expectedCount must be a positive integer".into()))? as usize),
                };
                let all = match op.get("count") {
                    None => expected.is_some_and(|n| n > 1),
                    Some(value) if value == &json!(1) => false,
                    Some(value) if value == &json!("all") => true,
                    Some(_) => return Err(fail("replace.count must be 1 or 'all'".into())),
                };
                let positions: Vec<usize> = text.match_indices(old).map(|(at, _)| at).collect();
                let found = positions.len();
                if (!all && found != 1) || (all && found == 0) || expected.is_some_and(|n| n != found) {
                    let wanted = expected.map_or(if all { "at least one".to_string() } else { "one".to_string() }, |n| n.to_string());
                    return Err(fail(format!("Exact replacement expected {wanted} match; found {found}")));
                }
                let used = if all { &positions[..] } else { &positions[..1] };
                start = text[..used[0]].chars().count();
                let last = used[used.len() - 1] + old.len();
                end = start + text[used[0]..last].chars().count();
                delta = (new.chars().count() as i64 - old.chars().count() as i64) * used.len() as i64;
                text = if all { text.replace(old, new) } else { text.replacen(old, new, 1) };
            }
            "lines" | "insert" => {
                let insert = kind == "insert";
                allow(if insert { &["type", "line", "text"] } else { &["type", "start_line", "end_line", "text"] })?;
                let rows = lines(&text);
                let count = rows.len();
                let key = if insert { "insert.line" } else { "lines.start_line" };
                let first = op.get(if insert { "line" } else { "start_line" }).and_then(Value::as_i64).ok_or_else(|| fail(format!("{key} must be an integer")))?;
                if first < 1 || first as usize > count + 1 { return Err(fail(format!("{key} must be between 1 and {}", count + 1))); }
                let first = first as usize;
                let last = if insert { first } else {
                    let last = op.get("end_line").and_then(Value::as_i64).ok_or_else(|| fail("lines.end_line must be an integer".into()))?;
                    if last < first as i64 || last as usize > count + 1 { return Err(fail(format!("lines.end_line must be between {first} and {}", count + 1))); }
                    last as usize
                };
                let mut replacement = op.get("text").and_then(Value::as_str).ok_or_else(|| fail(format!("{} must be text", if insert { "insert.text" } else { "lines.text" })))?.to_string();
                let (from, to) = (first - 1, if insert { first - 1 } else { last.min(count) });
                let ends_break = |line: &str| line.chars().next_back().is_some_and(is_break);
                if insert && first == count + 1 && count > 0 && !ends_break(rows[count - 1]) {
                    let newline = if count >= 2 { rows[0].strip_prefix(rows[0].trim_end_matches(is_break)).unwrap_or("\n") } else { "\n" };
                    replacement.insert_str(0, if newline.is_empty() { "\n" } else { newline });
                }
                if !replacement.is_empty() && !ends_break(&replacement) && !insert && last <= count && ends_break(rows[last - 1]) { replacement.push('\n'); }
                start = rows[..from].iter().map(|line| line.chars().count()).sum();
                let removed: usize = rows[from..to].iter().map(|line| line.chars().count()).sum();
                end = start + removed;
                delta = replacement.chars().count() as i64 - removed as i64;
                let head: usize = rows[..from].iter().map(|line| line.len()).sum();
                let tail: usize = head + rows[from..to].iter().map(|line| line.len()).sum::<usize>();
                text.replace_range(head..tail, &replacement);
            }
            _ => return Err(fail("Patch type must be 'replace', 'lines' or 'insert'".into())),
        }
        if text.len() > 20_000_000 { return Err(fail("Edited Markdown exceeds 20 MB".into())); }
        summaries.push(json!({ "operationIndex": index, "type": kind, "startOffset": start, "endOffset": end, "deltaChars": delta }));
    }
    Ok((text, list.len(), summaries))
}

// ---------- Diagrams and images ----------

struct Diagram { id: String, kind: String, source: String, url: Option<String>, label: Option<String>, start: usize, end: usize }

impl Diagram {
    fn metadata(&self) -> Value {
        let preview = self.label.clone().unwrap_or_else(|| if self.kind == "svg" { "SVG drawing".into() } else { self.source.chars().take(160).collect() });
        let mut value = json!({ "id": self.id, "kind": self.kind, "sourceStart": self.start, "sourceEnd": self.end,
            "sourceChars": self.source.chars().count(), "preview": preview });
        if let Some(url) = &self.url {
            value["assetReference"] = json!(if url.starts_with("data:") { "(embedded image)".to_string() } else { url.chars().take(512).collect() });
        }
        value
    }
}

/// Diagrams (SVG, Mermaid, charts, trees) and images, with IDs stable for a revision.
fn diagrams(text: &str) -> Vec<Diagram> {
    let (mut out, mut cp, mut byte) = (Vec::new(), 0usize, 0usize);
    let mut to_cp = |target: usize| { cp += text[byte..target].chars().count(); byte = target; cp };
    let mut open: Option<(String, usize, String)> = None;
    let mut image: Option<(String, usize, std::ops::Range<usize>, String)> = None;
    for (event, range) in Parser::new_ext(text, Options::all()).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                let lang = smd_document::fence_language(info.split_whitespace().next().unwrap_or(""));
                if matches!(lang.as_str(), "svg" | "mermaid" | "smd-chart" | "smd-tree" | "smd-diagram") { open = Some((lang, range.start, String::new())); }
            }
            Event::Text(body) if open.is_some() => open.as_mut().unwrap().2.push_str(&body),
            Event::End(TagEnd::CodeBlock) => if let Some((kind, from, body)) = open.take() {
                let start = to_cp(from);
                let end = to_cp(range.end);
                out.push(Diagram { id: format!("diagram:{start}"), kind, source: body, url: None, label: None, start, end });
            },
            Event::Start(Tag::Image { dest_url, .. }) => image = Some((dest_url.to_string(), range.start, range, String::new())),
            Event::Text(alt) | Event::Code(alt) if image.is_some() => image.as_mut().unwrap().3.push_str(&alt),
            Event::End(TagEnd::Image) => if let Some((url, from, range, alt)) = image.take() {
                let start = to_cp(from);
                let end = to_cp(range.end);
                out.push(Diagram { id: format!("diagram:image:{start}"), kind: "image".into(), source: text[range].to_string(), url: Some(url),
                    label: Some(if alt.is_empty() { "Image".into() } else { alt }), start, end });
            },
            _ => {}
        }
    }
    out
}

fn find_diagram(text: &str, request: &Value) -> Result<Diagram> {
    if request["expectedRevision"].as_str().is_none_or(str::is_empty) { return Err("A current expectedRevision is required to retrieve this diagram".into()); }
    let id = request["diagramId"].as_str().unwrap_or_default();
    diagrams(text).into_iter().find(|item| item.id == id).ok_or_else(|| "Diagram not found in this revision".into())
}

// ---------- Context ----------

/// What the person is looking at: `visibleStart`/`visibleEnd` (code points)
/// come from the native view; the visible source is bounded to ~23 KB.
fn context(text: &str, request: &Value) -> Result<Value> {
    let length = text.chars().count();
    let start = request["visibleStart"].as_u64().unwrap_or(0).min(length as u64) as usize;
    let end = (request["visibleEnd"].as_u64().unwrap_or(length as u64) as usize).clamp(start, length);
    let limit = request["limit"].as_u64().unwrap_or(6000).clamp(1, 12_000);
    let (headings, _) = outline(text);
    let heading = headings.iter().take_while(|h| h.start <= start).last().map(|h| h.title.clone()).unwrap_or_default();
    let mut visible = read(text, Some(&json!(start)), Some(&json!(limit)), None, "prose", Some(end.max(start + 1)))?;
    visible["total_chars"] = json!(length);
    visible["next_offset"] = json!((visible["end"].as_u64().unwrap() < length as u64).then_some(visible["end"].clone()));
    visible["truncated"] = json!(visible["end"].as_u64().unwrap() < length as u64);
    let visible_text: String = visible["text"].as_str().unwrap_or_default().trim().chars().take(2000).collect();
    let shown: Vec<_> = diagrams(text).iter().filter(|d| d.end > start && d.start < end.max(start + 1)).take(30).map(Diagram::metadata).collect();
    let mut value = json!({ "reading": { "offset": start, "heading": heading, "visibleText": visible_text },
        "visibleSource": visible, "diagrams": shown });
    // Keep get_context within the MCP's 24 KB response cap.
    while value.to_string().len() > 23_000 {
        let current = value["visibleSource"]["text"].as_str().unwrap_or_default().to_string();
        let chars = current.chars().count();
        if chars <= 200 { break; }
        let keep = (chars * 7 / 10).max(200);
        let next = start + keep;
        let source = &mut value["visibleSource"];
        source["text"] = json!(current.chars().take(keep).collect::<String>());
        source["returned_chars"] = json!(keep);
        source["end"] = json!(next);
        source["next_offset"] = json!((next < length).then_some(next));
        source["truncated"] = json!(next < length);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(request: Value, content: &str) -> Value { handle(&request, content).unwrap() }

    #[test]
    fn reads_in_code_points_and_elides_svg() {
        let doc = "😀 intro\n```svg\n<svg/>\n```\nafter";
        let page = run(json!({"action": "read_tab", "limit": 100}), doc);
        assert_eq!(page["documentLength"], 31);
        assert!(page["text"].as_str().unwrap().contains("[SVG omitted: 7 chars, source lines 3–3]"), "{page}");
        let source = run(json!({"action": "read_tab", "offset": 2, "limit": 5, "view": "source"}), doc);
        assert_eq!(source["text"], "intro");
    }

    #[test]
    fn outlines_sections_and_resolves_selectors() {
        let doc = "# One\ntext\n## 2.1 Two\n```\n# not\n```\n# Three\n";
        let page = run(json!({"action": "outline_tab"}), doc);
        assert_eq!(page["total"], 3);
        assert_eq!(page["headings"][1]["sectionEnd"], page["headings"][2]["start"]);
        let section = run(json!({"action": "read_tab", "heading": "2.1"}), doc);
        assert!(section["text"].as_str().unwrap().starts_with("## 2.1 Two"));
        assert_eq!(run(json!({"action": "read_tab", "heading": "one"}), doc)["sectionStart"], 0);
    }

    #[test]
    fn searches_case_folded_whole_words_and_safe_regexes() {
        let doc = "Cat cat\ncatalog\n```mermaid\ncat\n```\n";
        let found = run(json!({"action": "search_tab", "query": "cat", "wholeWord": true, "excludeDiagrams": true}), doc);
        assert_eq!(found["totalMatches"], 2);
        assert_eq!(found["matches"][1]["offset"], 4);
        assert!(handle(&json!({"action": "search_tab", "query": "a+", "regex": true}), doc).is_err());
        assert_eq!(run(json!({"action": "search_tab", "query": "^cat", "regex": true}), doc)["totalMatches"], 2);
    }

    #[test]
    fn patches_replace_lines_and_insert() {
        let doc = "a\nb\nc";
        let ops = json!([{"type": "replace", "old": "b", "new": "B"}, {"type": "lines", "start_line": 1, "end_line": 1, "text": "A"},
            {"type": "insert", "line": 4, "text": "d"}]);
        let result = run(json!({"action": "patch_tab", "operations": ops}), doc);
        assert_eq!(result["patchedContent"], "A\nB\nc\nd");
        assert_eq!(result["operations"][0]["startOffset"], 2);
        let error = handle(&json!({"action": "patch_tab", "operations": [{"type": "replace", "old": "x", "new": ""}]}), doc).unwrap_err();
        assert!(error.starts_with("operations[0]: Exact replacement expected one match; found 0"), "{error}");
    }

    #[test]
    fn lists_diagrams_and_images_with_stable_ids() {
        let doc = "x ![alt](a.png)\n\n```mermaid\ngraph TD\nA-->B\n```\n";
        let listed = run(json!({"action": "list_diagrams"}), doc);
        assert_eq!(listed["total"], 2);
        assert_eq!(listed["diagrams"][0]["id"], "diagram:image:2");
        let id = listed["diagrams"][1]["id"].clone();
        let one = run(json!({"action": "get_diagram", "diagramId": id, "expectedRevision": "r"}), doc);
        assert_eq!(one["text"], "graph TD\nA-->B\n");
    }

    #[test]
    fn context_reports_heading_and_visible_source() {
        let doc = "# Top\nalpha\n# Second\nbeta gamma\n";
        let value = run(json!({"action": "get_context", "visibleStart": 15, "visibleEnd": 30}), doc);
        assert_eq!(value["reading"]["heading"], "Second");
        assert!(value["visibleSource"]["text"].as_str().unwrap().contains("beta"));
    }
}
