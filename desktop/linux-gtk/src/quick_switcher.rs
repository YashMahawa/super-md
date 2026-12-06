//! Quick switcher (Ctrl+P): jump to any note by name, as the Qt edition's.
//! Candidates are the open tabs, recent notes and every note under the
//! workspace folder; ranking follows Qt's `rank_quick_switcher_items`
//! (exact name, prefix, word start, substring, folder, then fuzzy letters).

use crate::chrome;
use crate::i18n::tr;
use gtk::prelude::*;
use gtk::{gio, glib, pango};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MAX_RESULTS: usize = 100;
const MAX_WALK: usize = 20_000;

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub path: PathBuf,
    pub name: String,
    /// Folder shown beside the name: relative to the workspace, else `~/…`.
    pub parent: String,
    pub open: bool,
    pub active: bool,
    pub recent: Option<usize>,
    pub depth: usize,
    /// A command row (type `>`): the detailed action it activates.
    pub action: Option<String>,
    /// The command's shortcut, shown where a note shows its folder.
    pub hint: String,
}

impl Candidate {
    pub(super) fn new(path: PathBuf, root: Option<&Path>) -> Self {
        let name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let folder = path.parent().unwrap_or(Path::new(""));
        let (parent, depth) = match root.and_then(|root| folder.strip_prefix(root).ok()) {
            Some(relative) => (relative.to_string_lossy().into_owned(), relative.components().count()),
            None => {
                let home = glib::home_dir();
                let shown = match folder.strip_prefix(&home) {
                    Ok(inside) => format!("~/{}", inside.display()),
                    Err(_) => folder.display().to_string(),
                };
                (shown.trim_end_matches('/').to_owned(), 64)
            }
        };
        Self { path, name, parent, open: false, active: false, recent: None, depth, action: None, hint: String::new() }
    }

    /// A command for the `>` list: an existing action under its menu label.
    pub(super) fn command(label: &str, action: &str, hint: String) -> Self {
        Self {
            path: PathBuf::new(),
            name: label.to_owned(),
            parent: String::new(),
            open: false,
            active: false,
            recent: None,
            depth: 0,
            action: Some(action.to_owned()),
            hint,
        }
    }

    fn stem(&self) -> &str {
        self.name.rsplit_once('.').map_or(self.name.as_str(), |(stem, _)| stem)
    }
}

fn boundary(text: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let (previous, current) = (text[index - 1], text[index]);
    " /\\-_.".contains(previous) || !previous.is_alphanumeric() || (previous.is_lowercase() && current.is_uppercase())
}

/// Fuzzy letters in order: Qt's `_subsequence_score`, plus the positions.
fn subsequence(needle: &[char], raw: &[char], folded: &[char]) -> Option<(i64, Vec<usize>)> {
    if needle.is_empty() {
        return Some((0, Vec::new()));
    }
    if needle.len() > folded.len() {
        return None;
    }
    let mut positions = Vec::with_capacity(needle.len());
    let mut cursor = 0;
    for &letter in needle {
        let at = folded[cursor..].iter().position(|&c| c == letter)? + cursor;
        positions.push(at);
        cursor = at + 1;
    }
    let mut score = 120i64;
    for (index, &at) in positions.iter().enumerate() {
        if index > 0 && at == positions[index - 1] + 1 {
            score += 24;
        }
        if at < raw.len() && boundary(raw, at) {
            score += 18;
        }
    }
    let span = (positions[positions.len() - 1] - positions[0] + 1) as i64;
    score -= (span - needle.len() as i64).max(0) * 3;
    score -= positions[0] as i64 * 2;
    Some((score, positions))
}

