//! What VoiceOver and the keyboard find in a rendered note (Read, Live and
//! Split's reader), as the Windows app's `read_access` and GTK's widgets
//! offer them: links, `<details>` summaries, foldable callouts and Python
//! cells' buttons are controls that Tab walks (Control+Tab where Tab types,
//! in Live) and Return or Space presses; task items are checkboxes with
//! their state; formulas, pictures and diagrams are images named by their
//! TeX, alt text or kind. Plain Rust, tested on every system; the AppKit
//! side is `page_access`.

/// The attribute naming a picture, formula or diagram for VoiceOver.
pub const LABEL: &str = "RezeLabel";
/// The attribute on a task item's drawn box: `1` ticked, `0` not.
pub const TASK: &str = "RezeTask";

/// The link a foldable callout's title carries (`style::CALLOUT_LINK`).
const CALLOUT: &str = "reze-callout:";
/// Python cells' controls (`cells::LINK`).
const PYTHON: &str = "reze-python:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A link out of or within the note: its target.
    Link(String),
    /// A control drawn as a link (a callout's fold, a cell's Run): its target.
    Button(String),
    /// A `<details>` summary, by section number.
    Details(usize),
    /// A task item's box: whether it is ticked.
    Task(bool),
    /// A picture, formula or diagram.
    Image,
}

impl Kind {
    /// What a link target is: one of Reze's own controls, or a link.
    pub fn of_link(target: &str) -> Self {
        if target.starts_with(CALLOUT) || target.starts_with(PYTHON) {
            Kind::Button(target.to_owned())
        } else {
            Kind::Link(target.to_owned())
        }
    }

    /// Tab stops: what a click acts on. Tasks and pictures are read, not pressed.
    pub fn focusable(&self) -> bool {
        matches!(self, Kind::Link(_) | Kind::Button(_) | Kind::Details(_))
    }
}

/// The words of a control's text: no attachment characters, chevrons or
/// runs of spaces.
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if matches!(c, '\u{FFFC}' | '\u{25BE}' | '\u{25B8}') || c.is_whitespace() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a summary or callout title is open, from its chevron.
pub fn expanded(text: &str) -> Option<bool> {
    if text.contains('\u{25BE}') {
        Some(true)
    } else if text.contains('\u{25B8}') {
        Some(false)
    } else {
        None
    }
}

/// A control's name: its words, else its tooltip, else what it does.
pub fn name(kind: &Kind, text: &str, tip: Option<&str>) -> String {
    let words = clean(text);
    if !words.is_empty() {
        return words;
    }
    if let Some(tip) = tip.map(clean).filter(|tip| !tip.is_empty()) {
        return tip;
    }
    match kind {
        Kind::Button(target) if target.starts_with(&format!("{PYTHON}run")) => "Run cell".into(),
        Kind::Button(target) if target.starts_with(&format!("{PYTHON}install")) => "Install packages".into(),
        Kind::Button(target) if target.starts_with(&format!("{PYTHON}settings")) => "Python settings".into(),
        Kind::Button(_) => "Fold".into(),
        Kind::Link(target) => target.clone(),
        Kind::Details(_) => "Details".into(),
        Kind::Task(_) => "Task".into(),
        Kind::Image => "Picture".into(),
    }
}

/// A task item's name: its text up to the end of the line.
pub fn task_name(after: &str) -> String {
    let line = after.split(['\n', '\u{2029}', '\u{2028}']).next().unwrap_or("");
    let words = clean(line);
    if words.is_empty() { "Task".into() } else { words }
}

/// A figure block's name by its fence language.
pub fn figure_name(language: &str) -> String {
    let language = language.trim().trim_start_matches("smd-").trim_start_matches("reze-");
    match language {
        "mermaid" => "Mermaid diagram".into(),
        "chart" => "Chart".into(),
        "tree" => "Tree diagram".into(),
        "svg" => "SVG picture".into(),
        "" => "Diagram".into(),
        other => format!("{other} diagram"),
    }
}

/// A Live widget's name from the Markdown it stands for: an inline
/// formula's TeX, a display formula's, a picture's alt text, a table, or a
/// fenced figure's kind.
pub fn widget_name(markdown: &str, inline: Option<&str>) -> String {
    if let Some(tex) = inline {
        return tex.trim().to_owned();
    }
    let text = markdown.trim();
    if let Some(rest) = text.strip_prefix("![") {
        let alt = rest.split(']').next().unwrap_or("").trim();
        return if alt.is_empty() { "Picture".into() } else { alt.to_owned() };
    }
    for (open, close) in [("$$", "$$"), ("\\[", "\\]")] {
        if let Some(inner) = text.strip_prefix(open).and_then(|rest| rest.strip_suffix(close)) {
            return inner.trim().to_owned();
        }
    }
    if let Some(info) = text.strip_prefix("```").or_else(|| text.strip_prefix("~~~")) {
        let language = info.lines().next().unwrap_or("").trim_start_matches(['`', '~']).split_whitespace().next().unwrap_or("");
        return figure_name(language);
    }
    if text.starts_with('|') {
        return "Table".into();
    }
    if text.starts_with('<') {
        return "Picture".into();
    }
    "Figure".into()
}

