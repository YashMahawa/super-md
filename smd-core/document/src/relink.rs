//! Links that survive a rename or move.
//!
//! When a note, picture or folder moves inside a workspace, every link to it
//! (and every relative link inside a note that moved itself) is rewritten to
//! the new place, keeping how each link was written: a `[[name]]` stays a
//! name, `[[folder/name]]` a path, `[text](../a%20b.md#part)` keeps its
//! encoding, angle brackets and fragment. Code is never touched.
//!
//! Paths are workspace-relative with `/` separators. Resolution matches the
//! apps': a path is looked up beside the linking note, then from the
//! workspace's top; a wikilink with no extension tries the note extensions;
//! a bare wikilink name finds the nearest note with that name.

use pulldown_cmark::{Event, LinkType, Tag};

/// A rename or move: `from` becomes `to`. For a folder, everything inside
/// it moves with it.
#[derive(Debug, Clone, Copy)]
pub struct Moved<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

impl Moved<'_> {
    /// Where `path` is after the move (itself when outside it).
    pub fn apply(&self, path: &str) -> String {
        if path == self.from {
            return self.to.to_owned();
        }
        match path.strip_prefix(self.from).and_then(|rest| rest.strip_prefix('/')) {
            Some(rest) if !self.from.is_empty() => format!("{}/{rest}", self.to),
            _ => path.to_owned(),
        }
    }
}

const NOTE_EXTENSIONS: [&str; 4] = ["md", "smd", "reze", "markdown"];

/// `source` (the note at `note`, which is at `note_after` once the move is
/// done) with its links following `moved`, or `None` when no link changes.
/// `files` lists every file in the workspace before the move.
pub fn relink(source: &str, note: &str, note_after: &str, moved: &Moved, files: &[String]) -> Option<String> {
    let known: std::collections::HashSet<&str> = files.iter().map(String::as_str).collect();
    let context = Context { note, note_after, moved, files, known: &known };
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (event, span) in crate::Prepared::new(source).events() {
        let (link_type, dest) = match &event {
            Event::Start(Tag::Link { link_type, dest_url, .. } | Tag::Image { link_type, dest_url, .. }) => (*link_type, dest_url.to_string()),
            _ => continue,
        };
        let found = match link_type {
            LinkType::WikiLink { .. } => wikilink_edit(source, span, &context),
            LinkType::Inline => inline_edit(source, span, &dest, &context),
            _ => None,
        };
        if let Some(edit) = found {
            edits.push(edit);
        }
    }
    edits.extend(definition_edits(source, &context));
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|(range, _)| range.start);
    edits.dedup_by(|later, earlier| later.0.start < earlier.0.end);
    let mut out = source.to_owned();
    for (range, text) in edits.into_iter().rev() {
        out.replace_range(range, &text);
    }
    (out != source).then_some(out)
}

struct Context<'a> {
    note: &'a str,
    note_after: &'a str,
    moved: &'a Moved<'a>,
    files: &'a [String],
    known: &'a std::collections::HashSet<&'a str>,
}

impl Context<'_> {
    fn folder(&self) -> &str {
        parent(self.note)
    }
    fn folder_after(&self) -> &str {
        parent(self.note_after)
    }
}

/// How a link named its target, so the new one is written the same way.
#[derive(Clone, Copy, PartialEq)]
enum Base {
    /// From the linking note's folder.
    Note,
    /// From the workspace's top.
    Top,
    /// By name alone (`[[name]]`).
    Name,
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `folder` joined with a relative `path`, `.` and `..` resolved; `None`
/// above the workspace.
fn join(folder: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The path from `folder` to `target`, both workspace-relative.
fn relative(folder: &str, target: &str) -> String {
    let from: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    let to: Vec<&str> = target.split('/').filter(|part| !part.is_empty()).collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - shared];
    parts.extend(&to[shared..]);
    parts.join("/")
}

fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, extension)| extension)
}

fn is_note(path: &str) -> bool {
    extension(path).is_some_and(|extension| NOTE_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(extension)))
}

/// A path as written in a link (`target`) to the file it names, and how.
fn resolve(target: &str, wiki: bool, context: &Context) -> Option<(String, Base)> {
    if target.is_empty() || target.starts_with('/') || target.contains('\\') {
        return None;
    }
    let candidates = |path: &str| {
        let mut tries = vec![path.to_owned()];
        if wiki && !is_note(path) {
            tries.extend(NOTE_EXTENSIONS.iter().map(|extension| format!("{path}.{extension}")));
        }
        tries
    };
    for (base, folder) in [(Base::Note, context.folder()), (Base::Top, "")] {
        let Some(path) = join(folder, target) else { continue };
        if let Some(found) = candidates(&path).into_iter().find(|path| context.known.contains(path.as_str())) {
            return Some((found, base));
        }
    }
    if !wiki {
        return None;
    }
    // A name: the nearest note with that name (case, spaces, dashes and
    // underscores folded), as the apps open it.
    let key = crate::editing::note_key(target);
    let folders = target.rsplit_once('/').map(|(folders, _)| folders.to_lowercase());
    context
        .files
        .iter()
        .filter(|path| is_note(path) && crate::editing::note_key(path) == key)
        .filter(|path| folders.as_ref().is_none_or(|folders| parent(path).to_lowercase().ends_with(folders.as_str())))
        .min_by_key(|path| (!path.starts_with(context.folder()), path.matches('/').count()))
        .map(|path| (path.clone(), if target.contains('/') { Base::Top } else { Base::Name }))
}

