use crate::{chrome, workspace};
use crate::i18n::tr;
use gtk::{gio, glib, pango, prelude::*};
use regex::Regex;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fs,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

const MAX_RESULTS: usize = 500;
const MAX_PER_NOTE: usize = 50;
const MAX_ENTRIES: usize = 10_000;
type Snapshots = Vec<(PathBuf, String)>;

#[derive(Clone)]
struct Hit {
    path: PathBuf,
    line: usize,
    span: Range<i32>,
    before: String,
    matched: String,
    after: String,
}

struct Query {
    text: String,
    case_sensitive: bool,
    diagrams: bool,
    generation: u64,
}

#[derive(Default)]
struct Results {
    hits: Vec<Hit>,
    skipped: usize,
    limited: bool,
}

struct Search {
    root: Option<PathBuf>,
    snapshots: Arc<Snapshots>,
    generation: Arc<AtomicU64>,
    running: Cell<bool>,
    queued: RefCell<Option<Query>>,
    results: RefCell<Vec<Hit>>,
    list: glib::WeakRef<gtk::StringList>,
    status: glib::WeakRef<gtk::Label>,
}

pub(super) fn present(
    root: &gtk::Overlay,
    location: Option<workspace::Location>,
    snapshots: Snapshots,
    open_match: impl Fn(gio::File, Option<workspace::Location>, Range<i32>, &str) + 'static,
) {
    if chrome::modal_open(root) {
        return;
    }
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 10);
    panel.add_css_class("workspace-search");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let entry = gtk::SearchEntry::builder()
        .placeholder_text(tr("Find text in notes"))
        .hexpand(true)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(tr("Find text in notes"))]);
    row.append(&entry);
    let case = gtk::ToggleButton::with_label(tr("Match case"));
    case.add_css_class("pill");
    row.append(&case);
    let diagrams = gtk::ToggleButton::with_label(tr("Diagram source"));
    diagrams.add_css_class("pill");
    row.append(&diagrams);
    panel.append(&row);

    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    status.add_css_class("workspace-search-status");
    let scope = location
        .as_ref()
        .and_then(|active| active.root.basename())
        .map_or_else(
            || tr("Open notes").into(),
            |name| trf!("{folder} and open notes", folder = name.display()),
        );
    status.set_text(&scope);
    panel.append(&status);
    let list = gtk::StringList::new(&[]);
    let selection = gtk::SingleSelection::new(Some(list.clone()));
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["workspace-search-hit"])
            .build();
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        if let (Some(label), Some(data)) = (
            item.child().and_downcast::<gtk::Label>(),
            item.item().and_downcast::<gtk::StringObject>(),
        ) {
            label.set_markup(&data.string());
        }
    });
    let view = gtk::ListView::new(Some(selection.clone()), Some(factory));
    view.set_single_click_activate(true);
    view.add_css_class("workspace-search-results");
    panel.append(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(344.min((root.height() / 2).max(130)))
            .child(&view)
            .build(),
    );

    let search = Rc::new(Search {
        root: location.as_ref().and_then(|active| active.root.path()),
        snapshots: Arc::new(snapshots),
        generation: Arc::new(AtomicU64::new(0)),
        running: Cell::new(false),
        queued: RefCell::new(None),
        results: RefCell::new(Vec::new()),
        list: list.downgrade(),
        status: status.downgrade(),
    });
    let cancel = search.clone();
    let close = chrome::dialog(
        root,
        tr("Search across notes"),
        &panel,
        chrome::DialogSize::Centered(700),
        move || {
            cancel.cancel();
        },
    );
    let open = search.clone();
    view.connect_activate(move |_, position| {
        let Some(hit) = open.results.borrow().get(position as usize).cloned() else {
            return;
        };
        close();
        let folder = location
            .as_ref()
            .filter(|active| {
                active
                    .root
                    .path()
                    .is_some_and(|root| hit.path.starts_with(root))
            })
            .and_then(|active| {
                Some(workspace::Location {
                    root: active.root.clone(),
                    folder: gio::File::for_path(hit.path.parent()?),
                })
            });
        open_match(
            gio::File::for_path(&hit.path),
            folder,
            hit.span,
            &hit.matched,
        );
    });
    let results = view.downgrade();
    entry.connect_activate(move |_| {
        if let Some(view) = results.upgrade() {
            let selected = selection.selected();
            if selected != gtk::INVALID_LIST_POSITION {
                view.emit_by_name::<()>("activate", &[&selected]);
            }
        }
    });

    let reset = search.clone();
    entry.connect_changed(move |entry| reset.reset(entry.text().trim(), &scope));
    let field = entry.downgrade();
    let controls = [case.downgrade(), diagrams.downgrade()];
    let submit = move || {
        if let (Some(entry), Some(case), Some(diagrams)) = (
            field.upgrade(),
            controls[0].upgrade(),
            controls[1].upgrade(),
        ) {
            search.submit(entry.text().trim(), case.is_active(), diagrams.is_active());
        }
    };
    let delayed = submit.clone();
    entry.connect_search_changed(move |_| delayed());
    for toggle in [case, diagrams] {
        let submit = submit.clone();
        toggle.connect_toggled(move |_| submit());
    }
    entry.grab_focus();
}