/// The next tab stop from `at` among `count` (`forward` or back); `None`
/// leaves the page for the window's next control.
pub fn step(at: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    match (at, forward) {
        (_, _) if count == 0 => None,
        (None, true) => Some(0),
        (None, false) => Some(count - 1),
        (Some(at), true) => (at + 1 < count).then_some(at + 1),
        (Some(at), false) => at.checked_sub(1),
    }
}

/// The swatch a key moves to from `at`, of `count`: arrows step (and
/// wrap), Space or Return choose the focused one; `None` for other keys.
pub fn swatch_key(key: u16, at: Option<usize>, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match key {
        123 | 126 => Some(at.map_or(count - 1, |at| (at + count - 1) % count)),
        124 | 125 => Some(at.map_or(0, |at| (at + 1) % count)),
        49 | 36 | 76 => Some(at.unwrap_or(0)),
        _ => None,
    }
}

/// What a key does on the page: Tab (in Live Control+Tab) walks, Return or
/// Space presses a focused control, Escape lets go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Next,
    Previous,
    Press,
    Release,
    /// Anything else: the text view's own.
    Other,
}

pub fn key(code: u16, shift: bool, control: bool, editable: bool, focused: bool) -> Key {
    match code {
        48 if control == editable => {
            if shift {
                Key::Previous
            } else {
                Key::Next
            }
        }
        36 | 76 | 49 if focused && !control => Key::Press,
        53 if focused => Key::Release,
        _ => Key::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_by_target() {
        assert_eq!(Kind::of_link("reze-callout:3"), Kind::Button("reze-callout:3".into()));
        assert_eq!(Kind::of_link("reze-python:run:12"), Kind::Button("reze-python:run:12".into()));
        assert_eq!(Kind::of_link("https://example.com"), Kind::Link("https://example.com".into()));
        assert!(Kind::Details(0).focusable() && !Kind::Task(true).focusable() && !Kind::Image.focusable());
    }

    #[test]
    fn names_read_as_the_page_does() {
        assert_eq!(name(&Kind::Details(0), "\u{25BE}\u{2002}More  about it", None), "More about it");
        assert_eq!(expanded("\u{25BE}\u{2002}More"), Some(true));
        assert_eq!(expanded("Tip \u{25B8}"), Some(false));
        assert_eq!(expanded("plain"), None);
        assert_eq!(name(&Kind::Button("reze-python:run:4".into()), "\u{FFFC}", None), "Run cell");
        assert_eq!(name(&Kind::Button("reze-python:run:4".into()), "\u{FFFC}", Some("Run this cell (⌘↩)")), "Run this cell (⌘↩)");
        assert_eq!(name(&Kind::Link("diagrams.md".into()), "the diagrams", None), "the diagrams");
        assert_eq!(task_name("\u{2002}Buy milk\nnext"), "Buy milk");
        assert_eq!(figure_name("smd-chart"), "Chart");
        assert_eq!(figure_name("mermaid"), "Mermaid diagram");
    }

    #[test]
    fn live_widgets_are_named() {
        assert_eq!(widget_name("$x^2$", Some("x^2")), "x^2");
        assert_eq!(widget_name("$$\n E = mc^2\n$$", None), "E = mc^2");
        assert_eq!(widget_name("![A pendulum](p.png)", None), "A pendulum");
        assert_eq!(widget_name("```mermaid\ngraph TD\n```", None), "Mermaid diagram");
        assert_eq!(widget_name("| a | b |\n|---|---|", None), "Table");
    }

    #[test]
    fn tab_walks_then_leaves() {
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(Some(1), 3, true), Some(2));
        assert_eq!(step(Some(2), 3, true), None);
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(0), 3, false), None);
        assert_eq!(step(None, 0, true), None);
    }

    #[test]
    fn keys_in_read_and_live() {
        // Read: Tab walks; Live: Control+Tab, as Tab indents there.
        assert_eq!(key(48, false, false, false, false), Key::Next);
        assert_eq!(key(48, true, false, false, true), Key::Previous);
        assert_eq!(key(48, false, false, true, false), Key::Other);
        assert_eq!(key(48, false, true, true, false), Key::Next);
        assert_eq!(key(36, false, false, false, true), Key::Press);
        assert_eq!(key(49, false, false, true, false), Key::Other);
        assert_eq!(key(53, false, false, false, true), Key::Release);
    }

    #[test]
    fn arrows_walk_the_swatches() {
        assert_eq!(swatch_key(124, Some(1), 5), Some(2));
        assert_eq!(swatch_key(124, Some(4), 5), Some(0));
        assert_eq!(swatch_key(123, Some(0), 5), Some(4));
        assert_eq!(swatch_key(123, None, 5), Some(4));
        assert_eq!(swatch_key(49, None, 5), Some(0));
        assert_eq!(swatch_key(48, Some(2), 5), None);
    }
}
