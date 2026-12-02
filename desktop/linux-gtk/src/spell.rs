//! Offline spell and grammar checking for the editor, as the Qt build's
//! proofreading (off by default): misspellings get a red wavy underline with
//! suggestions on right-click; grammar flags repeated words and a/an.
//! Code, maths, links and front matter are never checked.
use gtk::{gio, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::rc::Rc;
use std::time::Duration;

#[link(name = "enchant-2")]
extern "C" {
    fn enchant_broker_init() -> *mut c_void;
    fn enchant_broker_request_dict(broker: *mut c_void, tag: *const c_char) -> *mut c_void;
    fn enchant_broker_dict_exists(broker: *mut c_void, tag: *const c_char) -> c_int;
    fn enchant_dict_check(dict: *mut c_void, word: *const c_char, len: isize) -> c_int;
    fn enchant_dict_suggest(dict: *mut c_void, word: *const c_char, len: isize, count: *mut usize) -> *mut *mut c_char;
    fn enchant_dict_free_string_list(dict: *mut c_void, list: *mut *mut c_char);
    fn enchant_dict_add(dict: *mut c_void, word: *const c_char, len: isize);
}

/// One loaded dictionary. The broker lives for the process.
struct Dictionary(*mut c_void);

thread_local! {
    static BROKER: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    static DICTIONARIES: RefCell<Vec<(String, Option<Rc<Dictionary>>)>> = const { RefCell::new(Vec::new()) };
}

impl Dictionary {
    fn for_language(language: &str) -> Option<Rc<Self>> {
        if let Some(found) = DICTIONARIES.with(|known| {
            known.borrow().iter().find(|(tag, _)| tag == language).map(|(_, dict)| dict.clone())
        }) {
            return found;
        }
        let broker = BROKER.with(|cell| {
            if cell.get().is_null() {
                // SAFETY: plain C initialisation; the broker is never freed.
                cell.set(unsafe { enchant_broker_init() });
            }
            cell.get()
        });
        let dictionary = (!broker.is_null())
            .then(|| {
                let candidates = match language {
                    "fr" => vec!["fr_FR", "fr"],
                    "es" => vec!["es_ES", "es"],
                    _ => vec!["en_US", "en_GB", "en"],
                };
                candidates.into_iter().find_map(|tag| {
                    let tag = CString::new(tag).ok()?;
                    // SAFETY: valid broker and NUL-terminated tag.
                    unsafe {
                        (enchant_broker_dict_exists(broker, tag.as_ptr()) != 0)
                            .then(|| enchant_broker_request_dict(broker, tag.as_ptr()))
                            .filter(|dict| !dict.is_null())
                    }
                })
            })
            .flatten()
            .map(|dict| Rc::new(Self(dict)));
        DICTIONARIES.with(|known| known.borrow_mut().push((language.to_owned(), dictionary.clone())));
        dictionary
    }

    fn check(&self, word: &str) -> bool {
        // SAFETY: the dictionary pointer is live; length-delimited UTF-8.
        unsafe { enchant_dict_check(self.0, word.as_ptr().cast(), word.len() as isize) == 0 }
    }

    fn suggest(&self, word: &str) -> Vec<String> {
        let mut count = 0usize;
        // SAFETY: as above; the returned list is freed with its dictionary.
        unsafe {
            let list = enchant_dict_suggest(self.0, word.as_ptr().cast(), word.len() as isize, &mut count);
            if list.is_null() {
                return Vec::new();
            }
            let words = (0..count.min(6))
                .filter_map(|index| CStr::from_ptr(*list.add(index)).to_str().ok().map(str::to_owned))
                .collect();
            enchant_dict_free_string_list(self.0, list);
            words
        }
    }

    fn add(&self, word: &str) {
        // SAFETY: as above.
        unsafe { enchant_dict_add(self.0, word.as_ptr().cast(), word.len() as isize) }
    }
}

pub(super) fn settings() -> (bool, bool) {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    (
        file.boolean("Writing", "SpellCheck").unwrap_or(false),
        file.boolean("Writing", "GrammarCheck").unwrap_or(false),
    )
}

thread_local! {
    static CHECKERS: RefCell<Vec<std::rc::Weak<Checker>>> = const { RefCell::new(Vec::new()) };
}

/// Re-check every editor after the settings change.
pub(super) fn settings_changed() {
    CHECKERS.with(|all| {
        for checker in all.borrow().iter().filter_map(std::rc::Weak::upgrade) {
            checker.schedule();
        }
    });
}

pub(super) struct Checker {
    view: glib::WeakRef<gtk::TextView>,
    buffer: gtk::TextBuffer,
    spelling: gtk::TextTag,
    grammar: gtk::TextTag,
    active: Cell<bool>,
    pending: Rc<RefCell<Option<glib::SourceId>>>,
}

/// Byte ranges that are never proofread: front matter, fenced and inline
/// code, maths, links, URLs, HTML tags.
fn protected(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut fence: Option<usize> = None;
    let mut offset = 0;
    let mut first = true;
    let mut front = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if first && trimmed == "---" {
            front = true;
        }
        if front {
            ranges.push(offset..offset + line.len());
            if !first && (trimmed == "---" || trimmed == "...") {
                front = false;
            }
        } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            match fence.take() {
                Some(start) => ranges.push(start..offset + line.len()),
                None => fence = Some(offset),
            }
        }
        first = false;
        offset += line.len();
    }
    if let Some(start) = fence {
        ranges.push(start..text.len());
    }
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        regex::Regex::new(r"(?s)`[^`\n]+`|\$\$.+?\$\$|\$[^$\n]+\$|\\\(.+?\\\)|\\\[.+?\\\]|\]\([^)\s]*\)|<[^>\n]+>|https?://\S+|\[\[[^\]]*\]\]|!\[[^\]]*\]")
            .unwrap()
    });
    ranges.extend(pattern.find_iter(text).map(|found| found.range()));
    ranges.sort_by_key(|range| range.start);
    ranges
}

