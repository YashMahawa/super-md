//! Obsidian-compatible export: one plain `.md` per note plus an `assets/`
//! folder, packed as a ZIP. Maths, Mermaid, callouts, wikilinks and YAML
//! frontmatter stay as Obsidian reads them; Super MD-only blocks become plain
//! Markdown (steps → collapsible callouts, diagrams and charts → SVG images
//! whose source stays in an HTML comment).
use anyhow::{bail, Result};
use pulldown_cmark::{CodeBlockKind, Event, LinkType, Tag, TagEnd};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;

/// Resolves an image reference of the note to its bytes and MIME type.
/// `None` leaves the reference as written (remote images, missing files).
pub type Resolver<'a> = dyn Fn(&str) -> Option<(String, Vec<u8>)> + 'a;

/// Files of an export, keyed by their path inside the ZIP.
#[derive(Default)]
pub struct Vault {
    pub files: BTreeMap<String, Vec<u8>>,
    by_content: HashMap<(u64, usize), String>,
}

impl Vault {
    /// Converts one note and adds it as `<name>.md`. Returns its path.
    pub fn add_note(&mut self, name: &str, markdown: &str, resolve: &Resolver<'_>) -> Result<String> {
        let stem = file_stem(name);
        let mut path = format!("{stem}.md");
        let mut copy = 2;
        while self.files.contains_key(&path) {
            path = format!("{stem} {copy}.md");
            copy += 1;
        }
        let mut context = Context { vault: self, resolve, stem: stem.clone(), figures: 0, deck_depth: 0 };
        let text = context.note(markdown)?;
        self.files.insert(path.clone(), text.into_bytes());
        Ok(path)
    }

    fn asset(&mut self, preferred: &str, mime: &str, bytes: Vec<u8>) -> String {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        let key = (hasher.finish(), bytes.len());
        if let Some(path) = self.by_content.get(&key) {
            return path.clone();
        }
        let extension = extension_for(mime).unwrap_or("bin");
        let mut base = file_stem(preferred.rsplit('/').next().unwrap_or(preferred));
        if let Some((head, tail)) = base.rsplit_once('.') {
            if tail.len() <= 5 && !head.is_empty() {
                base = head.to_string();
            }
        }
        let base = base.replace(' ', "-");
        let mut path = format!("assets/{base}.{extension}");
        let mut copy = 2;
        while self.files.contains_key(&path) {
            path = format!("assets/{base}-{copy}.{extension}");
            copy += 1;
        }
        self.files.insert(path.clone(), bytes);
        self.by_content.insert(key, path.clone());
        path
    }

    /// The vault as a ZIP (deflated, UTF-8 names).
    pub fn zip(&self) -> Result<Vec<u8>> {
        zip(&self.files)
    }
}

fn extension_for(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        _ => return None,
    })
}

/// A file name safe on every system Obsidian runs on.
fn file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '#' | '^' | '[' | ']') { '-' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if cleaned.is_empty() { "Note".into() } else { cleaned.chars().take(180).collect() }
}

struct Context<'v, 'r> {
    vault: &'v mut Vault,
    resolve: &'r Resolver<'r>,
    stem: String,
    figures: usize,
    /// Step decks entered so far, bounded by `MAX_STEP_NESTING_DEPTH`.
    deck_depth: usize,
}

