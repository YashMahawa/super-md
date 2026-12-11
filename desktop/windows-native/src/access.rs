//! The accessible element model: what each custom-drawn control is to a
//! screen reader, as GTK's accessible roles and Android's node info.
//!
//! The layout and hit-testing code that draws a surface fills a [`Model`]
//! (names, roles, rectangles and state), so the pixels and the UI Automation
//! tree come from one source. `uia.rs` serves the model to Narrator and
//! NVDA and raises events from [`changes`] between two models; nothing here
//! touches Win32, so the rules are tested on every platform.

use smd_document::{Block, BlockKind, RunKind};

/// What an element is, as UI Automation control types and GTK roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Role {
    Button,
    /// A button that stays pressed, as a toolbar toggle (sidebar, lock).
    ToggleButton,
    /// An on/off switch, as GTK's GtkSwitch and Windows' toggle switch.
    Switch,
    /// One choice of a group: a mode, a segment, a colour swatch.
    RadioButton,
    /// A button that opens a menu of choices; its value is the choice.
    MenuButton,
    Tab,
    TabItem,
    Tree,
    TreeItem,
    Slider,
    Text,
    /// A heading of the given level, 1 to 6.
    Heading(u8),
    Document,
    /// A labelled set of controls, as fullscreen's study bar.
    Group,
    /// A link in a note.
    Hyperlink,
    /// A task list item: its box ticked or not.
    CheckBox,
}

/// A slider's value and limits.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Range {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub small: f64,
    pub large: f64,
}

/// A rectangle in the surface's client pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
}

/// One accessible element: a whole control, or a part of a drawn surface.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// Stable within its surface across refreshes, so events find it.
    pub key: u32,
    pub role: Role,
    pub name: String,
    pub help: String,
    /// The keyboard shortcut, as "Ctrl+S".
    pub shortcut: String,
    /// A menu button's current choice.
    pub value: String,
    /// Where it is drawn; `None` while it is scrolled or folded away.
    pub rect: Option<Rect>,
    pub toggled: Option<bool>,
    pub selected: Option<bool>,
    /// `Some` for an element that opens and closes (a folder).
    pub expanded: Option<bool>,
    pub range: Option<Range>,
    pub focusable: bool,
    pub focused: bool,
    pub enabled: bool,
    /// Depth in a tree, from 1; 0 outside trees.
    pub level: u32,
    /// Position in its set, from 1, and the set's size.
    pub position: Option<(u32, u32)>,
}

impl Element {
    pub fn new(key: u32, role: Role, name: impl Into<String>) -> Self {
        Self {
            key,
            role,
            name: name.into(),
            help: String::new(),
            shortcut: String::new(),
            value: String::new(),
            rect: None,
            toggled: None,
            selected: None,
            expanded: None,
            range: None,
            focusable: false,
            focused: false,
            enabled: true,
            level: 0,
            position: None,
        }
    }

    pub fn at(mut self, rect: Rect) -> Self {
        self.rect = (!rect.is_empty()).then_some(rect);
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn selected(mut self, on: bool) -> Self {
        self.selected = Some(on);
        self
    }

    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    pub fn range(mut self, range: Range) -> Self {
        self.range = Some(range);
        self
    }

    pub fn focus(mut self, focusable: bool, focused: bool) -> Self {
        self.focusable = focusable;
        self.focused = focusable && focused;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = help.into();
        self
    }

    pub fn shortcut(mut self, keys: impl Into<String>) -> Self {
        self.shortcut = keys.into();
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn level(mut self, level: u32) -> Self {
        self.level = level;
        self
    }

    pub fn position(mut self, index: usize, count: usize) -> Self {
        self.position = (count > 0 && index < count).then_some((index as u32 + 1, count as u32));
        self
    }

    /// The UI Automation patterns the element answers to.
    pub fn patterns(&self) -> Patterns {
        let mut patterns = Patterns::default();
        match self.role {
            Role::Button => {
                patterns.invoke = true;
                patterns.expand_collapse = self.expanded.is_some();
            }
            Role::ToggleButton | Role::Switch => patterns.toggle = true,
            Role::RadioButton | Role::TabItem => patterns.selection_item = true,
            Role::MenuButton => {
                patterns.invoke = true;
                patterns.value = true;
            }
            Role::TreeItem => {
                patterns.selection_item = true;
                // A folder opens and closes; a note opens in a tab.
                patterns.expand_collapse = self.expanded.is_some();
                patterns.invoke = self.expanded.is_none();
            }
            Role::Slider => patterns.range_value = self.range.is_some(),
            Role::Hyperlink => patterns.invoke = true,
            Role::CheckBox => patterns.toggle = true,
            Role::Tab | Role::Tree | Role::Text | Role::Heading(_) | Role::Document | Role::Group => {}
        }
        patterns
    }
}

/// Which UI Automation control patterns an element supports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Patterns {
    pub invoke: bool,
    pub toggle: bool,
    pub selection_item: bool,
    pub expand_collapse: bool,
    pub range_value: bool,
    pub value: bool,
}

/// What a screen reader asks an element to do. A `None` key is the
/// surface (the window) itself.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Action {
    Invoke,
    Toggle,
    Select,
    Expand,
    Collapse,
    SetValue(f64),
    Focus,
}