impl Search {
    fn cancel(&self) -> u64 {
        self.queued.take();
        self.generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn reset(&self, text: &str, empty: &str) {
        self.cancel();
        self.clear_results();
        if let Some(status) = self.status.upgrade() {
            status.set_text(if text.is_empty() {
                empty
            } else {
                tr("Searching…")
            });
        }
    }

    fn clear_results(&self) {
        self.results.borrow_mut().clear();
        if let Some(list) = self.list.upgrade() {
            list.splice(0, list.n_items(), &[]);
        }
    }

    fn submit(self: &Rc<Self>, text: &str, case_sensitive: bool, diagrams: bool) {
        let generation = self.cancel();
        self.clear_results();
        if text.is_empty() {
            return;
        }
        if let Some(status) = self.status.upgrade() {
            if text.len() > 512 {
                status.set_text(tr("Search text is too long."));
                return;
            }
            status.set_text(tr("Searching…"));
        }
        self.queued.replace(Some(Query {
            text: text.into(),
            case_sensitive,
            diagrams,
            generation,
        }));
        self.start();
    }

    fn start(self: &Rc<Self>) {
        if self.running.get() {
            return;
        }
        let Some(query) = self.queued.take() else {
            return;
        };
        self.running.set(true);
        let state = self.clone();
        let snapshots = self.snapshots.clone();
        let root = self.root.clone();
        let generation = self.generation.clone();
        let ticket = query.generation;
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                scan(&snapshots, root.as_deref(), &query, || {
                    generation.load(Ordering::Relaxed) != ticket
                })
            })
            .await;
            state.running.set(false);
            if state.generation.load(Ordering::Relaxed) == ticket {
                match result {
                    Ok(results) => state.show(results),
                    Err(_) => {
                        if let Some(status) = state.status.upgrade() {
                            status.set_text(tr("Could not search the workspace."));
                        }
                    }
                }
            }
            state.start();
        });
    }

    fn show(&self, results: Results) {
        let (Some(list), Some(status)) = (self.list.upgrade(), self.status.upgrade()) else {
            return;
        };
        let mut message = match results.hits.len() {
            0 => tr("No matches").to_owned(),
            1 => tr("1 match").to_owned(),
            count => trf!("{count} matches", count = count),
        };
        if results.limited {
            message.push_str(" · ");
            message.push_str(tr("Refine the search for more specific results"));
        }
        if results.skipped > 0 {
            message.push_str(" · ");
            message.push_str(&trf!("{count} files or folders could not be read", count = results.skipped));
        }
        status.set_text(&message);
        // Grouped per note: the note's name and count, then its matches
        // as clean snippets (a header opens the note's first match).
        let mut rows = Vec::with_capacity(results.hits.len() * 2);
        let mut targets = Vec::with_capacity(rows.capacity());
        for (index, hit) in results.hits.iter().enumerate() {
            if index == 0 || results.hits[index - 1].path != hit.path {
                let name = self
                    .root
                    .as_ref()
                    .and_then(|root| hit.path.strip_prefix(root).ok())
                    .unwrap_or_else(|| Path::new(hit.path.file_name().unwrap_or_default()));
                let count = results.hits[index..].iter().take_while(|other| other.path == hit.path).count();
                let count = if count == 1 { tr("1 match").to_owned() } else { trf!("{count} matches", count = count) };
                rows.push(format!(
                    "<b>{}</b>  <span alpha=\"60%\">{}</span>",
                    glib::markup_escape_text(&name.to_string_lossy()),
                    glib::markup_escape_text(&count)
                ));
                targets.push(hit.clone());
            }
            rows.push(format!(
                "<span alpha=\"55%\">{}</span>    {}<b>{}</b>{}",
                hit.line,
                glib::markup_escape_text(clean_snippet(&hit.before, true).trim_start()),
                glib::markup_escape_text(&hit.matched),
                glib::markup_escape_text(&clean_snippet(&hit.after, false))
            ));
            targets.push(hit.clone());
        }
        let labels: Vec<_> = rows.iter().map(String::as_str).collect();
        self.results.replace(targets);
        list.splice(0, list.n_items(), &labels);
    }
}