impl Context<'_, '_> {
    fn note(&mut self, markdown: &str) -> Result<String> {
        let markdown = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
        if let Some(front) = crate::frontmatter::parse_frontmatter(markdown) {
            let mut out = front.raw.to_string();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&self.body(&markdown[front.end..])?);
            return Ok(out);
        }
        self.body(markdown)
    }

    fn figure(&mut self, kind: &str, svg: String, alt: &str, source: &str) -> String {
        self.figures += 1;
        let preferred = format!("{}-{kind}-{}", self.stem, self.figures);
        let path = self.vault.asset(&preferred, "image/svg+xml", svg.into_bytes());
        let image = format!("![{}]({})\n", alt_text(alt), destination(&path));
        if kind == "svg" {
            // The SVG file is its own source.
            return image;
        }
        let source = source.trim_end().replace("-->", "--&gt;");
        format!("{image}\n<!-- Reze {kind} source:\n{source}\n-->\n")
    }

    /// Converts a Markdown body (a note or a step).
    fn body(&mut self, markdown: &str) -> Result<String> {
        let markdown = callouts(markdown);
        let prepared = smd_document::Prepared::new(&markdown);
        let mut replacements: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        let mut events = prepared.events();
        while let Some((event, range)) = events.next() {
            match event {
                Event::Start(Tag::Image { link_type, dest_url, .. }) => {
                    let target = dest_url.to_string();
                    for (event, _) in events.by_ref() {
                        if matches!(event, Event::End(TagEnd::Image)) {
                            break;
                        }
                    }
                    let lookup = percent_encoding::percent_decode_str(&target).decode_utf8_lossy().to_string();
                    let resolved = (self.resolve)(&target).or_else(|| (lookup != target).then(|| (self.resolve)(&lookup)).flatten());
                    let Some((mime, bytes)) = resolved else { continue };
                    let path = self.vault.asset(&lookup, &mime, bytes);
                    let original = &markdown[range.clone()];
                    let text = if matches!(link_type, LinkType::WikiLink { .. }) {
                        // ![[image.png|300]] keeps its size.
                        let size = original.trim_start_matches("![[").trim_end_matches("]]").split_once('|').map(|(_, size)| size.to_string());
                        match size {
                            Some(size) => format!("![[{path}|{size}]]"),
                            None => format!("![[{path}]]"),
                        }
                    } else {
                        replace_destination(original, &target, &destination(&path))
                    };
                    replacements.push((range, text));
                }
                Event::Start(Tag::Link { link_type, dest_url, .. }) => {
                    let target = dest_url.to_string();
                    if let Some(renamed) = note_link(&target, matches!(link_type, LinkType::WikiLink { .. })) {
                        let original = &markdown[range.clone()];
                        // Only the destination changes; the link text stays.
                        if let Some(at) = original.find(&target) {
                            let end = (range.start + at)..(range.start + at + target.len());
                            replacements.push((end, renamed));
                        }
                    }
                }
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                    let language = info.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
                    let mut code = String::new();
                    for (event, _) in events.by_ref() {
                        match event {
                            Event::End(TagEnd::CodeBlock) => break,
                            Event::Text(text) => code.push_str(&text),
                            _ => {}
                        }
                    }
                    if let Some(text) = self.fence(&language, &code)? {
                        replacements.push((range, text));
                    }
                }
                _ => {}
            }
        }
        drop(events);
        drop(prepared);
        replacements.sort_by_key(|(range, _)| range.start);
        let mut out = String::with_capacity(markdown.len());
        let mut last = 0;
        for (range, text) in replacements {
            if range.start < last {
                continue;
            }
            out.push_str(&markdown[last..range.start]);
            out.push_str(&text);
            last = range.end;
        }
        out.push_str(&markdown[last..]);
        Ok(out)
    }

    /// A Super MD fence as Obsidian Markdown, or `None` to keep it.
    fn fence(&mut self, language: &str, code: &str) -> Result<Option<String>> {
        Ok(Some(match language {
            // Decks nested past the limit stay as their source fence.
            "smd-steps" | "smd-step-grid" if self.deck_depth >= smd_document::MAX_STEP_NESTING_DEPTH => return Ok(None),
            "smd-steps" | "smd-step-grid" => match smd_document::parse_steps(code) {
                Some(deck) => {
                    self.deck_depth += 1;
                    let out = self.steps(&deck);
                    self.deck_depth -= 1;
                    out?
                }
                None => format!("```json\n{}\n```\n", code.trim_end()),
            },
            "smd-tree" | "smd-diagram" | "svg" => match crate::diagram::render_vector_block(language, code) {
                Ok(svg) => {
                    let alt = serde_json::from_str::<serde_json::Value>(code)
                        .ok()
                        .and_then(|value| value.get("title").and_then(|t| t.as_str()).map(str::to_string))
                        .unwrap_or_else(|| "Diagram".into());
                    let kind = language.trim_start_matches("smd-");
                    self.figure(kind, svg, &alt, code)
                }
                Err(_) if language == "svg" => return Ok(None),
                Err(_) => format!("```json\n{}\n```\n", code.trim_end()),
            },
            "smd-chart" => match crate::chart::render_svg(code).and_then(|svg| crate::diagram::validate_svg(&svg)) {
                Ok(svg) => {
                    let alt = serde_json::from_str::<serde_json::Value>(code)
                        .ok()
                        .and_then(|value| value.get("title").and_then(|t| t.as_str()).map(str::to_string))
                        .unwrap_or_else(|| "Chart".into());
                    self.figure("chart", svg, &alt, code)
                }
                Err(_) => format!("```json\n{}\n```\n", code.trim_end()),
            },
            _ => return Ok(None),
        }))
    }

    /// A step deck as a title, its introduction and one collapsible
    /// `[!example]-` callout per step.
    fn steps(&mut self, deck: &smd_document::StepDeck) -> Result<String> {
        let mut out = String::new();
        if !deck.title.is_empty() {
            out.push_str(&format!("**{}**\n\n", deck.title.trim()));
        }
        if !deck.intro.trim().is_empty() {
            out.push_str(self.body(&deck.intro)?.trim_end());
            out.push_str("\n\n");
        }
        let count = deck.steps.len();
        for (index, step) in deck.steps.iter().enumerate() {
            let label = deck.label(index).replace('\n', " ");
            out.push_str(&format!("> [!example]- Step {} of {count}: {}\n", index + 1, label.trim()));
            let body = self.body(&step.body)?;
            for line in body.trim_end().lines() {
                if line.is_empty() {
                    out.push_str(">\n");
                } else {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
            out.push('\n');
        }
        Ok(out)
    }
}

/// The note-link destination with `.smd` renamed to `.md` (or dropped, for
/// wikilinks, which Obsidian resolves by name). `None` keeps the link.
fn note_link(target: &str, wiki: bool) -> Option<String> {
    if target.contains("://") || target.starts_with("mailto:") {
        return None;
    }
    let (path, anchor) = match target.find('#') {
        Some(at) => (&target[..at], &target[at..]),
        None => (target, ""),
    };
    let lower = path.to_ascii_lowercase();
    let stem = lower.strip_suffix(".smd").or_else(|| lower.strip_suffix(".fmd")).map(|_| &path[..path.len() - 4])?;
    Some(if wiki { format!("{stem}{anchor}") } else { format!("{stem}.md{anchor}") })
}

fn alt_text(alt: &str) -> String {
    alt.replace(['[', ']', '\n'], " ").trim().to_string()
}

/// A link destination Obsidian and CommonMark both read.
fn destination(path: &str) -> String {
    path.replace('%', "%25").replace(' ', "%20").replace('(', "%28").replace(')', "%29")
}

/// The image Markdown with its destination swapped (inline or reference
/// style: a reference keeps its label and is rewritten at its definition).
fn replace_destination(original: &str, target: &str, replacement: &str) -> String {
    for candidate in [format!("(<{target}>"), format!("({target}")] {
        if let Some(at) = original.find(&candidate) {
            let mut out = original.to_string();
            out.replace_range(at..at + candidate.len(), &format!("({replacement}"));
            return out;
        }
    }
    // Reference style: rewrite to inline, keeping the alt text.
    let alt = original.strip_prefix("![").and_then(|rest| rest.split_once(']')).map(|(alt, _)| alt).unwrap_or("");
    format!("![{alt}]({replacement})")
}

/// `:::callout kind "title"` blocks as Obsidian callouts, outside code.
fn callouts(input: &str) -> String {
    if !input.contains(":::callout") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    let mut fence: Option<(char, usize)> = None;
    for line in input.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        let body = content.trim_start_matches(' ');
        let marker = body.chars().next().filter(|c| matches!(c, '`' | '~'));
        let mut fence_line = false;
        if let Some(ch) = marker {
            let count = body.chars().take_while(|c| *c == ch).count();
            if count >= 3 && content.len() - body.len() <= 3 {
                match fence {
                    Some((open, length)) if open == ch && count >= length && body[count..].trim().is_empty() => {
                        fence = None;
                        fence_line = true;
                    }
                    None if !(ch == '`' && body[count..].contains('`')) => {
                        fence = Some((ch, count));
                        fence_line = true;
                    }
                    _ => {}
                }
            }
        }
        let quote = "> ".repeat(depth);
        if fence.is_none() && !fence_line {
            if let Some(spec) = content.strip_prefix(":::callout").filter(|s| s.starts_with(char::is_whitespace)) {
                let spec = spec.trim();
                let (kind, title) = spec.split_once(char::is_whitespace).unwrap_or((spec, ""));
                if !kind.is_empty() && kind.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
                    depth += 1;
                    let title = title.trim().trim_matches(['"', '\'']);
                    out.push_str(&format!("{quote}> [!{kind}]{}{title}\n", if title.is_empty() { "" } else { " " }));
                    continue;
                }
            }
            if depth > 0 && content.trim() == ":::" {
                depth -= 1;
                out.push_str("> ".repeat(depth).trim_end());
                out.push('\n');
                continue;
            }
        }
        if depth > 0 && content.is_empty() {
            out.push_str(quote.trim_end());
            out.push('\n');
        } else {
            out.push_str(&quote);
            out.push_str(line);
        }
    }
    out
}