/// A window's accessible element and the parts drawn inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub root: Element,
    pub items: Vec<Element>,
}

impl Model {
    /// A control that is one element, as an owner-drawn button.
    pub fn single(root: Element) -> Self {
        Self { root, items: Vec::new() }
    }

    pub fn get(&self, key: Option<u32>) -> Option<&Element> {
        match key {
            None => Some(&self.root),
            Some(key) => self.items.iter().find(|item| item.key == key),
        }
    }

    pub fn index(&self, key: u32) -> Option<usize> {
        self.items.iter().position(|item| item.key == key)
    }

    /// The part holding keyboard focus, when the window has it.
    pub fn focused(&self) -> Option<&Element> {
        self.items.iter().find(|item| item.focused)
    }

    /// The part drawn at a client point: the last drawn wins, as on screen.
    pub fn hit(&self, x: i32, y: i32) -> Option<&Element> {
        self.items
            .iter()
            .rev()
            .find(|item| item.rect.is_some_and(|rect| rect.contains(x, y)))
    }

    /// The next or previous part, for UI Automation's sibling navigation.
    pub fn sibling(&self, key: u32, forward: bool) -> Option<&Element> {
        let index = self.index(key)?;
        if forward {
            self.items.get(index + 1)
        } else {
            index.checked_sub(1).and_then(|index| self.items.get(index))
        }
    }
}

/// What changed between two models of one surface, for UI Automation's
/// events. A `None` target is the surface itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The parts were added, removed or reordered.
    Children,
    /// Keyboard focus moved to this part.
    Focus(u32),
    Name(Option<u32>, String, String),
    Toggled(Option<u32>, bool, bool),
    /// The element became selected (or stopped being).
    Selected(Option<u32>, bool),
    Expanded(Option<u32>, bool, bool),
    Range(Option<u32>, f64, f64),
    Value(Option<u32>, String, String),
    Enabled(Option<u32>, bool),
}

/// The events that take a screen reader from `old` to `new`.
pub fn changes(old: &Model, new: &Model) -> Vec<Change> {
    let mut found = Vec::new();
    compare(None, &old.root, &new.root, &mut found);
    let same_parts = old.items.len() == new.items.len()
        && old.items.iter().zip(&new.items).all(|(a, b)| a.key == b.key);
    if !same_parts {
        found.push(Change::Children);
    }
    for item in &new.items {
        if let Some(before) = old.get(Some(item.key)) {
            compare(Some(item.key), before, item, &mut found);
        }
    }
    let focus = |model: &Model| model.focused().map(|item| item.key);
    if let Some(key) = focus(new).filter(|key| focus(old) != Some(*key)) {
        found.push(Change::Focus(key));
    }
    found
}