fn scan(
    snapshots: &Snapshots,
    root: Option<&Path>,
    query: &Query,
    cancelled: impl Fn() -> bool,
) -> Results {
    let mut results = Results::default();
    let Ok(pattern) = crate::find::find_regex(&query.text, query.case_sensitive, false, false)
    else {
        return results;
    };
    let mut open = HashSet::new();
    for (path, markdown) in snapshots {
        if cancelled() || results.hits.len() >= MAX_RESULTS {
            return results;
        }
        if open.insert(path.as_path()) {
            matches_in(
                path,
                markdown,
                &pattern,
                query.diagrams,
                &cancelled,
                &mut results,
            );
        }
    }
    let mut folders = root
        .into_iter()
        .map(|root| (root.to_path_buf(), 0))
        .collect::<Vec<_>>();
    let mut examined = 0;
    while let Some((folder, depth)) = folders.pop() {
        if cancelled() {
            break;
        }
        let Ok(entries) = fs::read_dir(folder) else {
            results.skipped += 1;
            continue;
        };
        for entry in entries {
            if cancelled() {
                return results;
            }
            if examined == MAX_ENTRIES || results.hits.len() >= MAX_RESULTS {
                results.limited = true;
                return results;
            }
            examined += 1;
            let Ok(entry) = entry else {
                results.skipped += 1;
                continue;
            };
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && depth < 32 {
                folders.push((path, depth + 1));
            } else if kind.is_file()
                && workspace::is_note_path(&path)
                && !open.contains(path.as_path())
            {
                match note_text(&path) {
                    Some(markdown) => matches_in(
                        &path,
                        &markdown,
                        &pattern,
                        query.diagrams,
                        &cancelled,
                        &mut results,
                    ),
                    None => results.skipped += 1,
                }
            }
        }
    }
    results
}

fn note_text(path: &Path) -> Option<String> {
    use smd_portable::{Note, MAX_FILE};
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let suffix = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    Note::searchable_text(bytes, suffix).ok()
}

fn matches_in(
    path: &Path,
    markdown: &str,
    regex: &crate::find::Matcher,
    diagrams: bool,
    cancelled: &impl Fn() -> bool,
    results: &mut Results,
) {
    let mut offset = 0;
    let initial = results.hits.len();
    let mut fence = None;
    for (index, line) in markdown.split_inclusive('\n').enumerate() {
        if cancelled() {
            return;
        }
        if diagrams || !in_diagram(line, &mut fence) {
            let text = line.trim_end_matches(['\r', '\n']);
            let mut previous = 0;
            let mut relative = 0;
            for found in regex.ranges(text) {
                if results.hits.len() >= MAX_RESULTS || results.hits.len() - initial >= MAX_PER_NOTE
                {
                    results.limited = true;
                    return;
                }
                let prefix = &text[..found.start];
                let suffix = &text[found.end..];
                let left = prefix
                    .char_indices()
                    .rev()
                    .nth(75)
                    .map_or(0, |(index, _)| index);
                let right = suffix
                    .char_indices()
                    .nth(95)
                    .map_or(suffix.len(), |(index, _)| index);
                let start = relative + text[previous..found.start].chars().count() as i32;
                relative = start + (&text[found.clone()]).chars().count() as i32;
                previous = found.end;
                results.hits.push(Hit {
                    path: path.to_path_buf(),
                    line: index + 1,
                    span: offset + start..offset + relative,
                    before: prefix[left..].into(),
                    matched: (&text[found.clone()]).into(),
                    after: suffix[..right].into(),
                });
            }
        }
        offset += line.chars().count() as i32;
    }
}

/// A snippet without Markdown's syntax: emphasis and code marks, a line's
/// heading, quote or list marker, and links reduced to their text.
fn clean_snippet(text: &str, line_start: bool) -> String {
    use std::sync::OnceLock;
    static LINK: OnceLock<Regex> = OnceLock::new();
    static MARKER: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    let marker = MARKER.get_or_init(|| Regex::new(r"^\s*(?:(?:#{1,6}|>|[-*+](?:\s+\[[ xX]\])?|\d+[.)])\s+)+").unwrap());
    let text = if line_start { marker.replace(text, "") } else { text.into() };
    let text = link.replace_all(&text, "$1");
    text.replace("**", "").replace("__", "").replace("~~", "").replace('`', "")
}

fn in_diagram(line: &str, fence: &mut Option<(char, usize, bool)>) -> bool {
    let line = line.trim_start();
    if let Some((delimiter, width, diagram)) = *fence {
        let closing = line
            .chars()
            .take_while(|&symbol| symbol == delimiter)
            .count();
        if closing >= width && line[closing..].trim().is_empty() {
            *fence = None;
        }
        return diagram;
    }
    if let Some(delimiter @ ('`' | '~')) = line.chars().next() {
        let width = line
            .chars()
            .take_while(|&symbol| symbol == delimiter)
            .count();
        if width >= 3 {
            let name = line[width..].split_whitespace().next().unwrap_or_default();
            let diagram = ["svg", "mermaid"]
                .iter()
                .any(|&kind| kind.eq_ignore_ascii_case(name));
            *fence = Some((delimiter, width, diagram));
            return diagram;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_workspace_hits_have_original_character_offsets() {
        let pattern = crate::find::find_regex("strasse", false, false, false).unwrap();
        let mut results = Results::default();
        matches_in(Path::new("test.md"), "é Straße Straße", &pattern, false, &|| false, &mut results);
        assert_eq!(results.hits[0].matched, "Straße");
        assert_eq!(results.hits[1].span, 9..15);
    }

    #[test]
    fn snippets_drop_markdown_syntax() {
        assert_eq!(clean_snippet("## The **bold** and `code` of ", true), "The bold and code of ");
        assert_eq!(clean_snippet("> - [x] see [the docs](https://x.y) and ![a cat](cat.png)", true), "see the docs and a cat");
        assert_eq!(clean_snippet(" - not a marker mid-line", false), " - not a marker mid-line");
    }
}