fn fold(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

/// One query word's score and the name letters it matched.
fn score_token(token: &str, item: &Candidate) -> Option<(i64, Vec<usize>)> {
    let token_chars: Vec<char> = token.chars().collect();
    let name_raw: Vec<char> = item.name.chars().collect();
    let name = fold(&item.name);
    let name_text: String = name.iter().collect();
    let stem = item.stem().to_lowercase();
    let parent = item.parent.to_lowercase();
    let combined_raw = if item.parent.is_empty() { item.name.clone() } else { format!("{}/{}", item.parent, item.name) };
    let combined = combined_raw.to_lowercase();
    let range = |start: usize| (start..start + token_chars.len()).collect::<Vec<_>>();
    let char_index = |text: &str, byte: usize| text[..byte].chars().count();
    if token.contains('/') {
        if combined == token || combined.ends_with(&format!("/{token}")) {
            return Some((950, Vec::new()));
        }
        if let Some(byte) = combined.find(token) {
            let bonus = if byte == 0 || combined.as_bytes()[byte - 1] == b'/' { 80 } else { 0 };
            return Some((760 + bonus - (char_index(&combined, byte) as i64).min(60), Vec::new()));
        }
        let raw: Vec<char> = combined_raw.chars().collect();
        return subsequence(&token_chars, &raw, &fold(&combined_raw)).map(|(score, _)| (320 + score, Vec::new()));
    }
    if name_text == token {
        return Some((1050, range(0)));
    }
    if stem == token {
        return Some((1020, range(0)));
    }
    if name_text.starts_with(token) {
        return Some((900 - ((name.len() - token_chars.len()) as i64).min(40), range(0)));
    }
    if let Some(byte) = name_text.find(token) {
        let at = char_index(&name_text, byte);
        let score = if at < name_raw.len() && boundary(&name_raw, at) { 830 - (at as i64).min(40) } else { 740 - (at as i64).min(50) };
        return Some((score, range(at)));
    }
    if !parent.is_empty() {
        if parent == token || parent.ends_with(&format!("/{token}")) {
            return Some((660, Vec::new()));
        }
        if let Some(byte) = parent.find(token) {
            let start = byte == 0 || " /_-.".contains(parent[..byte].chars().last().unwrap_or(' '));
            let at = char_index(&parent, byte) as i64;
            return Some((if start { 620 } else { 560 } - at.min(40), Vec::new()));
        }
    }
    if let Some((score, positions)) = subsequence(&token_chars, &name_raw, &name) {
        return Some((400 + score, positions));
    }
    let raw: Vec<char> = combined_raw.chars().collect();
    subsequence(&token_chars, &raw, &fold(&combined_raw)).map(|(score, _)| (240 + score, Vec::new()))
}

/// Ranked candidate indices with the matched letters of each name.
pub(super) fn rank(items: &[Candidate], query: &str) -> Vec<(usize, Vec<usize>)> {
    // `>` lists commands, as in other editors' palettes; otherwise notes.
    let (commands, query) = match query.trim_start().strip_prefix('>') {
        Some(rest) => (true, rest),
        None => (false, query),
    };
    let cleaned = query.replace('\\', "/");
    let cleaned = cleaned.trim();
    if commands {
        let listed = (0..items.len()).filter(|&i| items[i].action.is_some());
        if cleaned.is_empty() {
            return listed.map(|i| (i, Vec::new())).collect();
        }
        let mut scored: Vec<_> = listed
            .filter_map(|i| match_name(&items[i].name, cleaned).map(|(score, letters)| (-score, i, letters)))
            .collect();
        scored.sort_by_key(|(score, i, _)| (*score, *i));
        return scored.into_iter().take(MAX_RESULTS).map(|(_, i, letters)| (i, letters)).collect();
    }
    if cleaned.is_empty() {
        let mut order: Vec<usize> = (0..items.len()).filter(|&i| items[i].action.is_none()).collect();
        order.sort_by_key(|&i| {
            let item = &items[i];
            (
                if item.open { 0 } else if item.recent.is_some() { 1 } else { 2 },
                item.recent.unwrap_or(usize::MAX),
                item.depth,
                item.name.to_lowercase(),
            )
        });
        return order.into_iter().take(MAX_RESULTS).map(|i| (i, Vec::new())).collect();
    }
    let tokens: Vec<String> = cleaned.split_whitespace().map(str::to_lowercase).collect();
    let whole = cleaned.to_lowercase();
    let mut scored = Vec::new();
    'items: for (index, item) in items.iter().enumerate() {
        if item.action.is_some() {
            continue;
        }
        let mut total = 0;
        let mut letters = Vec::new();
        for token in &tokens {
            let Some((score, positions)) = score_token(token, item) else { continue 'items };
            total += score;
            letters.extend(positions);
        }
        if tokens.len() > 1 {
            let name = item.name.to_lowercase();
            let stem = item.stem().to_lowercase();
            total += if name == whole || stem == whole {
                400
            } else if name.starts_with(&whole) {
                250
            } else if name.contains(&whole) {
                160
            } else {
                0
            };
        }
        total += if item.open { 20 } else if item.recent.is_some() { 12 } else { 0 };
        letters.sort_unstable();
        letters.dedup();
        scored.push(((-total, item.name.chars().count(), item.depth, item.name.to_lowercase()), index, letters));
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0));
    scored.into_iter().take(MAX_RESULTS).map(|(_, index, letters)| (index, letters)).collect()
}