/// The new way to write a link to `target` (which was written as `written`),
/// or `None` when it still reads right.
fn rewrite(written: &str, wiki: bool, context: &Context) -> Option<String> {
    let (target, base) = resolve(written, wiki, context)?;
    let after = context.moved.apply(&target);
    let note_moved = context.note != context.note_after;
    if after == target && !(note_moved && base == Base::Note) {
        return None;
    }
    // Keep the extension only if the link had one.
    let had_extension = extension(written.rsplit('/').next().unwrap_or(written)).is_some_and(|written_extension| {
        extension(&target).is_some_and(|extension| extension.eq_ignore_ascii_case(written_extension))
    });
    let shown = |path: &str| -> String {
        if had_extension || !wiki {
            return path.to_owned();
        }
        match extension(path) {
            Some(extension) if is_note(path) => path[..path.len() - extension.len() - 1].to_owned(),
            _ => path.to_owned(),
        }
    };
    let next = match base {
        Base::Name => shown(after.rsplit('/').next().unwrap_or(&after)),
        Base::Top => shown(&after),
        Base::Note => shown(&relative(context.folder_after(), &after)),
    };
    (next != written).then_some(next)
}

/// `[[target#part|alias]]` and `![[target]]`.
fn wikilink_edit(source: &str, span: std::ops::Range<usize>, context: &Context) -> Option<(std::ops::Range<usize>, String)> {
    let text = &source[span.clone()];
    let open = text.find("[[")? + 2;
    let close = open + text[open..].find("]]")?;
    let inner = &text[open..close];
    let end = inner.find(['|', '#']).unwrap_or(inner.len());
    let written = inner[..end].trim();
    let lead = inner[..end].len() - inner[..end].trim_start().len();
    let next = rewrite(written, true, context)?;
    let start = span.start + open + lead;
    Some((start..start + written.len(), next))
}

/// `[text](dest "title")` and `![alt](dest)`: the destination as written,
/// found from the right of the link's source (link text may hold `](`).
fn inline_edit(source: &str, span: std::ops::Range<usize>, dest: &str, context: &Context) -> Option<(std::ops::Range<usize>, String)> {
    let text = &source[span.clone()];
    let mut search = text.len();
    while let Some(at) = text[..search].rfind("](") {
        search = at;
        let after = at + 2;
        let rest = &text[after..];
        let lead = rest.len() - rest.trim_start().len();
        let rest = &rest[lead..];
        let (raw, offset) = if let Some(inside) = rest.strip_prefix('<') {
            (&inside[..inside.find('>')?], 1)
        } else {
            let mut depth = 0i32;
            let end = rest
                .char_indices()
                .find(|&(_, c)| {
                    match c {
                        '(' => depth += 1,
                        ')' if depth == 0 => return true,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    c.is_whitespace()
                })
                .map_or(rest.len(), |(index, _)| index);
            (&rest[..end], 0)
        };
        if raw != dest && percent_decode(&unescape(raw)) != dest && unescape(raw) != dest {
            continue;
        }
        let next = destination_edit(raw, offset == 1, context)?;
        let start = span.start + after + lead + offset;
        return Some((start..start + raw.len(), next));
    }
    None
}

/// A link destination's new text, keeping its fragment, query and encoding.
fn destination_edit(raw: &str, angled: bool, context: &Context) -> Option<String> {
    if raw.starts_with('#') || has_scheme(raw) {
        return None;
    }
    let cut = raw.find(['#', '?']).unwrap_or(raw.len());
    let (path, suffix) = raw.split_at(cut);
    let encoded = path.contains('%');
    let written = percent_decode(&unescape(path));
    let next = rewrite(&written, false, context)?;
    let next = if encoded || (!angled && next.contains([' ', '(', ')', '<', '>'])) { percent_encode(&next) } else { next };
    Some(format!("{next}{suffix}"))
}

/// `[label]: dest "title"` reference definitions, outside fenced code.
fn definition_edits(source: &str, context: &Context) -> Vec<(std::ops::Range<usize>, String)> {
    let mut edits = Vec::new();
    let mut fence: Option<&str> = None;
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        let marker = ["```", "~~~"].into_iter().find(|marker| trimmed.starts_with(marker));
        match (fence, marker) {
            (None, Some(marker)) => {
                fence = Some(marker);
                continue;
            }
            (Some(open), Some(marker)) if open == marker => {
                fence = None;
                continue;
            }
            (Some(_), _) => continue,
            _ => {}
        }
        let indent = line.len() - trimmed.len();
        if indent > 3 || !trimmed.starts_with('[') {
            continue;
        }
        let Some(close) = trimmed.find("]:") else { continue };
        if trimmed[1..close].is_empty() || trimmed[1..close].contains(['[', ']']) {
            continue;
        }
        let rest = &trimmed[close + 2..];
        let lead = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let rest = &rest[lead..];
        let (raw, angled) = match rest.strip_prefix('<') {
            Some(inside) => match inside.find('>') {
                Some(end) => (&inside[..end], true),
                None => continue,
            },
            None => (&rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())], false),
        };
        if raw.is_empty() {
            continue;
        }
        if let Some(next) = destination_edit(raw, angled, context) {
            let at = start + indent + close + 2 + lead + usize::from(angled);
            edits.push((at..at + raw.len(), next));
        }
    }
    edits
}