/// A minimal ZIP writer: deflated entries with UTF-8 names.
fn zip(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    if files.len() > 60_000 {
        bail!("Too many files for one export");
    }
    for (name, bytes) in files {
        let mut crc = flate2::Crc::new();
        crc.update(bytes);
        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
        encoder.write_all(bytes)?;
        let compressed = encoder.finish()?;
        let (method, data): (u16, &[u8]) = if compressed.len() < bytes.len() { (8, &compressed) } else { (0, bytes) };
        if out.len() > u32::MAX as usize - data.len() - 1024 {
            bail!("The export is too large for a ZIP file");
        }
        let offset = out.len() as u32;
        let header = |signature: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&signature.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            h.extend_from_slice(&20u16.to_le_bytes());
            h.extend_from_slice(&0x0800u16.to_le_bytes());
            h.extend_from_slice(&method.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&0x21u16.to_le_bytes());
            h.extend_from_slice(&crc.sum().to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central {
                h.extend_from_slice(&[0; 6]);
                h.extend_from_slice(&0u32.to_le_bytes());
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(header(0x04034b50, false));
        out.extend_from_slice(data);
        central.extend(header(0x02014b50, true));
    }
    let start = out.len() as u32;
    let size = central.len() as u32;
    out.extend(central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A note whose step decks nest `depth` levels deep, each fence one
    /// backtick longer than the deck inside it.
    fn nested_decks(depth: usize) -> String {
        let mut inner = String::from("## Leaf\n\nDone ![leaf](leaf.svg)\n");
        for level in 0..depth {
            let fence = "`".repeat(level + 3);
            inner = format!("## Step {level}\n\nText\n\n{fence}smd-steps\n{inner}{fence}\n");
        }
        let fence = "`".repeat(depth + 3);
        format!("Intro\n\n{fence}smd-steps\n{inner}{fence}\n")
    }

    fn small_stack<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new().stack_size(512 * 1024).spawn(run).unwrap().join().expect("must not overflow the stack")
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

    fn resolver(target: &str) -> Option<(String, Vec<u8>)> {
        match target {
            "pics/a b.png" | "a.png" => Some(("image/png".into(), PNG.to_vec())),
            "anim.gif" => Some(("image/gif".into(), b"GIF89a".to_vec())),
            _ => None,
        }
    }

    fn export(markdown: &str) -> (String, Vault) {
        let mut vault = Vault::default();
        let path = vault.add_note("Lesson: one", markdown, &resolver).unwrap();
        (String::from_utf8(vault.files[&path].clone()).unwrap(), vault)
    }

    #[test]
    fn keeps_obsidian_syntax_and_relinks_images() {
        let (text, vault) = export("---\ntags: [ml]\n---\n# T\n\n![A](<pics/a b.png>) and ![[a.png|200]] and ![web](https://x.org/i.png)\n\n$$x^2$$ and $y$, [[Other.smd#Part|other]], [n](Other.smd#h), [w](https://x.org/a.smd)\n\n```mermaid\nA-->B\n```\n\n:::callout tip \"Remember\"\nBody\n\nMore\n:::\n");
        assert!(text.starts_with("---\ntags: [ml]\n---\n"));
        assert!(text.contains("![A](assets/a-b.png)"), "{text}");
        assert!(text.contains("![[assets/a-b.png|200]]"), "{text}");
        assert!(text.contains("https://x.org/i.png"));
        assert!(text.contains("$$x^2$$") && text.contains("$y$"));
        assert!(text.contains("[[Other#Part|other]]") && text.contains("](Other.md#h)") && text.contains("https://x.org/a.smd"));
        assert!(text.contains("```mermaid\nA-->B\n```"));
        assert!(text.contains("> [!tip] Remember\n> Body\n>\n> More\n"), "{text}");
        assert!(!text.contains(":::"));
        assert_eq!(vault.files.keys().filter(|k| k.starts_with("assets/")).count(), 1);
    }

    #[test]
    fn steps_become_collapsible_callouts_and_diagrams_svg_with_source() {
        let (text, vault) = export("Intro\n\n````smd-steps\n# Heap\n\nWhy.\n\n## Before\n\n![g](anim.gif)\n\n$$a$$\n\n## After\n\n```smd-tree\n{\"title\":\"T\",\"values\":[\"1\",\"2\"]}\n```\n````\n\n```smd-chart\n{\"title\":\"C\",\"series\":[{\"expression\":\"x\"}]}\n```\n");
        assert!(text.contains("**Heap**\n\nWhy.\n\n> [!example]- Step 1 of 2: Before\n> ![g](assets/anim.gif)\n>\n> $$a$$\n\n> [!example]- Step 2 of 2: After\n> ![T](assets/Lesson--one-tree-1.svg)"), "{text}");
        assert!(text.contains("<!-- Reze tree source:"));
        assert!(text.contains("![C](assets/Lesson--one-chart-2.svg)"), "{text}");
        assert!(!text.contains("```smd-"));
        assert!(vault.files.contains_key("assets/anim.gif"));
        assert!(vault.files.keys().any(|k| k.ends_with("-chart-2.svg")));
        let zip = vault.zip().unwrap();
        assert!(zip.starts_with(b"PK\x03\x04"));
        // Every entry reads back through the central directory.
        let end = zip.len() - 22;
        assert_eq!(&zip[end..end + 4], b"PK\x05\x06");
        let count = u16::from_le_bytes([zip[end + 10], zip[end + 11]]) as usize;
        let mut at = u32::from_le_bytes(zip[end + 16..end + 20].try_into().unwrap()) as usize;
        assert_eq!(count, vault.files.len());
        for (name, bytes) in &vault.files {
            assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
            let field = |o: usize| u32::from_le_bytes(zip[at + o..at + o + 4].try_into().unwrap()) as usize;
            let short = |o: usize| u16::from_le_bytes([zip[at + o], zip[at + o + 1]]) as usize;
            let (method, size, length, offset) = (short(10), field(20), short(28), field(42));
            assert_eq!(&zip[at + 46..at + 46 + length], name.as_bytes());
            let local = offset + 30 + u16::from_le_bytes([zip[offset + 26], zip[offset + 27]]) as usize;
            let data = &zip[local..local + size];
            let read = if method == 8 {
                let mut out = Vec::new();
                std::io::Read::read_to_end(&mut flate2::read::DeflateDecoder::new(data), &mut out).unwrap();
                out
            } else {
                data.to_vec()
            };
            assert_eq!(&read, bytes, "{name}");
            at += 46 + length;
        }
    }

    #[test]
    fn deeply_nested_decks_export_without_overflowing() {
        let deep = nested_decks(300);
        let text = small_stack(move || export(&deep).0);
        // Decks past the limit stay as their source fence.
        assert!(text.contains("smd-steps"), "{}", &text[..text.len().min(400)]);
        let shallow = nested_decks(2);
        let text = small_stack(move || export(&shallow).0);
        assert!(!text.contains("smd-steps") && text.contains("[!example]-"), "{text}");
    }
}