fn note_language(text: &str) -> String {
    let front = text.strip_prefix("---\n").and_then(|rest| rest.split("\n---").next()).unwrap_or("");
    front
        .lines()
        .find_map(|line| line.strip_prefix("lang:").map(|value| value.trim().trim_matches('"').to_ascii_lowercase()))
        .or_else(|| std::env::var("LANG").ok().map(|lang| lang.to_ascii_lowercase()))
        .map(|lang| lang.chars().take(2).collect::<String>())
        .filter(|lang| ["en", "fr", "es"].contains(&lang.as_str()))
        .unwrap_or_else(|| "en".to_owned())
}

impl Checker {
    pub(super) fn attach(view: &gtk::TextView) -> Rc<Self> {
        let buffer = view.buffer();
        let spelling = gtk::TextTag::builder()
            .name("spell-error")
            .underline(pango::Underline::Error)
            .underline_rgba(&gtk::gdk::RGBA::new(0.93, 0.36, 0.36, 1.0))
            .build();
        let grammar = gtk::TextTag::builder()
            .name("grammar-error")
            .underline(pango::Underline::Error)
            .underline_rgba(&gtk::gdk::RGBA::new(0.42, 0.66, 0.98, 1.0))
            .build();
        buffer.tag_table().add(&spelling);
        buffer.tag_table().add(&grammar);
        let checker = Rc::new(Self {
            view: view.downgrade(),
            buffer: buffer.clone(),
            spelling,
            grammar,
            active: Cell::new(false),
            pending: Rc::new(RefCell::new(None)),
        });
        CHECKERS.with(|all| all.borrow_mut().push(Rc::downgrade(&checker)));
        let weak = Rc::downgrade(&checker);
        buffer.connect_changed(move |_| {
            if let Some(checker) = weak.upgrade().filter(|checker| checker.active.get()) {
                checker.schedule();
            }
        });
        checker.install_menu(view);
        checker
    }

    /// Proofread only where the note is edited (Source and Live).
    pub(super) fn set_active(&self, active: bool) {
        self.active.set(active);
        self.schedule();
    }

    fn schedule(&self) {
        if let Some(timer) = self.pending.take() {
            timer.remove();
        }
        let (spell, grammar) = settings();
        if !self.active.get() || !(spell || grammar) {
            let (start, end) = self.buffer.bounds();
            self.buffer.remove_tag(&self.spelling, &start, &end);
            self.buffer.remove_tag(&self.grammar, &start, &end);
            return;
        }
        let buffer = self.buffer.downgrade();
        let (spelling, grammar_tag) = (self.spelling.clone(), self.grammar.clone());
        let pending = self.pending.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(350), move || {
            pending.take();
            if let Some(buffer) = buffer.upgrade() {
                check(&buffer, &spelling, &grammar_tag, spell, grammar);
            }
        });
        self.pending.replace(Some(id));
    }

    fn install_menu(self: &Rc<Self>, view: &gtk::TextView) {
        let actions = gio::SimpleActionGroup::new();
        let replace = gio::SimpleAction::new("replace", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        replace.connect_activate(move |_, value| {
            let (Some(checker), Some(word)) = (weak.upgrade(), value.and_then(|value| value.str().map(str::to_owned))) else {
                return;
            };
            if let Some((mut start, mut end)) = checker.word_at_click() {
                checker.buffer.begin_user_action();
                checker.buffer.delete(&mut start, &mut end);
                checker.buffer.insert(&mut start, &word);
                checker.buffer.end_user_action();
            }
        });
        actions.add_action(&replace);
        let learn = gio::SimpleAction::new("add", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        learn.connect_activate(move |_, value| {
            let (Some(checker), Some(word)) = (weak.upgrade(), value.and_then(|value| value.str().map(str::to_owned))) else {
                return;
            };
            let text = checker.buffer.text(&checker.buffer.start_iter(), &checker.buffer.end_iter(), true);
            if let Some(dictionary) = Dictionary::for_language(&note_language(&text)) {
                dictionary.add(&word);
            }
            checker.schedule();
        });
        actions.add_action(&learn);
        view.insert_action_group("spell", Some(&actions));
        let click = gtk::GestureClick::builder().button(3).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, x, y| {
            let Some(checker) = weak.upgrade() else { return };
            let Some(view) = checker.view.upgrade() else { return };
            let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let menu = gio::Menu::new();
            if let Some(iter) = view.iter_at_location(bx, by) {
                if iter.has_tag(&checker.spelling) {
                    let mut start = iter;
                    if !start.starts_word() {
                        start.backward_word_start();
                    }
                    let mut end = start;
                    end.forward_word_end();
                    let word = checker.buffer.text(&start, &end, false).to_string();
                    checker.buffer.create_mark(Some("spell-click"), &start, true);
                    let text = checker.buffer.text(&checker.buffer.start_iter(), &checker.buffer.end_iter(), true);
                    let section = gio::Menu::new();
                    if let Some(dictionary) = Dictionary::for_language(&note_language(&text)) {
                        for suggestion in dictionary.suggest(&word) {
                            section.append(Some(&suggestion), Some(&gio::Action::print_detailed_name("spell.replace", Some(&suggestion.to_variant()))));
                        }
                    }
                    if section.n_items() == 0 {
                        section.append(Some("No suggestions"), None);
                    }
                    menu.append_section(None, &section);
                    let learn = gio::Menu::new();
                    learn.append(Some(&format!("Add “{word}” to dictionary")), Some(&gio::Action::print_detailed_name("spell.add", Some(&word.to_variant()))));
                    menu.append_section(None, &learn);
                }
            }
            view.set_extra_menu(Some(&menu));
        });
        view.add_controller(click);
    }

    fn word_at_click(&self) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let mark = self.buffer.mark("spell-click")?;
        let start = self.buffer.iter_at_mark(&mark);
        let mut end = start;
        end.forward_word_end();
        Some((start, end))
    }
}