/// Every note under `root`, skipping hidden and build folders.
pub(super) fn walk(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut seen = 0;
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_WALK {
                return found;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || matches!(name.as_ref(), "node_modules" | "target" | "__pycache__") {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && crate::workspace::is_note_path(&path) {
                found.push(path);
            }
        }
    }
    found
}

/// Fuzzy match of every query word against one name, for the folder
/// filter: the score and the matched letters, or None.
pub(super) fn match_name(name: &str, query: &str) -> Option<(i64, Vec<usize>)> {
    let raw: Vec<char> = name.chars().collect();
    let folded = fold(name);
    let mut total = 0;
    let mut letters = Vec::new();
    for token in query.split_whitespace() {
        let needle = fold(token);
        let (score, positions) = subsequence(&needle, &raw, &folded)?;
        total += score;
        letters.extend(positions);
    }
    Some((total, letters))
}

/// `name` as Pango markup with `letters` bold and underlined.
pub(super) fn marked(name: &str, letters: &[usize]) -> String {
    let mut out = String::new();
    for (index, letter) in name.chars().enumerate() {
        let escaped = glib::markup_escape_text(&letter.to_string());
        if letters.contains(&index) {
            out.push_str(&format!("<b><span underline=\"single\">{escaped}</span></b>"));
        } else {
            out.push_str(&escaped);
        }
    }
    out
}

fn row_markup(item: &Candidate, letters: &[usize]) -> String {
    let mut name = String::new();
    for (index, letter) in item.name.chars().enumerate() {
        let escaped = glib::markup_escape_text(&letter.to_string());
        if letters.contains(&index) {
            name.push_str(&format!("<b><span underline=\"single\">{escaped}</span></b>"));
        } else {
            name.push_str(&escaped);
        }
    }
    name
}