fn has_scheme(raw: &str) -> bool {
    raw.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    })
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(|next| next.is_ascii_punctuation()) {
            out.extend(chars.next());
        } else {
            out.push(c);
        }
    }
    out
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&raw[index + 1..index + 3], 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

fn percent_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<String> {
        ["Inbox/Ideas.md", "Inbox/todo.md", "Week 2/notes.md", "assets/pic one.png", "top.md", "Inbox/assets/x.png"]
            .iter()
            .map(|path| path.to_string())
            .collect()
    }

    fn run(source: &str, note: &str, from: &str, to: &str) -> String {
        let moved = Moved { from, to };
        let after = moved.apply(note);
        relink(source, note, &after, &moved, &files()).unwrap_or_else(|| source.to_owned())
    }

    #[test]
    fn a_renamed_note_keeps_every_kind_of_link() {
        let note = "[[Ideas]] [[Ideas#Plan|the plan]] [[Inbox/Ideas]] ![[Ideas]] [a](Inbox/Ideas.md#x)\n\n[b]: <Inbox/Ideas.md>\n[c]: Inbox/Ideas.md \"t\"\n";
        assert_eq!(
            run(note, "top.md", "Inbox/Ideas.md", "Inbox/Big ideas.md"),
            "[[Big ideas]] [[Big ideas#Plan|the plan]] [[Inbox/Big ideas]] ![[Big ideas]] [a](Inbox/Big%20ideas.md#x)\n\n[b]: <Inbox/Big ideas.md>\n[c]: Inbox/Big%20ideas.md \"t\"\n"
        );
    }

    #[test]
    fn a_moved_folder_moves_paths_but_not_names() {
        let note = "[[notes]] [[Week 2/notes]] [n](<../Week 2/notes.md>)\n";
        assert_eq!(run(note, "Inbox/todo.md", "Week 2", "Archive/Week 2"), "[[notes]] [[Archive/Week 2/notes]] [n](<../Archive/Week 2/notes.md>)\n");
    }

    #[test]
    fn a_note_that_moves_rebases_its_own_relative_links() {
        let note = "![p](assets/x.png) [t](todo.md) [[Ideas]] [top](../top.md) [web](https://a.b/c.md) [h](#here)\n";
        assert_eq!(
            run(note, "Inbox/Ideas.md", "Inbox/Ideas.md", "Archive/Ideas.md"),
            "![p](../Inbox/assets/x.png) [t](../Inbox/todo.md) [[Ideas]] [top](../top.md) [web](https://a.b/c.md) [h](#here)\n"
        );
    }

    #[test]
    fn pictures_and_encoded_paths_follow() {
        let note = "![one](assets/pic%20one.png) ![two](<assets/pic one.png>)\n";
        assert_eq!(run(note, "top.md", "assets/pic one.png", "assets/cover.png"), "![one](assets/cover.png) ![two](<assets/cover.png>)\n");
    }

    #[test]
    fn code_and_unrelated_links_stay() {
        let note = "`[[Ideas]]`\n\n```\n[[Ideas]] [a](Inbox/Ideas.md)\n[d]: Inbox/Ideas.md\n```\n\n[[todo]] [missing](nowhere.md)\n";
        assert_eq!(relink(note, "top.md", "top.md", &Moved { from: "Inbox/Ideas.md", to: "Inbox/B.md" }, &files()), None);
    }

    #[test]
    fn moving_into_a_name_with_brackets_encodes() {
        // From a subfolder, `top.md` resolves from the workspace's top.
        assert_eq!(run("[a](top.md)\n", "Inbox/todo.md", "top.md", "top (old).md"), "[a](top%20%28old%29.md)\n");
        assert_eq!(run("[a](top.md)\n", "x.md", "top.md", "top (old).md"), "[a](top%20%28old%29.md)\n");
    }
}