fn check(buffer: &gtk::TextBuffer, spelling: &gtk::TextTag, grammar: &gtk::TextTag, spell: bool, grammar_on: bool) {
    let (start, end) = buffer.bounds();
    buffer.remove_tag(spelling, &start, &end);
    buffer.remove_tag(grammar, &start, &end);
    let text = buffer.text(&start, &end, true).to_string();
    if text.len() > 2_000_000 {
        return;
    }
    let language = note_language(&text);
    let dictionary = spell.then(|| Dictionary::for_language(&language)).flatten();
    let skip = protected(&text);
    let mut skip_index = 0;
    let mut previous: Option<(String, usize)> = None;
    // Byte → char offsets, walked once.
    let mut chars_before = 0usize;
    let mut byte_cursor = 0usize;
    let mut char_at = |byte: usize| {
        chars_before += text[byte_cursor..byte].chars().count();
        byte_cursor = byte;
        chars_before as i32
    };
    static WORD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let word = WORD.get_or_init(|| regex::Regex::new(r"[\p{L}][\p{L}\p{M}'’]*").unwrap());
    for found in word.find_iter(&text) {
        let range = found.range();
        while skip_index < skip.len() && skip[skip_index].end <= range.start {
            skip_index += 1;
        }
        if skip.get(skip_index).is_some_and(|zone| zone.start <= range.start) {
            previous = None;
            continue;
        }
        let token = found.as_str().trim_end_matches(['\'', '’']);
        let between = previous.as_ref().map(|(_, end)| &text[*end..range.start]);
        let from = char_at(range.start);
        let to = from + token.chars().count() as i32;
        if grammar_on && language == "en" {
            if let (Some((last, _)), Some(gap)) = (&previous, between) {
                let plain_gap = gap.chars().all(|c| c == ' ' || c == '\t');
                if plain_gap && last.eq_ignore_ascii_case(token) && token.chars().count() > 1 {
                    buffer.apply_tag(grammar, &buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
                }
                if plain_gap && (last.eq_ignore_ascii_case("a") || last.eq_ignore_ascii_case("an")) {
                    // By sound: "an hour", "a useful", "a one-off".
                    let lower = token.to_ascii_lowercase();
                    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| lower.starts_with(prefix));
                    let vowel_letter = lower.starts_with(['a', 'e', 'i', 'o', 'u']);
                    let vowel_sound = if vowel_letter {
                        !starts(&["one", "once", "uni", "use", "usu", "uti", "eu", "ewe", "ubiq", "uran", "uro"])
                    } else {
                        starts(&["hour", "honest", "honor", "honour", "heir"])
                    };
                    let wrong = if last.eq_ignore_ascii_case("a") { vowel_sound } else { !vowel_sound };
                    if wrong && token.chars().count() > 1 {
                        let article_start = from - last.chars().count() as i32 - gap.chars().count() as i32;
                        buffer.apply_tag(grammar, &buffer.iter_at_offset(article_start), &buffer.iter_at_offset(from - gap.chars().count() as i32));
                    }
                }
            }
        }
        if let Some(dictionary) = &dictionary {
            let checkable = token.chars().count() > 1
                && !token.chars().all(|c| c.is_uppercase())
                && !token.chars().skip(1).any(|c| c.is_uppercase());
            if checkable && !dictionary.check(token) {
                buffer.apply_tag(spelling, &buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
            }
        }
        previous = Some((token.to_owned(), range.start + token.len()));
    }
}

use gtk::pango;