pub(super) fn present(
    root: &gtk::Overlay,
    workspace: Option<PathBuf>,
    mut known: Vec<Candidate>,
    commands: Vec<Candidate>,
    open: impl Fn(gio::File) + 'static,
) {
    if chrome::modal_open(root) {
        return;
    }
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 10);
    panel.add_css_class("workspace-search");
    panel.add_css_class("quick-switcher");
    let entry = gtk::SearchEntry::builder()
        .placeholder_text(tr("Go to note… (> for commands)"))
        .hexpand(true)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(tr("Note name"))]);
    panel.append(&entry);
    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    status.add_css_class("workspace-search-status");
    panel.append(&status);

    let list = gtk::StringList::new(&[]);
    let selection = gtk::SingleSelection::new(Some(list.clone()));
    let items = Rc::new(RefCell::new(Vec::<Candidate>::new()));
    let shown = Rc::new(RefCell::new(Vec::<usize>::new()));
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.add_css_class("switcher-row");
        let icon = gtk::Image::from_icon_name("smd-file-symbolic");
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_hexpand(true);
        let name = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::End).build();
        name.add_css_class("switcher-name");
        let folder = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::Start).build();
        folder.add_css_class("switcher-folder");
        text.append(&name);
        text.append(&folder);
        let badge = gtk::Label::new(None);
        badge.add_css_class("switcher-badge");
        row.append(&icon);
        row.append(&text);
        row.append(&badge);
        item.set_child(Some(&row));
    });
    let source = items.clone();
    factory.connect_bind(move |_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let (Some(row), Some(data)) = (item.child(), item.item().and_downcast::<gtk::StringObject>()) else { return };
        // Each row's string is "index letters…".
        let text = data.string();
        let mut parts = text.split(' ');
        let Some(candidate) = parts.next().and_then(|i| i.parse::<usize>().ok()).and_then(|i| source.borrow().get(i).cloned())
        else {
            return;
        };
        let letters: Vec<usize> = parts.filter_map(|p| p.parse().ok()).collect();
        let icon = row.first_child().and_downcast::<gtk::Image>().unwrap();
        let column = icon.next_sibling().unwrap();
        let name = column.first_child().and_downcast::<gtk::Label>().unwrap();
        let folder = name.next_sibling().and_downcast::<gtk::Label>().unwrap();
        let badge = row.last_child().and_downcast::<gtk::Label>().unwrap();
        name.set_markup(&row_markup(&candidate, &letters));
        icon.set_icon_name(Some(if candidate.action.is_some() { "smd-keyboard-symbolic" } else { "smd-file-symbolic" }));
        if candidate.action.is_some() {
            folder.set_text(&candidate.hint);
            folder.set_visible(!candidate.hint.is_empty());
            badge.set_visible(false);
            crate::glass::tip(&row, &candidate.name);
            return;
        }
        folder.set_visible(true);
        folder.set_text(if candidate.parent.is_empty() { tr("Workspace folder") } else { &candidate.parent });
        badge.set_text(if candidate.active {
            tr("Current")
        } else if candidate.open {
            tr("Open")
        } else if candidate.recent.is_some() {
            tr("Recent")
        } else {
            ""
        });
        badge.set_visible(!badge.text().is_empty());
        crate::glass::tip(&row, &candidate.path.display().to_string());
    });
    let view = gtk::ListView::new(Some(selection.clone()), Some(factory));
    view.set_single_click_activate(true);
    view.add_css_class("workspace-search-results");
    panel.append(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(380.min((root.height() / 2).max(160)))
            .child(&view)
            .build(),
    );
    let hint = gtk::Label::builder()
        .label(tr("↑↓ choose · Enter opens · Ctrl+Shift+F searches inside notes"))
        .xalign(0.0)
        .build();
    hint.add_css_class("switcher-hint");
    panel.append(&hint);

    let close = chrome::dialog(root, tr("Quick switcher"), &panel, chrome::DialogSize::Centered(640), || {});
    let refresh = {
        let (items, shown, list, status, selection) = (items.clone(), shown.clone(), list.clone(), status.clone(), selection.clone());
        Rc::new(move |query: &str| {
            let ranked = rank(&items.borrow(), query);
            shown.replace(ranked.iter().map(|(index, _)| *index).collect());
            let rows: Vec<String> = ranked
                .iter()
                .map(|(index, letters)| {
                    std::iter::once(index.to_string()).chain(letters.iter().map(usize::to_string)).collect::<Vec<_>>().join(" ")
                })
                .collect();
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            list.splice(0, list.n_items(), &rows);
            if !rows.is_empty() {
                selection.set_selected(0);
            }
            let total = items.borrow().iter().filter(|item| item.action.is_none()).count();
            if query.trim_start().starts_with('>') {
                status.set_text(&match rows.len() {
                    0 => tr("No command matches.").to_owned(),
                    count => trf!("{count} commands", count = count),
                });
                return;
            }
            status.set_text(&match (query.trim().is_empty(), rows.len()) {
                (true, _) => trf!("{total} notes · open and recent first", total = total),
                (false, 0) => tr("No note name matches. Ctrl+Shift+F searches inside notes.").to_owned(),
                (false, 1) => tr("1 note").to_owned(),
                (false, count) if count >= MAX_RESULTS => trf!("Best {count} of many", count = MAX_RESULTS),
                (false, count) => trf!("{count} notes", count = count),
            });
        })
    };
    // Open tabs and recent notes show at once; the folder walk joins them.
    known.sort_by_key(|item| !item.open);
    let mut unique: Vec<Candidate> = Vec::new();
    for item in known {
        match unique.iter_mut().find(|other| other.path == item.path) {
            Some(other) => {
                other.open |= item.open;
                other.active |= item.active;
                other.recent = other.recent.or(item.recent);
            }
            None => unique.push(item),
        }
    }
    unique.extend(commands);
    items.replace(unique);
    refresh("");
    if let Some(folder) = workspace {
        let (items, refresh, field) = (items.clone(), refresh.clone(), entry.downgrade());
        glib::spawn_future_local(async move {
            let walked = gio::spawn_blocking({
                let folder = folder.clone();
                move || walk(&folder)
            })
            .await
            .unwrap_or_default();
            {
                let mut items = items.borrow_mut();
                for path in walked {
                    if !items.iter().any(|item| item.action.is_none() && item.path == path) {
                        items.push(Candidate::new(path, Some(&folder)));
                    }
                }
            }
            if let Some(field) = field.upgrade() {
                refresh(field.text().as_str());
            }
        });
    }
    let activate = {
        let (items, shown, close) = (items.clone(), shown.clone(), close.clone());
        let open = Rc::new(open);
        let anchor = root.downgrade();
        move |position: u32| {
            let Some(item) = shown.borrow().get(position as usize).and_then(|&index| items.borrow().get(index).cloned()) else {
                return;
            };
            close();
            if let Some(action) = item.action {
                // After the switcher has closed, so the action sees no modal.
                let anchor = anchor.clone();
                glib::idle_add_local_once(move || {
                    let Some(root) = anchor.upgrade() else { return };
                    if let Ok((name, target)) = gio::Action::parse_detailed_name(&action) {
                        let _ = root.activate_action(&name, target.as_ref());
                    }
                });
                return;
            }
            open(gio::File::for_path(item.path));
        }
    };
    let chosen = activate.clone();
    view.connect_activate(move |_, position| chosen(position));
    let picked = selection.clone();
    entry.connect_activate(move |_| {
        if picked.selected() != gtk::INVALID_LIST_POSITION {
            activate(picked.selected());
        }
    });
    entry.connect_search_changed(move |field| refresh(field.text().as_str()));
    // Arrow keys move through results while typing.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (moving, list_view) = (selection.clone(), view.downgrade());
    keys.connect_key_pressed(move |_, key, _, _| {
        let count = moving.n_items();
        if count == 0 {
            return glib::Propagation::Proceed;
        }
        let current = moving.selected().min(count - 1);
        let next = match key {
            gtk::gdk::Key::Down => (current + 1).min(count - 1),
            gtk::gdk::Key::Up => current.saturating_sub(1),
            gtk::gdk::Key::Page_Down => (current + 8).min(count - 1),
            gtk::gdk::Key::Page_Up => current.saturating_sub(8),
            _ => return glib::Propagation::Proceed,
        };
        moving.set_selected(next);
        if let Some(view) = list_view.upgrade() {
            view.scroll_to(next, gtk::ListScrollFlags::NONE, None);
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
    entry.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> Candidate {
        Candidate::new(PathBuf::from(path), Some(Path::new("/w")))
    }

    #[test]
    fn ranks_like_qt_and_marks_matched_letters() {
        let items = vec![
            item("/w/Sem 3/IML/IML Revision (L17-34).smd"),
            item("/w/ECE/ECE.md"),
            item("/w/Downloads/DC.md"),
            item("/w/notes/Machine learning.md"),
        ];
        let names = |query: &str| rank(&items, query).into_iter().map(|(i, _)| items[i].name.clone()).collect::<Vec<_>>();
        assert_eq!(names("ece")[0], "ECE.md");
        assert_eq!(names("iml rev")[0], "IML Revision (L17-34).smd");
        // Fuzzy letters in order, word starts preferred.
        assert_eq!(names("mlrn")[0], "Machine learning.md");
        // Folder words find notes too.
        assert_eq!(names("downloads")[0], "DC.md");
        assert!(names("zzz").is_empty());
        let (_, letters) = &rank(&items, "dc")[0];
        assert_eq!(letters, &vec![0, 1]);
    }

    #[test]
    fn a_leading_angle_bracket_lists_commands_only() {
        let mut items = vec![item("/w/Export notes.md")];
        items.push(Candidate::command("Export PDF…", "note.export-pdf", String::new()));
        items.push(Candidate::command("Review LaTeX repairs", "note.latex-repair", String::new()));
        let names = |query: &str| rank(&items, query).into_iter().map(|(i, _)| items[i].name.clone()).collect::<Vec<_>>();
        assert_eq!(names("export"), vec!["Export notes.md"]);
        assert_eq!(names(">"), vec!["Export PDF…", "Review LaTeX repairs"]);
        assert_eq!(names("> latex"), vec!["Review LaTeX repairs"]);
        assert_eq!(names(">pdf"), vec!["Export PDF…"]);
        assert_eq!(names(""), vec!["Export notes.md"]);
    }

    #[test]
    fn empty_query_puts_open_then_recent_first() {
        let mut items = vec![item("/w/a.md"), item("/w/b.md"), item("/w/c.md")];
        items[2].open = true;
        items[1].recent = Some(0);
        let order: Vec<_> = rank(&items, "").into_iter().map(|(i, _)| i).collect();
        assert_eq!(order, vec![2, 1, 0]);
    }
}