fn compare(target: Option<u32>, old: &Element, new: &Element, found: &mut Vec<Change>) {
    if old.name != new.name {
        found.push(Change::Name(target, old.name.clone(), new.name.clone()));
    }
    if let (Some(a), Some(b)) = (old.toggled, new.toggled) {
        if a != b {
            found.push(Change::Toggled(target, a, b));
        }
    }
    if let (Some(a), Some(b)) = (old.selected, new.selected) {
        if a != b {
            found.push(Change::Selected(target, b));
        }
    }
    if let (Some(a), Some(b)) = (old.expanded, new.expanded) {
        if a != b {
            found.push(Change::Expanded(target, a, b));
        }
    }
    if let (Some(a), Some(b)) = (old.range, new.range) {
        if a.value != b.value {
            found.push(Change::Range(target, a.value, b.value));
        }
    }
    if old.value != new.value {
        found.push(Change::Value(target, old.value.clone(), new.value.clone()));
    }
    if old.enabled != new.enabled {
        found.push(Change::Enabled(target, new.enabled));
    }
}

/// The tab strip's keys: a tab, its close button, the new-tab button.
pub const NEW_TAB: u32 = u32::MAX - 1;

pub fn tab_key(index: usize) -> u32 {
    (index as u32) << 1
}

pub fn close_key(index: usize) -> u32 {
    tab_key(index) | 1
}

/// Which tab (and whether its close button) a tab strip key names.
pub fn tab_of(key: u32) -> Option<(usize, bool)> {
    (key != NEW_TAB).then_some(((key >> 1) as usize, key & 1 == 1))
}

/// One note tab as the strip draws it: where (if shown), and the close
/// button's width at its right end.
pub struct TabView<'a> {
    pub names: &'a [String],
    pub shown: &'a [(usize, Rect)],
    pub plus: Rect,
    pub active: usize,
    pub focused: bool,
    pub close_width: i32,
}

/// The tab strip: a tab and a close button per note, then New tab. Tabs
/// scrolled out of the strip stay in the model, off screen.
pub fn tab_strip(view: TabView, labels: [&str; 3]) -> Model {
    let [strip, close, new_tab] = labels;
    let count = view.names.len();
    let mut items = Vec::with_capacity(count * 2 + 1);
    for (index, name) in view.names.iter().enumerate() {
        let rect = view.shown.iter().find(|(shown, _)| *shown == index).map(|(_, rect)| *rect);
        let active = index == view.active;
        let mut tab = Element::new(tab_key(index), Role::TabItem, name.clone())
            .selected(active)
            .focus(true, view.focused && active)
            .position(index, count);
        let mut button = Element::new(close_key(index), Role::Button, format!("{close} {name}"));
        if let Some(rect) = rect {
            let edge = rect.right - view.close_width;
            tab = tab.at(Rect { right: edge, ..rect });
            button = button.at(Rect { left: edge, ..rect });
        }
        items.push(tab);
        items.push(button);
    }
    items.push(Element::new(NEW_TAB, Role::Button, new_tab).at(view.plus).shortcut("Ctrl+N"));
    Model { root: Element::new(0, Role::Tab, strip).focus(true, view.focused), items }
}

/// One row of the workspace tree.
pub struct TreeRow<'a> {
    pub name: &'a str,
    /// 0 for the workspace folder itself.
    pub depth: i32,
    pub folder: bool,
    pub open: bool,
}

/// The workspace tree: the rows that can be reached by expanding folders,
/// keyed by their index in the whole tree so they keep their key when a
/// folder above them opens or closes.
pub fn tree(name: &str, rows: &[(usize, TreeRow)], selected: usize, focused: bool, rect: impl Fn(usize) -> Option<Rect>) -> Model {
    let mut items = Vec::with_capacity(rows.len());
    for (position, (index, row)) in rows.iter().enumerate() {
        // Position among the siblings: rows of the same depth under the
        // same parent, as Orca and Narrator count them.
        let mut first = position;
        while first > 0 && rows[first - 1].1.depth >= row.depth {
            first -= 1;
        }
        let mut last = position;
        while last + 1 < rows.len() && rows[last + 1].1.depth >= row.depth {
            last += 1;
        }
        let siblings: Vec<usize> = (first..=last).filter(|&p| rows[p].1.depth == row.depth).collect();
        let place = siblings.iter().position(|&p| p == position).unwrap_or(0);
        let mut item = Element::new(*index as u32, Role::TreeItem, row.name)
            .selected(position == selected)
            .focus(true, focused && position == selected)
            .level(row.depth as u32 + 1)
            .position(place, siblings.len());
        if row.folder {
            item = item.expanded(row.open);
        }
        if let Some(rect) = rect(position) {
            item = item.at(rect);
        }
        items.push(item);
    }
    Model { root: Element::new(0, Role::Tree, name).focus(true, focused), items }
}

