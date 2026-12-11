//! Where the window's chrome puts each control, as the GTK app's M3 header:
//! a row of icon buttons with "Open note" and the Export pill, the tab
//! pills, and the mode switcher with the zoom slider, its percentage, full
//! screen and the centre lock. Sizes are the GTK stylesheet's.

/// The three rows, top to bottom.
pub const HEADER: f64 = 56.0;
pub const TABS: f64 = 48.0;
pub const MODES: f64 = 68.0;
pub const HEIGHT: f64 = HEADER + TABS + MODES;

/// Below this width GTK drops the "Open note" and "Export" labels and the
/// share button.
pub const NARROW: f64 = 1060.0;

const PAD: f64 = 12.0;
const BUTTON: (f64, f64) = (40.0, 36.0);
const GAP: f64 = 12.0;
const ICON: f64 = 22.0;
const LABEL_GAP: f64 = 8.0;
const LABEL_PAD: f64 = 16.0;
const TAB_PAD: f64 = 30.0;
const TAB_CLOSE: f64 = 36.0;
const TAB_MAX_TITLE: f64 = 220.0;
const MODE_PAD: f64 = 16.0;
const SLIDER: f64 = 140.0;
const PERCENT: f64 = 76.0;
const TONAL: f64 = 44.0;
const VIEW_GAP: f64 = 5.0;

/// The reading zoom's range, in percent (GTK `zoom.rs`).
pub const ZOOM_MIN: f64 = 40.0;
pub const ZOOM_MAX: f64 = 300.0;

pub const MODE_NAMES: [&str; 4] = ["Live", "Source", "Read", "Split"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Sidebar,
    OpenFolder,
    OpenNote,
    Save,
    Undo,
    Redo,
    Find,
    Share,
    More,
    Export,
    Settings,
    Tab(usize),
    CloseTab(usize),
    /// A tab pulled out of its place: to another place, window or a new one.
    DragTab(usize),
    NewTab,
    Mode(u8),
    /// A zoom in percent, from the slider.
    Zoom(f64),
    ZoomReset,
    Fullscreen,
    Lock,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// A round icon button on the header (transparent until hovered;
    /// `on` for a toggle that is on).
    Icon { icon: &'static str, on: bool },
    /// An icon with its label (Open note).
    Labeled { icon: &'static str, label: &'static str },
    /// The accent pill (Export); the label is dropped when narrow.
    Primary { icon: &'static str, label: Option<&'static str> },
    /// A tab pill, its close button inside on the right.
    Tab { title: String, selected: bool },
    Add,
    Mode { label: &'static str, selected: bool, enabled: bool },
    /// The zoom slider, at `fraction` of its range.
    Slider { fraction: f64 },
    Percent(String),
    /// A tonal round button (full screen).
    Tonal { icon: &'static str },
    /// The centre lock: tonal when locked, bare when not.
    Lock { locked: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub rect: Rect,
    pub part: Part,
    pub command: Option<Command>,
}

/// What the chrome shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub tabs: Vec<String>,
    pub current: usize,
    pub mode: u8,
    /// Split is offered once the app has it.
    pub split: bool,
    pub zoom: f64,
    pub locked: bool,
    pub sidebar: bool,
}

impl Default for Strip {
    fn default() -> Self {
        Self { tabs: vec!["Untitled".to_owned()], current: 0, mode: 2, split: false, zoom: 100.0, locked: true, sidebar: false }
    }
}

pub fn zoom_fraction(zoom: f64) -> f64 {
    ((zoom - ZOOM_MIN) / (ZOOM_MAX - ZOOM_MIN)).clamp(0.0, 1.0)
}

pub fn zoom_at(fraction: f64) -> f64 {
    (ZOOM_MIN + fraction.clamp(0.0, 1.0) * (ZOOM_MAX - ZOOM_MIN)).round()
}

/// The chrome `width` wide, its first header button `inset` from the left
/// (room for the window's traffic lights). `measure(text)` is a label's
/// width at 14 points.
pub fn layout(width: f64, inset: f64, strip: &Strip, measure: &dyn Fn(&str) -> f64) -> Vec<Item> {
    let mut items = Vec::new();
    let narrow = width < NARROW;
    let button_y = (HEADER - BUTTON.1) / 2.0;

    // The header, left: folders, open folder, open note, save, undo, redo.
    let mut x = inset;
    let push = |items: &mut Vec<Item>, x: &mut f64, width: f64, part: Part, command: Command| {
        items.push(Item { rect: Rect { x: *x, y: button_y, width, height: BUTTON.1 }, part, command: Some(command) });
        *x += width + GAP;
    };
    push(&mut items, &mut x, BUTTON.0, Part::Icon { icon: "SidebarSimple", on: strip.sidebar }, Command::Sidebar);
    push(&mut items, &mut x, BUTTON.0, Part::Icon { icon: "FolderOpen", on: false }, Command::OpenFolder);
    if narrow {
        push(&mut items, &mut x, BUTTON.0, Part::Icon { icon: "File", on: false }, Command::OpenNote);
    } else {
        let label = "Open note";
        let wide = LABEL_PAD * 2.0 + ICON + LABEL_GAP + measure(label).ceil();
        push(&mut items, &mut x, wide, Part::Labeled { icon: "File", label }, Command::OpenNote);
    }
    push(&mut items, &mut x, BUTTON.0, Part::Icon { icon: "FloppyDisk", on: false }, Command::Save);
    push(&mut items, &mut x, BUTTON.0, Part::Icon { icon: "Undo", on: false }, Command::Undo);
    push(&mut items, &mut x, BUTTON.0, Part::Icon { icon: "Redo", on: false }, Command::Redo);

    // The header, right: find, share, more, Export, settings.
    let mut right = width - PAD;
    let back = |items: &mut Vec<Item>, right: &mut f64, width: f64, height: f64, part: Part, command: Command| {
        *right -= width;
        items.push(Item { rect: Rect { x: *right, y: (HEADER - height) / 2.0, width, height }, part, command: Some(command) });
        *right -= GAP;
    };
    back(&mut items, &mut right, BUTTON.0, BUTTON.1, Part::Icon { icon: "GearSix", on: false }, Command::Settings);
    let export = if narrow { None } else { Some("Export") };
    let export_width = match export {
        Some(label) => LABEL_PAD * 2.0 + ICON + LABEL_GAP + measure(label).ceil(),
        None => 44.0,
    };
    back(&mut items, &mut right, export_width, 40.0, Part::Primary { icon: "Export", label: export }, Command::Export);
    back(&mut items, &mut right, BUTTON.0, BUTTON.1, Part::Icon { icon: "More", on: false }, Command::More);
    if !narrow {
        back(&mut items, &mut right, BUTTON.0, BUTTON.1, Part::Icon { icon: "ShareNetwork", on: false }, Command::Share);
    }
    back(&mut items, &mut right, BUTTON.0, BUTTON.1, Part::Icon { icon: "MagnifyingGlass", on: false }, Command::Find);
    // A window too narrow for both sides keeps the right side whole.
    items.retain(|item| item.rect.x >= right + GAP || item.rect.x + item.rect.width <= right);

    // The tab pills, then the add button.
    let top = HEADER;
    let mut x = 16.0;
    for (index, title) in strip.tabs.iter().enumerate() {
        let text = measure(title).ceil().min(TAB_MAX_TITLE);
        let wide = TAB_PAD * 2.0 + text + TAB_CLOSE;
        let pill = Rect { x, y: top + 4.0, width: wide, height: 40.0 };
        items.push(Item { rect: pill, part: Part::Tab { title: title.clone(), selected: index == strip.current }, command: Some(Command::Tab(index)) });
        x += wide + 4.0;
    }
    items.push(Item { rect: Rect { x, y: top + 4.0, width: 40.0, height: 40.0 }, part: Part::Add, command: Some(Command::NewTab) });

    // The mode switcher, and the view controls on the right.
    let top = HEADER + TABS;
    let row_y = top + (MODES - 36.0) / 2.0;
    let mut x = PAD + 4.0;
    for (index, label) in MODE_NAMES.iter().enumerate() {
        let enabled = index < 3 || strip.split;
        let wide = MODE_PAD * 2.0 + measure(label).ceil();
        items.push(Item {
            rect: Rect { x, y: row_y, width: wide, height: 36.0 },
            part: Part::Mode { label, selected: strip.mode as usize == index, enabled },
            command: enabled.then_some(Command::Mode(index as u8)),
        });
        x += wide;
    }
    let mut right = width - PAD;
    let mut view = |items: &mut Vec<Item>, width: f64, part: Part, command: Command| {
        right -= width;
        items.push(Item { rect: Rect { x: right, y: row_y, width, height: 36.0 }, part, command: Some(command) });
        right -= VIEW_GAP;
    };
    view(&mut items, TONAL, Part::Lock { locked: strip.locked }, Command::Lock);
    view(&mut items, TONAL, Part::Tonal { icon: "Fullscreen" }, Command::Fullscreen);
    view(&mut items, PERCENT, Part::Percent(format!("{:.0}%", strip.zoom)), Command::ZoomReset);
    view(&mut items, SLIDER, Part::Slider { fraction: zoom_fraction(strip.zoom) }, Command::Zoom(strip.zoom));
    items
}

/// The control at `(x, y)` (top-left origin), if any.
pub fn hit(items: &[Item], x: f64, y: f64) -> Option<usize> {
    items.iter().position(|item| item.command.is_some() && item.rect.holds(x, y))
}

/// Where a tab dropped at `x` on the strip goes: before the first tab whose
/// middle is right of `x` (GTK's `tab_index_at`), else last.
pub fn drop_index(items: &[Item], x: f64) -> usize {
    let tabs: Vec<&Item> = items.iter().filter(|item| matches!(item.part, Part::Tab { .. })).collect();
    tabs.iter().position(|item| x < item.rect.x + item.rect.width / 2.0).unwrap_or(tabs.len())
}

/// Whether a point (top-left origin) is on the tab strip's band.
pub fn on_strip(y: f64) -> bool {
    (HEADER - 8.0..HEADER + TABS + 8.0).contains(&y)
}

/// A tab's close button: the right end of its pill.
pub fn tab_close(rect: Rect) -> Rect {
    Rect { x: rect.x + rect.width - TAB_CLOSE, y: rect.y, width: TAB_CLOSE, height: rect.height }
}

/// What a click at `x` on an item asks: a tab's close button closes it,
/// the slider takes the zoom under the pointer.
pub fn command_at(item: &Item, x: f64) -> Option<Command> {
    match (&item.part, item.command?) {
        (Part::Tab { .. }, Command::Tab(index)) if tab_close(item.rect).holds(x, item.rect.y + 1.0) => Some(Command::CloseTab(index)),
        (Part::Slider { .. }, _) => Some(Command::Zoom(zoom_at((x - item.rect.x) / item.rect.width))),
        (_, command) => Some(command),
    }
}

// ---- Accessibility -------------------------------------------------------

/// What VoiceOver hears for a control, as GTK's accessible roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    /// A toggle button (the sidebar, the centre lock).
    Toggle,
    /// A tab, or one of the view modes: one of a group, selectable.
    Choice,
    Slider,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Access {
    pub role: Role,
    pub label: String,
    /// A slider's or toggle's value ("150%", on/off), a tab's place.
    pub value: Option<String>,
    pub selected: bool,
    pub enabled: bool,
    pub rect: Rect,
    pub command: Option<Command>,
}

fn command_label(command: Command) -> &'static str {
    match command {
        Command::Sidebar => "Folders and contents",
        Command::OpenFolder => "Open folder",
        Command::OpenNote => "Open note",
        Command::Save => "Save",
        Command::Undo => "Undo",
        Command::Redo => "Redo",
        Command::Find => "Find in note",
        Command::Share => "Share",
        Command::More => "More options",
        Command::Export => "Export",
        Command::Settings => "Settings",
        Command::NewTab => "New tab",
        Command::ZoomReset => "Reset zoom",
        Command::Fullscreen => "Full screen",
        Command::Lock => "Centre lock",
        Command::Tab(_) | Command::CloseTab(_) | Command::DragTab(_) | Command::Mode(_) | Command::Zoom(_) => "",
    }
}

/// The chrome's controls for VoiceOver, in reading order; a tab pill gives
/// two (the tab and its close button).
pub fn accessible(items: &[Item]) -> Vec<Access> {
    let mut out = Vec::new();
    for item in items {
        let base = |role: Role, label: String| Access { role, label, value: None, selected: false, enabled: true, rect: item.rect, command: item.command };
        match (&item.part, item.command) {
            (Part::Tab { title, selected }, Some(Command::Tab(index))) => {
                let edited = title.ends_with('\u{2022}');
                let title = title.trim_end_matches('\u{2022}').trim_end();
                let label = if edited { format!("{title}, edited") } else { title.to_owned() };
                out.push(Access { selected: *selected, ..base(Role::Choice, label) });
                out.push(Access { rect: tab_close(item.rect), command: Some(Command::CloseTab(index)), ..base(Role::Button, format!("Close {title}")) });
            }
            (Part::Mode { label, selected, enabled }, _) => {
                out.push(Access { selected: *selected, enabled: *enabled, ..base(Role::Choice, format!("{label} mode")) });
            }
            (Part::Slider { fraction }, _) => {
                out.push(Access { value: Some(format!("{}%", zoom_at(*fraction))), ..base(Role::Slider, "Zoom".to_owned()) });
            }
            (Part::Percent(text), _) => out.push(Access { value: Some(text.clone()), ..base(Role::Button, "Reset zoom".to_owned()) }),
            (Part::Icon { on, .. }, Some(command @ Command::Sidebar)) => {
                out.push(Access { selected: *on, ..base(Role::Toggle, command_label(command).to_owned()) });
            }
            (Part::Lock { locked }, Some(command)) => out.push(Access { selected: *locked, ..base(Role::Toggle, command_label(command).to_owned()) }),
            (Part::Add, Some(command)) | (Part::Icon { .. } | Part::Labeled { .. } | Part::Primary { .. } | Part::Tonal { .. }, Some(command)) => {
                out.push(base(Role::Button, command_label(command).to_owned()));
            }
            _ => {}
        }
    }
    out
}

// ---- Reading typography (GTK's `fonts` and `reader_layout`) -------------

/// The reading size for a screen `height` points tall: 80/3 at 900, scaled
/// with the height between 0.85 and 2 times.
pub fn reading_size(height: f64) -> f64 {
    let height = if height > 0.0 { height } else { 900.0 };
    80.0 / 3.0 * (height / 900.0).clamp(0.85, 2.0)
}

/// A heading's size (in body ems), the gaps above and below it (in its
/// own ems) and its line height (ems).
pub fn heading(level: u8) -> (f64, f64, f64, f64) {
    match level {
        1 => (2.0, 0.25, 0.67, 1.23),
        2 => (1.5, 1.75, 0.83, 1.23),
        3 => (1.17, 1.75, 1.0, 1.23),
        4 => (1.0, 1.33, 1.33, 1.65),
        5 => (0.83, 1.67, 1.67, 1.65),
        _ => (0.67, 2.33, 2.33, 1.65),
    }
}

/// The side margin for a pane `width` wide whose page takes `percent` of it
/// less a 16-point gutter each side and the scroll bar, never under 240.
pub fn reading_margin(width: f64, percent: f64) -> f64 {
    let page = ((width - 48.0) * percent / 100.0).max(240.0).round();
    ((width - page) / 2.0).floor().max(8.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(text: &str) -> f64 {
        7.5 * text.chars().count() as f64
    }

    #[test]
    fn a_wide_window_shows_every_header_control() {
        let items = layout(1100.0, 78.0, &Strip::default(), &measure);
        let commands: Vec<Command> = items.iter().filter(|item| item.rect.y < HEADER).filter_map(|item| item.command).collect();
        assert_eq!(
            commands,
            [Command::Sidebar, Command::OpenFolder, Command::OpenNote, Command::Save, Command::Undo, Command::Redo, Command::Settings, Command::Export, Command::More, Command::Share, Command::Find]
        );
        let settings = items.iter().find(|item| item.command == Some(Command::Settings)).unwrap();
        assert_eq!(settings.rect.x + settings.rect.width, 1100.0 - 12.0);
        assert!(items.iter().any(|item| item.part == Part::Labeled { icon: "File", label: "Open note" }));
    }

    #[test]
    fn a_narrow_window_drops_labels_and_share() {
        let items = layout(900.0, 78.0, &Strip::default(), &measure);
        assert!(items.iter().all(|item| item.command != Some(Command::Share)));
        assert!(items.iter().any(|item| item.part == Part::Primary { icon: "Export", label: None }));
        assert!(items.iter().any(|item| item.part == Part::Icon { icon: "File", on: false }));
        // Every control is named for VoiceOver; a tab also offers its close button.
        let access = accessible(&items);
        assert!(access.iter().all(|control| !control.label.is_empty()));
        assert!(access.iter().any(|control| control.role == Role::Choice && control.label == "Read mode" && control.selected));
        assert!(access.iter().any(|control| control.command == Some(Command::CloseTab(0))));
        assert!(access.iter().any(|control| control.role == Role::Slider && control.value.as_deref() == Some("100%")));
    }

    #[test]
    fn tabs_close_on_their_right_end_and_split_waits() {
        let strip = Strip { tabs: vec!["a.md".into(), "parity.md".into()], current: 1, ..Strip::default() };
        let items = layout(1100.0, 78.0, &strip, &measure);
        let tab = items.iter().find(|item| item.command == Some(Command::Tab(1))).unwrap();
        // A tab dropped left of the second tab's middle goes before it.
        assert_eq!(drop_index(&items, tab.rect.x + 2.0), 1);
        assert_eq!(drop_index(&items, tab.rect.x + tab.rect.width - 2.0), 2.min(items.iter().filter(|i| matches!(i.part, Part::Tab { .. })).count()));
        assert_eq!(drop_index(&items, 0.0), 0);
        assert!(on_strip(HEADER + 10.0) && !on_strip(HEADER + TABS + 30.0));
        assert_eq!(command_at(tab, tab.rect.x + 5.0), Some(Command::Tab(1)));
        assert_eq!(command_at(tab, tab.rect.x + tab.rect.width - 4.0), Some(Command::CloseTab(1)));
        assert!(matches!(tab.part, Part::Tab { selected: true, .. }));
        let split = items.iter().find(|item| matches!(item.part, Part::Mode { label: "Split", .. })).unwrap();
        assert_eq!(split.command, None);
        let read = items.iter().find(|item| item.command == Some(Command::Mode(2))).unwrap();
        assert!(matches!(read.part, Part::Mode { selected: true, .. }));
        assert_eq!(hit(&items, read.rect.x + 2.0, read.rect.y + 2.0).map(|i| items[i].command), Some(Some(Command::Mode(2))));
    }

    #[test]
    fn the_slider_spans_the_zoom_range() {
        let items = layout(1100.0, 78.0, &Strip::default(), &measure);
        let slider = items.iter().find(|item| matches!(item.part, Part::Slider { .. })).unwrap();
        assert_eq!(command_at(slider, slider.rect.x), Some(Command::Zoom(ZOOM_MIN)));
        assert_eq!(command_at(slider, slider.rect.x + slider.rect.width), Some(Command::Zoom(ZOOM_MAX)));
        assert!((zoom_fraction(100.0) - 60.0 / 260.0).abs() < 1e-9);
        let lock = items.iter().find(|item| item.command == Some(Command::Lock)).unwrap();
        assert_eq!(lock.rect.x + lock.rect.width, 1100.0 - 12.0);
    }

    #[test]
    fn reading_follows_gtk() {
        assert!((reading_size(900.0) - 80.0 / 3.0).abs() < 1e-9);
        assert!((reading_size(500.0) - 80.0 / 3.0 * 0.85).abs() < 1e-9);
        assert!((reading_size(956.0) - 28.33).abs() < 0.01);
        assert_eq!(reading_margin(1100.0, 90.0), 76.0);
        assert_eq!(reading_margin(260.0, 90.0), 10.0);
        assert_eq!(heading(1).0, 2.0);
        assert_eq!(heading(9), heading(6));
    }
}