/// What Left and Right do on a tree row, as Windows' tree views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeStep {
    Expand,
    Collapse,
    /// Move the selection to this visible position.
    Move(usize),
    Stay,
}

/// Right opens a closed folder, then steps into it; Left closes an open
/// folder, then steps out to the parent. `rows` are the visible rows'
/// (depth, folder, open).
pub fn tree_arrow(rows: &[(i32, bool, bool)], position: usize, right: bool) -> TreeStep {
    let Some(&(depth, folder, open)) = rows.get(position) else {
        return TreeStep::Stay;
    };
    match (right, folder, open) {
        (true, true, false) => TreeStep::Expand,
        (true, true, true) => match rows.get(position + 1) {
            Some(&(child, _, _)) if child > depth => TreeStep::Move(position + 1),
            _ => TreeStep::Stay,
        },
        (true, false, _) => TreeStep::Stay,
        (false, true, true) => TreeStep::Collapse,
        (false, _, _) => rows[..position]
            .iter()
            .rposition(|&(above, _, _)| above < depth)
            .map_or(TreeStep::Stay, TreeStep::Move),
    }
}

/// A reading block's text, as a screen reader should hear it: formulas as
/// their source, pictures by their alternative text.
pub fn block_text(block: &Block) -> String {
    let mut text = String::new();
    for run in &block.runs {
        match run.kind {
            RunKind::Image => {
                let alt = run.text.trim();
                if !alt.is_empty() {
                    text.push_str(alt);
                }
            }
            _ => text.push_str(&run.text),
        }
    }
    let text = text.replace('\t', ", ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A task list item's state, from its first run's box glyph (after an
/// ordered item's number): Some(ticked), or None for any other block.
pub fn task_state(block: &Block) -> Option<bool> {
    if block.list_depth == 0 {
        return None;
    }
    let first = block.runs.first()?.text.as_str();
    let rest = first.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = if rest.len() < first.len() { rest.strip_prefix(['.', ')'])?.trim_start() } else { rest };
    if rest.starts_with('☐') {
        Some(false)
    } else if rest.starts_with('☑') {
        Some(true)
    } else {
        None
    }
}

/// A reading block as an element: headings keep their level; rules and
/// empty blocks are not read.
pub fn block_element(key: u32, block: &Block) -> Option<Element> {
    let role = match block.kind {
        BlockKind::Rule => return None,
        BlockKind::Heading => Role::Heading(block.level.clamp(1, 6)),
        _ => Role::Text,
    };
    let mut name = block_text(block);
    // A task's box is its checkbox state, not part of its name.
    if task_state(block).is_some() {
        name = name.replacen(['☐', '☑'], "", 1).split_whitespace().collect::<Vec<_>>().join(" ");
    }
    if name.is_empty() {
        return None;
    }
    let help = match block.kind {
        BlockKind::Code if block.language.is_empty() => "Code".to_owned(),
        BlockKind::Code => format!("{} code", block.language),
        BlockKind::TableRow => "Table row".to_owned(),
        _ => String::new(),
    };
    Some(Element::new(key, role, name).help(help))
}

/// Keyboard focus among a page's controls (Read's links, disclosures and
/// buttons), in reading order. `parts` are one block's controls in order;
/// `at` the focused one in that block, or None to enter it from its start
/// (forward) or end. None when the block has no control that way.
pub fn step_in_block(parts: &[u32], at: Option<u32>, forward: bool) -> Option<u32> {
    match at.and_then(|at| parts.iter().position(|part| *part == at)) {
        Some(index) if forward => parts.get(index + 1).copied(),
        Some(index) => index.checked_sub(1).map(|index| parts[index]),
        None if forward => parts.first().copied(),
        None => parts.last().copied(),
    }
}

/// The next block, after (or before) `from`, that may hold controls.
pub fn next_block(blocks: &[usize], from: usize, forward: bool) -> Option<usize> {
    if forward {
        blocks.iter().copied().find(|block| *block > from)
    } else {
        blocks.iter().rev().copied().find(|block| *block < from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(key: u32, name: &str) -> Element {
        Element::new(key, Role::Button, name)
    }

    #[test]
    fn roles_answer_to_their_patterns() {
        let invoke = button(1, "Save").patterns();
        assert!(invoke.invoke && !invoke.toggle && !invoke.selection_item);
        let switch = Element::new(1, Role::Switch, "Autosave").toggled(true).patterns();
        assert!(switch.toggle && !switch.invoke);
        let mode = Element::new(1, Role::RadioButton, "Live").selected(true).patterns();
        assert!(mode.selection_item && !mode.invoke);
        let folder = Element::new(1, Role::TreeItem, "notes").expanded(false).patterns();
        assert!(folder.expand_collapse && folder.selection_item && !folder.invoke);
        let note = Element::new(2, Role::TreeItem, "a.md").patterns();
        assert!(note.invoke && !note.expand_collapse);
        let slider = Element::new(1, Role::Slider, "Zoom").patterns();
        assert!(!slider.range_value, "a slider without a range has no value to give");
        let zoom = Element::new(1, Role::Slider, "Zoom")
            .range(Range { value: 100.0, min: 40.0, max: 300.0, small: 5.0, large: 10.0 })
            .patterns();
        assert!(zoom.range_value);
        let choice = Element::new(1, Role::MenuButton, "Images").value("Auto").patterns();
        assert!(choice.invoke && choice.value);
        assert_eq!(Element::new(1, Role::Heading(2), "Intro").patterns(), Patterns::default());
        let link = Element::new(1, Role::Hyperlink, "Docs").patterns();
        assert!(link.invoke && !link.toggle);
        let task = Element::new(1, Role::CheckBox, "Write tests").toggled(true).patterns();
        assert!(task.toggle && !task.invoke);
    }

    #[test]
    fn task_items_know_their_box() {
        let blocks = smd_document::rich_presentation("- [ ] Write\n- [x] Done task\n  - [ ] Nested\n\n1. [x] Ordered\n\n- Plain\n\nNot [ ] a task\n");
        let tasks: Vec<(String, Option<bool>)> =
            blocks.iter().filter_map(|block| Some((block_element(0, block)?.name, task_state(block)))).collect();
        assert_eq!(
            tasks,
            [
                ("Write".into(), Some(false)),
                ("Done task".into(), Some(true)),
                ("Nested".into(), Some(false)),
                ("1. Ordered".into(), Some(true)),
                ("• Plain".into(), None),
                ("Not [ ] a task".into(), None),
            ],
            "{:?}",
            blocks.iter().map(|block| (block.list_depth, block.runs.first().map(|run| run.text.clone()))).collect::<Vec<_>>()
        );
    }

    #[test]
    fn tab_walks_controls_in_reading_order() {
        let parts = [6, 32, 33];
        assert_eq!(step_in_block(&parts, None, true), Some(6));
        assert_eq!(step_in_block(&parts, None, false), Some(33));
        assert_eq!(step_in_block(&parts, Some(32), true), Some(33));
        assert_eq!(step_in_block(&parts, Some(33), true), None);
        assert_eq!(step_in_block(&parts, Some(6), false), None);
        assert_eq!(step_in_block(&[], None, true), None);
        let blocks = [2, 5, 9];
        assert_eq!(next_block(&blocks, 5, true), Some(9));
        assert_eq!(next_block(&blocks, 5, false), Some(2));
        assert_eq!(next_block(&blocks, 0, true), Some(2));
        assert_eq!(next_block(&blocks, 9, true), None);
        assert_eq!(next_block(&blocks, 2, false), None);
    }

    #[test]
    fn empty_rectangles_mean_off_screen() {
        assert_eq!(button(1, "a").at(Rect::new(10, 10, 10, 20)).rect, None);
        assert!(button(1, "a").at(Rect::new(0, 0, 4, 4)).rect.is_some());
    }

    #[test]
    fn focus_needs_a_focusable_element() {
        let text = Element::new(1, Role::Text, "Count").focus(false, true);
        assert!(!text.focused);
    }

    #[test]
    fn hit_testing_finds_the_topmost_part() {
        let model = Model {
            root: Element::new(0, Role::Tab, "Tabs"),
            items: vec![
                button(1, "under").at(Rect::new(0, 0, 100, 40)),
                button(2, "over").at(Rect::new(60, 0, 100, 40)),
                button(3, "hidden"),
            ],
        };
        assert_eq!(model.hit(70, 10).map(|item| item.key), Some(2));
        assert_eq!(model.hit(10, 10).map(|item| item.key), Some(1));
        assert_eq!(model.hit(200, 10), None);
        assert_eq!(model.sibling(1, true).map(|item| item.key), Some(2));
        assert_eq!(model.sibling(1, false), None);
        assert_eq!(model.sibling(3, true), None);
    }

    #[test]
    fn changes_report_state_names_focus_and_structure() {
        let old = Model {
            root: Element::new(0, Role::Tab, "Tabs"),
            items: vec![
                Element::new(1, Role::TabItem, "a.md").selected(true).focus(true, true),
                Element::new(2, Role::TabItem, "b.md").selected(false).focus(true, false),
            ],
        };
        let mut new = old.clone();
        new.items[0] = new.items[0].clone().selected(false).focus(true, false);
        new.items[1] = new.items[1].clone().selected(true).focus(true, true);
        new.items[1].name = "b.md •".into();
        let found = changes(&old, &new);
        assert!(found.contains(&Change::Selected(Some(1), false)));
        assert!(found.contains(&Change::Selected(Some(2), true)));
        assert!(found.contains(&Change::Name(Some(2), "b.md".into(), "b.md •".into())));
        assert!(found.contains(&Change::Focus(2)));
        assert!(!found.contains(&Change::Children));

        new.items.push(button(3, "New tab"));
        assert!(changes(&old, &new).contains(&Change::Children));
        assert!(changes(&new, &new).is_empty());
    }

    #[test]
    fn changes_cover_switches_sliders_and_folders() {
        let range = |value| Range { value, min: 0.0, max: 10.0, small: 1.0, large: 2.0 };
        let old = Model::single(Element::new(0, Role::Switch, "Autosave").toggled(false));
        let new = Model::single(Element::new(0, Role::Switch, "Autosave").toggled(true));
        assert_eq!(changes(&old, &new), [Change::Toggled(None, false, true)]);
        let old = Model::single(Element::new(0, Role::Slider, "Zoom").range(range(1.0)));
        let new = Model::single(Element::new(0, Role::Slider, "Zoom").range(range(2.0)));
        assert_eq!(changes(&old, &new), [Change::Range(None, 1.0, 2.0)]);
        let old = Model::single(Element::new(0, Role::TreeItem, "notes").expanded(false));
        let new = Model::single(Element::new(0, Role::TreeItem, "notes").expanded(true).enabled(false));
        assert_eq!(changes(&old, &new), [Change::Expanded(None, false, true), Change::Enabled(None, false)]);
        let old = Model::single(Element::new(0, Role::MenuButton, "Images").value("Auto"));
        let new = Model::single(Element::new(0, Role::MenuButton, "Images").value("Original"));
        assert_eq!(changes(&old, &new), [Change::Value(None, "Auto".into(), "Original".into())]);
    }

    #[test]
    fn focus_moving_into_a_surface_is_an_event() {
        let item = |focused| Element::new(4, Role::TreeItem, "a.md").focus(true, focused);
        let old = Model { root: Element::new(0, Role::Tree, "Workspace"), items: vec![item(false)] };
        let new = Model { root: Element::new(0, Role::Tree, "Workspace"), items: vec![item(true)] };
        assert_eq!(changes(&old, &new), [Change::Focus(4)]);
        assert!(changes(&new, &old).is_empty(), "losing focus is the window's own event");
    }

    #[test]
    fn tab_strip_has_tabs_close_buttons_and_new_tab() {
        let names = vec!["a.md".to_owned(), "b.md".to_owned(), "c.md".to_owned()];
        let shown = [(1, Rect::new(0, 0, 120, 40)), (2, Rect::new(124, 0, 244, 40))];
        let model = tab_strip(
            TabView {
                names: &names,
                shown: &shown,
                plus: Rect::new(248, 0, 288, 40),
                active: 1,
                focused: true,
                close_width: 36,
            },
            ["Note tabs", "Close", "New tab"],
        );
        assert_eq!(model.root.role, Role::Tab);
        assert_eq!(model.items.len(), 7);
        let first = model.get(Some(tab_key(0))).unwrap();
        assert_eq!(first.rect, None, "a tab scrolled out of the strip is off screen");
        let active = model.get(Some(tab_key(1))).unwrap();
        assert_eq!(active.selected, Some(true));
        assert!(active.focused);
        assert_eq!(active.position, Some((2, 3)));
        assert_eq!(active.rect, Some(Rect::new(0, 0, 84, 40)));
        let close = model.get(Some(close_key(1))).unwrap();
        assert_eq!(close.name, "Close b.md");
        assert_eq!(close.rect, Some(Rect::new(84, 0, 120, 40)));
        assert_eq!(model.hit(100, 10).map(|item| item.key), Some(close_key(1)));
        assert_eq!(model.hit(10, 10).map(|item| item.key), Some(tab_key(1)));
        assert_eq!(model.hit(250, 10).map(|item| item.key), Some(NEW_TAB));
        assert_eq!(tab_of(close_key(2)), Some((2, true)));
        assert_eq!(tab_of(tab_key(2)), Some((2, false)));
        assert_eq!(tab_of(NEW_TAB), None);
        assert_eq!(model.focused().map(|item| item.key), Some(tab_key(1)));
    }

    #[test]
    fn tree_rows_know_their_level_place_and_state() {
        let row = |name, depth, folder, open| TreeRow { name, depth, folder, open };
        let rows = vec![
            (0, row("Notes", 0, true, true)),
            (1, row("maths", 1, true, false)),
            (5, row("a.md", 1, false, false)),
            (6, row("b.md", 1, false, false)),
        ];
        let model = tree("Workspace folders", &rows, 2, true, |position| {
            (position < 3).then(|| Rect::new(0, position as i32 * 36, 200, position as i32 * 36 + 34))
        });
        let root = model.get(Some(0)).unwrap();
        assert_eq!((root.level, root.expanded, root.position), (1, Some(true), Some((1, 1))));
        let folder = model.get(Some(1)).unwrap();
        assert_eq!((folder.level, folder.expanded, folder.position), (2, Some(false), Some((1, 3))));
        let note = model.get(Some(5)).unwrap();
        assert_eq!((note.expanded, note.position, note.selected), (None, Some((2, 3)), Some(true)));
        assert!(note.focused);
        assert!(note.patterns().invoke);
        assert_eq!(model.get(Some(6)).unwrap().rect, None);
    }

    #[test]
    fn tree_arrows_open_close_and_climb() {
        // Notes (open) > maths (open) > x.md ; a.md
        let rows = [(0, true, true), (1, true, true), (2, false, false), (1, false, false)];
        assert_eq!(tree_arrow(&rows, 1, true), TreeStep::Move(2));
        assert_eq!(tree_arrow(&rows, 1, false), TreeStep::Collapse);
        assert_eq!(tree_arrow(&rows, 2, false), TreeStep::Move(1));
        assert_eq!(tree_arrow(&rows, 3, false), TreeStep::Move(0));
        assert_eq!(tree_arrow(&rows, 3, true), TreeStep::Stay);
        assert_eq!(tree_arrow(&[(0, true, false)], 0, true), TreeStep::Expand);
        assert_eq!(tree_arrow(&[(0, true, true)], 0, true), TreeStep::Stay);
        assert_eq!(tree_arrow(&rows, 9, true), TreeStep::Stay);
    }

    #[test]
    fn reading_blocks_become_headings_and_text() {
        let blocks = smd_document::rich_presentation(
            "# Fourier series\n\nA wave $x(t)$ is a sum.\n\n---\n\n```python\nprint(1)\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n",
        );
        let elements: Vec<Element> = blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| block_element(index as u32, block))
            .collect();
        assert_eq!(elements[0].role, Role::Heading(1));
        assert_eq!(elements[0].name, "Fourier series");
        assert_eq!(elements[1].role, Role::Text);
        assert!(elements[1].name.starts_with("A wave x(t)"), "{}", elements[1].name);
        assert!(elements.iter().all(|element| !element.name.is_empty()));
        assert!(elements.iter().any(|element| element.help == "python code" && element.name.contains("print(1)")));
        assert!(elements.iter().any(|element| element.help == "Table row" && element.name.contains('1') && element.name.contains('2')));
    }
}
