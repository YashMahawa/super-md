use crate::session::Reading;
use crate::{
    animation::Playback,
    formulas::Picture,
    read_layout::{self, Spacing, Tile, Typography},
    reader::{self, Preview, Worker},
};
use smd_document::{Block, BlockKind};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::{
    Foundation::RECT as D2DRect,
    Graphics::{
        Direct2D::{Common::*, *},
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        Gdi::HDC as D2DDc,
    },
};
use windows_numerics::{Matrix3x2, Vector2};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Controls::WM_MOUSELEAVE,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
            TRACKMOUSEEVENT, VK_CONTROL,
        },
        WindowsAndMessaging::*,
    },
};

const CLASS: *const u16 = windows_sys::w!("SuperMD.Reader");
/// The open note's folder, for note links' previews (set with the title).
pub static NOTE_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);
/// The link a click followed, read by the window on READER_LINK.
pub static CLICKED_LINK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub const READER_LINK: u32 = WM_APP + 26;
/// An embedded surface (one of Live's rendered blocks, see `embed`) tells
/// the editor it sits in: its content's height in pixels (l), a click that
/// should bring the block's Markdown back, a step deck's button (l: the
/// deck's own offset × 4 + the action + 1) and a picture to open (l). The
/// surface's window is w.
/// The page scrolled (Split follows it while the reader leads).
pub const READER_SCROLLED: u32 = WM_APP + 70;
/// Wheel, key or click input in the reader: it leads Split's scrolling.
pub const READER_INPUT: u32 = WM_APP + 71;
/// A plain click on block `wparam`: Split puts the source caret there.
pub const READER_SOURCE: u32 = WM_APP + 72;
pub const EMBED_HEIGHT: u32 = WM_APP + 60;
pub const EMBED_CLICK: u32 = WM_APP + 61;
pub const EMBED_STEP: u32 = WM_APP + 62;
pub const EMBED_MEDIA: u32 = WM_APP + 63;
/// Room an embedded surface keeps at each side, for the step cards' and
/// callouts' outlines that Read draws just outside the text column.
pub const EMBED_MARGIN: f32 = 12.0;

/// The block an in-note link points at: the equation labelled `eq-x`, or
/// the heading whose slug (or text) matches.
pub(crate) fn anchor_block(blocks: &[Block], fragment: &str) -> Option<usize> {
    let fragment = percent_decode(fragment);
    if fragment.starts_with("eq-") {
        return blocks.iter().position(|block| block.runs.iter().any(|run| run.anchors.iter().any(|anchor| *anchor == fragment)));
    }
    let slug = |text: &str| {
        text.trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { Some(c) } else if c.is_whitespace() { Some('-') } else { None })
            .collect::<String>()
    };
    let wanted = slug(&fragment);
    blocks.iter().position(|block| {
        block.kind == BlockKind::Heading && slug(&block.runs.iter().map(|run| run.text.as_str()).collect::<String>()) == wanted
    })
}

/// The open workspace, as a second place note links may lead.
pub static WORKSPACE_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// The note a link points to, when it is a note inside the linking note's
/// folder or the workspace. Web, mail and anchor links, other schemes,
/// network paths (`\\host\share`, which Windows would answer with the
/// person's credentials) and files that are not notes give `None`, before
/// anything on disk or the network is touched.
pub fn local_note(target: &str) -> Option<std::path::PathBuf> {
    let smd_document::links::Link::Local { path, .. } = smd_document::links::classify(target) else {
        return None;
    };
    let base = NOTE_DIR.lock().ok()?.clone()?;
    let workspace = WORKSPACE_DIR.lock().ok().and_then(|folder| folder.clone());
    note_in(&base, workspace.as_deref(), &path)
}

/// `path` (decoded, `/`-separated) as a note under `base` or `workspace`.
pub(crate) fn note_in(base: &std::path::Path, workspace: Option<&std::path::Path>, path: &str) -> Option<std::path::PathBuf> {
    use smd_document::links::{is_network_path, resolve_local, LocalKind};
    // Opened notes have canonical paths, `\\?\C:\…` on Windows: a local
    // drive, not a network path. `\\?\UNC\…` stays a network path.
    let plain = |folder: &std::path::Path| -> std::path::PathBuf {
        let text = folder.to_string_lossy();
        match text.strip_prefix(r"\\?\") {
            Some(rest) if !rest.starts_with(r"UNC\") && !rest.starts_with("UNC/") => std::path::PathBuf::from(rest),
            _ => folder.to_path_buf(),
        }
    };
    let (base, workspace) = (plain(base), workspace.map(plain));
    let (base, workspace) = (base.as_path(), workspace.as_deref());
    let local = |folder: &std::path::Path| !is_network_path(&folder.to_string_lossy());
    if !local(base) || is_network_path(path) {
        return None;
    }
    let mut path = path.to_owned();
    if std::path::Path::new(&path).extension().is_none() {
        path.push_str(".md");
    }
    let mut roots = vec![base];
    roots.extend(workspace.filter(|folder| local(folder)));
    match resolve_local(base, &path, &roots)? {
        (file, LocalKind::Note) => Some(file),
        _ => None,
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A note link's preview: its name and opening text, as GTK's link preview;
/// a web link shows its address.
fn link_preview(target: &str) -> String {
    let Some(file) = local_note(target) else {
        return target.to_owned();
    };
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut text = String::new();
    if let Ok(mut handle) = std::fs::File::open(&file) {
        use std::io::Read;
        let mut bytes = vec![0; 16 * 1024];
        let read = handle.read(&mut bytes).unwrap_or(0);
        text = String::from_utf8_lossy(&bytes[..read]).into_owned();
    }
    let mut lines = text.lines().map(str::trim);
    // Skip front matter.
    let mut body: Vec<&str> = Vec::new();
    let mut in_front = false;
    for (index, line) in lines.by_ref().enumerate() {
        if index == 0 && line == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            in_front = line != "---";
            continue;
        }
        if !line.is_empty() && !line.starts_with('#') {
            body.push(line);
        }
        if body.iter().map(|line| line.len()).sum::<usize>() > 220 {
            break;
        }
    }
    let excerpt: String = body.join(" ").chars().take(220).collect();
    if excerpt.is_empty() { name } else { format!("{name}\r\n{excerpt}") }
}
const BITMAP_LIMIT: usize = 16 * 1024 * 1024;
/// Typeset formulas and pictures kept off screen, so scrolling back never
/// typesets twice; the farthest go first past this.
const PICTURE_BUDGET: usize = 24 * 1024 * 1024;
/// Screens prepared ahead in the scroll direction (behind: a third).
const AHEAD: f32 = 1.5;
const VISUAL_BATCH: usize = 24;
const ANIMATION_TIMER: usize = 1;
const SCROLLBAR_TIMER: usize = 2;
const COPIED_TIMER: usize = 3;
const TOAST_TIMER: usize = 4;
/// A zoom has settled: typeset pictures again if they would blur.
const SHARPEN_TIMER: usize = 5;
/// How long a code block's copy button shows its check.
const COPIED_MS: u32 = 1400;
const SCROLLBAR_HOLD_MS: u64 = 700;
const SCROLLBAR_FADE_MS: u64 = 220;
const SCROLLBAR_ZONE: f32 = 16.0;
const SCROLLBAR_INSET: f32 = 2.0;
const SCROLLBAR_MIN: f32 = 48.0;
const MAX_ANIMATIONS: usize = 4;
const STEP_FULLSCREEN: &str = include_str!("../../icons/Fullscreen.svg");

#[derive(Clone, Copy, PartialEq)]
pub struct Colors {
    pub background: u32,
    pub text: u32,
    pub surface: u32,
    pub accent: u32,
    pub outline: u32,
    /// On-surface-variant: muted text, task box borders.
    pub muted: u32,
    /// Ink on the accent: a done task's check.
    pub on_accent: u32,
    pub callout_surface: u32,
    /// The palette's pattern or the Lazy Sunday cats behind the text.
    pub backdrop: crate::accents::Backdrop,
}

/// Settings › Reading › Touchpad scroll speed, in percent.
/// Settings › Re-fit the page when zoomed out (off: zoom magnifies like a PDF).
pub static REFIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub static TOUCHPAD_SPEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Anchor {
    block: usize,
    offset: f32,
}

impl Default for Anchor {
    fn default() -> Self {
        Self {
            block: 0,
            offset: -22.0,
        }
    }
}

struct Table {
    rows: Range<usize>,
    columns: Option<Vec<f32>>,
    picture_widths: Vec<f32>,
}

struct Bitmap {
    _picture: Arc<Picture>,
    image: ID2D1Bitmap,
    bytes: usize,
}

struct AnimatedBitmap {
    _picture: Arc<Picture>,
    playback: Option<Playback>,
    bitmap: Option<ID2D1Bitmap>,
}

struct Surface {
    // The tile layouts holding the private font collection drop before Typography.
    tiles: HashMap<usize, Tile>,
    typography: Typography,
    factory: ID2D1Factory,
    target: Option<ID2D1RenderTarget>,
    /// The GPU target, when the system gives one: presented in step with the
    /// display, so scrolling runs at the monitor's own refresh rate.
    gpu: Option<ID2D1HwndRenderTarget>,
    /// Where a wheel or key scroll is gliding to.
    glide: Option<f32>,
    /// Which way reading is going: +1 down, -1 up.
    heading: f32,
    last_scroll: f32,
    /// Presenter: grow the slide to fill the screen once it is laid out.
    fit: bool,
    /// The last frame of a glide.
    glide_frame: Option<Instant>,
    /// The Lazy Sunday picture on the current target, uploaded once.
    cats: Option<ID2D1Bitmap>,
    bitmaps: HashMap<usize, Bitmap>,
    animations: HashMap<usize, AnimatedBitmap>,
    animation_damage: RECT,
    worker: Worker,
    blocks: Arc<[Block]>,
    pictures: HashMap<usize, reader::Pictures>,
    pending: bool,
    loading: bool,
    colors: Colors,
    installed_colors: Colors,
    heights: Vec<f32>,
    spacing: Vec<Spacing>,
    offsets: Vec<f32>,
    decorations: Vec<Option<usize>>,
    callouts: Vec<Range<usize>>,
    callout_icons: HashMap<&'static str, Vec<ID2D1PathGeometry>>,
    table_at: Vec<Option<usize>>,
    tables: Vec<Table>,
    horizontal: HashMap<usize, f32>,
    active_wide: Option<usize>,
    highlight: Range<usize>,
    source_position: Option<usize>,
    selection: Option<((usize, u32), (usize, u32))>,
    search: Option<(usize, Range<u32>)>,
    /// Every match of the current find, sorted by block, for a quieter wash.
    search_all: Vec<(usize, Range<u32>)>,
    dragging: bool,
    /// The button went down on the page's text (not a control).
    pressed_text: bool,
    /// The control (block, part) Tab put the focus ring on.
    focus: Option<(usize, u32)>,
    hovered_link: Option<String>,
    link_tip: HWND,
    source_blocks: Vec<(usize, usize)>,
    media_offsets: Vec<usize>,
    step_controls: BTreeMap<usize, crate::projection::StepControl>,
    /// Code blocks folded to their header row.
    collapsed: HashSet<usize>,
    /// `<details>` sections (by order in the note) flipped from their
    /// default, and the blocks closed sections hide.
    details_toggled: HashSet<usize>,
    folding: crate::projection::Folding,
    /// The code block whose copy button shows "Copied".
    copied: Option<usize>,
    /// A brief note at the foot of the reader, such as "Copied".
    toast: Option<String>,
    zoom: f32,
    center_lock: bool,
    center_media: bool,
    horizontal_pan: f32,
    dpi: f32,
    viewport: [f32; 2],
    scroll: f32,
    scrollbar_activity: Option<Instant>,
    fade_scrollbar: bool,
    reduce_motion: bool,
    scrollbar_drag: Option<f32>,
    /// The zoom the page was last laid out for: 1 (PDF-like magnification)
    /// unless "Re-fit the page when zoomed out" is on and zoom is below 1.
    layout_zoom: f32,
    scrollbar_hover: bool,
    restore: Anchor,
    wheel: f32,
    /// Drawn inside Live's editor: no page margins, scrolling or backdrop,
    /// as tall as its content (reported to the editor in pixels).
    embedded: bool,
    reported: i32,
}

impl Surface {
    unsafe fn new(hwnd: HWND, colors: Colors) -> windows::core::Result<Self> {
        Ok(Self {
            tiles: HashMap::new(),
            typography: Typography::new()?,
            factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            target: None,
            gpu: None,
            glide: None,
            glide_frame: None,
            heading: 1.0,
            last_scroll: 0.0,
            fit: false,
            cats: None,
            bitmaps: HashMap::new(),
            animations: HashMap::new(),
            animation_damage: RECT::default(),
            worker: Worker::new(hwnd as usize),
            blocks: Arc::from([]),
            pictures: HashMap::new(),
            pending: false,
            loading: false,
            colors,
            installed_colors: colors,
            heights: Vec::new(),
            spacing: Vec::new(),
            offsets: vec![0.0],
            decorations: Vec::new(),
            callouts: Vec::new(),
            callout_icons: HashMap::new(),
            table_at: Vec::new(),
            tables: Vec::new(),
            horizontal: HashMap::new(),
            active_wide: None,
            highlight: 0..0,
            source_position: None,
            selection: None,
            search: None,
            search_all: Vec::new(),
            dragging: false,
            pressed_text: false,
            focus: None,
            hovered_link: None,
            link_tip: null_mut(),
            source_blocks: Vec::new(),
            media_offsets: Vec::new(),
            step_controls: BTreeMap::new(),
            collapsed: HashSet::new(),
            details_toggled: HashSet::new(),
            folding: crate::projection::Folding { hidden: Vec::new(), summaries: Vec::new() },
            copied: None,
            toast: None,
            zoom: 1.0,
            center_lock: true,
            center_media: false,
            horizontal_pan: 0.0,
            dpi: 96.0,
            viewport: [0.0; 2],
            scroll: 0.0,
            scrollbar_activity: None,
            fade_scrollbar: system_motion_enabled(),
            reduce_motion: false,
            scrollbar_drag: None,
            layout_zoom: 1.0,
            scrollbar_hover: false,
            restore: Anchor::default(),
            wheel: 0.0,
            embedded: false,
            reported: 0,
        })
    }

    fn anchor(&self) -> Anchor {
        let block = self.block_at(self.scroll);
        Anchor {
            block,
            offset: self.scroll - self.offsets[block],
        }
    }

    fn restore(&mut self, anchor: Anchor) {
        let block = anchor.block.min(self.heights.len().saturating_sub(1));
        let offset = if block == anchor.block {
            anchor
                .offset
                .min((self.heights.get(block).copied().unwrap_or(1.0) - 1.0).max(0.0))
        } else {
            0.0
        };
        self.glide = None;
        self.scroll = (self.offsets[block] + offset).clamp(0.0, self.max_scroll());
    }

    fn block_at(&self, y: f32) -> usize {
        self.offsets
            .partition_point(|offset| *offset <= y)
            .saturating_sub(1)
            .min(self.heights.len().saturating_sub(1))
    }

    fn max_scroll(&self) -> f32 {
        if self.embedded {
            return 0.0;
        }
        (self.offsets.last().copied().unwrap_or(0.0) + 32.0 - self.view_height()).max(0.0)
    }

    fn view_height(&self) -> f32 {
        self.viewport[1] / self.zoom
    }

    fn pan_limit(&self) -> f32 {
        (self.viewport[0] * (self.zoom - 1.0) * 0.5).max(0.0)
    }

    fn layout_width(&self) -> f32 {
        self.viewport[0] / self.layout_zoom
    }

    fn view_x_origin(&self) -> f32 {
        let centered = (self.viewport[0] - self.layout_width() * self.zoom) * 0.5;
        centered
            - self
                .horizontal_pan
                .clamp(-self.pan_limit(), self.pan_limit())
    }

    fn view_y_origin(&self) -> f32 {
        if self.center_media {
            let height = self.offsets.last().copied().unwrap_or(0.0) + 22.0;
            (self.viewport[1] - height * self.zoom).max(0.0) * 0.5
        } else {
            0.0
        }
    }

    fn page_point(&self, x: f32, y: f32) -> (f32, f32) {
        (
            (x - self.view_x_origin()) / self.zoom,
            (y - self.view_y_origin()) / self.zoom,
        )
    }

    fn pan(&mut self, distance: f32) {
        if !self.center_lock {
            self.horizontal_pan =
                (self.horizontal_pan + distance).clamp(-self.pan_limit(), self.pan_limit());
        }
    }

    /// Blocks to prepare: `behind` screens back, more ahead the way the
    /// reader is going, so formulas are ready before they scroll in.
    fn ahead(&self, behind: f32) -> Range<usize> {
        if self.embedded {
            return 0..self.blocks.len();
        }
        let view = self.view_height();
        let (up, down) = if self.heading < 0.0 {
            (view * AHEAD, view * behind)
        } else {
            (view * behind, view * AHEAD)
        };
        let start = self.block_at(self.scroll - up);
        let end = (self.block_at(self.scroll + view + down) + 1).min(self.blocks.len());
        start..end
    }

    fn range(&self, extra: f32) -> Range<usize> {
        if self.embedded {
            return 0..self.blocks.len();
        }
        let start = self.block_at(self.scroll - extra);
        let end =
            (self.block_at(self.scroll + self.view_height() + extra) + 1).min(self.blocks.len());
        start..end
    }

    fn column(&self) -> (f32, f32) {
        let width = self.layout_width();
        if self.embedded {
            return (EMBED_MARGIN, (width - 2.0 * EMBED_MARGIN).max(1.0));
        }
        let column = ((width - 48.0) * self.typography.reading.width as f32 / 100.0)
            .max(240.0)
            .min((width - 16.0).max(1.0));
        let left = ((width - column) / 2.0).floor();
        (left, (width - 2.0 * left).max(1.0))
    }

    fn block_width(&self, tile: &Tile, left: f32, width: f32) -> (f32, f32) {
        if self.zoom >= 1.0 || tile.overflow == 0.0 {
            return (width, tile.overflow);
        }
        let content = width + tile.overflow;
        let edge = (self.viewport[0] - 12.0 - self.view_x_origin()) / self.zoom;
        let visible = (edge - left).clamp(width, content);
        (visible, content - visible)
    }

    fn rebuild_offsets(&mut self) {
        self.offsets.clear();
        let mut y = if self.embedded { 0.0 } else { 22.0 };
        self.offsets.push(y);
        for height in &self.heights {
            y += *height;
            self.offsets.push(y);
        }
    }

    fn reset_layout(&mut self, anchor: Anchor) {
        self.tiles.clear();
        let width = self.column().1;
        let zoom = 1.0;
        let hidden = &self.folding.hidden;
        self.heights = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                if hidden.get(index).copied().unwrap_or(false) {
                    return 0.0;
                }
                estimate(block, width, zoom)
            })
            .collect();
        for table in &mut self.tables {
            table.columns = None;
        }
        self.rebuild_offsets();
        self.restore(anchor);
    }

    /// Open or close `<details>` section `number`: the blocks it shows or
    /// hides are laid out again around the reading position.
    fn toggle_details(&mut self, number: usize) {
        let anchor = self.anchor();
        if !self.details_toggled.remove(&number) {
            self.details_toggled.insert(number);
        }
        let folding = crate::projection::details_folding(&self.blocks, &self.details_toggled);
        let width = self.column().1;
        for index in 0..self.blocks.len() {
            let was = self.folding.hidden.get(index).copied().unwrap_or(false);
            if was != folding.hidden[index] || folding.summaries[index] != self.folding.summaries.get(index).copied().flatten() {
                self.tiles.remove(&index);
                self.heights[index] = if folding.hidden[index] { 0.0 } else { estimate(&self.blocks[index], width, 1.0) };
            }
        }
        self.folding = folding;
        self.rebuild_offsets();
        self.restore(anchor);
    }

    fn install(
        &mut self,
        blocks: Arc<[Block]>,
        anchors: Vec<(usize, usize)>,
        controls: BTreeMap<usize, crate::projection::StepControl>,
    ) {
        self.step_controls = controls;
        // Shaped blocks the edit left alone keep their layouts (new index, old index).
        let mut carried: Vec<(usize, usize)> = Vec::new();
        if self.installed_colors == self.colors {
            // Shared block offsets can shift when source text is inserted above
            // the viewport. Preserve paint and the scroll anchor around the edit.
            let same = |old: &Block, new: &Block| {
                old.kind == new.kind
                    && old.level == new.level
                    && old.language == new.language
                    && old.quote_depth == new.quote_depth
                    && old.list_depth == new.list_depth
                    && old.table_header == new.table_header
                    && old.runs == new.runs
            };
            let prefix = self
                .blocks
                .iter()
                .zip(blocks.iter())
                .take_while(|(a, b)| same(a, b))
                .count();
            let suffix = self.blocks[prefix..]
                .iter()
                .rev()
                .zip(blocks[prefix..].iter().rev())
                .take_while(|(a, b)| same(a, b))
                .count();
            let shift = |index: usize| {
                if index < prefix {
                    Some(index)
                } else if suffix != 0 && index >= self.blocks.len() - suffix {
                    Some(index - (self.blocks.len() - suffix) + (blocks.len() - suffix))
                } else {
                    None
                }
            };
            self.restore.block = shift(self.restore.block).unwrap_or(self.restore.block);
            carried = crate::split_sync::carried(self.blocks.len(), blocks.len(), prefix, suffix);
            self.pictures = std::mem::take(&mut self.pictures)
                .into_iter()
                .filter_map(|(index, pictures)| Some((shift(index)?, pictures)))
                .collect();
            self.horizontal = std::mem::take(&mut self.horizontal)
                .into_iter()
                .filter_map(|(index, scroll)| Some((shift(index)?, scroll)))
                .collect();
        } else {
            self.pictures.clear();
            self.bitmaps.clear();
            self.animations.clear();
            self.horizontal.clear();
        }
        self.installed_colors = self.colors;
        let old_spacing = std::mem::take(&mut self.spacing);
        let old_decorations = std::mem::take(&mut self.decorations);
        let old_hidden = std::mem::take(&mut self.folding.hidden);
        let old_collapsed = self.collapsed.clone();
        // Folds, open `<details>` and the focused control survive the
        // re-render (a Python cell's output, an edit in Split).
        let old_ids = crate::projection::identities(&self.blocks);
        let new_ids = crate::projection::identities(&blocks);
        let (collapsed, details_toggled) = crate::projection::carry_folds(
            &self.blocks,
            &old_ids,
            &self.collapsed,
            &self.details_toggled,
            &blocks,
            &new_ids,
        );
        self.collapsed = collapsed;
        self.details_toggled = details_toggled;
        let focus = self.focus.and_then(|(index, part)| {
            let id = old_ids.get(index)?;
            Some((new_ids.iter().position(|new| new == id)?, part))
        });
        let old_tables = std::mem::take(&mut self.table_at);
        let mut old_tiles = std::mem::take(&mut self.tiles);
        let old_heights = std::mem::take(&mut self.heights);
        self.blocks = blocks;
        let mut media = 0;
        self.media_offsets = self
            .blocks
            .iter()
            .map(|block| {
                let start = media;
                media += usize::from(is_diagram(block))
                    + block
                        .runs
                        .iter()
                        .filter(|run| {
                            run.kind == smd_document::RunKind::Image && run.target.is_some()
                        })
                        .count();
                start
            })
            .collect();
        self.tables.clear();
        self.table_at = vec![None; self.blocks.len()];
        self.decorations.clear();
        self.callouts.clear();
        self.source_blocks = anchors;
        let mut callout = None;
        let mut index = 0;
        while index < self.blocks.len() {
            let block = &self.blocks[index];
            if block.kind == BlockKind::TableRow {
                let start = index;
                index += 1;
                while self
                    .blocks
                    .get(index)
                    .is_some_and(|row| row.kind == BlockKind::TableRow && !row.table_header)
                {
                    index += 1;
                }
                self.table_at[start..index].fill(Some(self.tables.len()));
                self.tables.push(Table {
                    rows: start..index,
                    columns: None,
                    picture_widths: Vec::new(),
                });
            } else {
                index += 1;
            }
            for position in self.decorations.len()..index {
                let block = &self.blocks[position];
                if let (Some(table), Some(pictures)) =
                    (self.table_at[position], self.pictures.get(&position))
                {
                    crate::read_layout::widen_picture_columns(
                        block,
                        pictures,
                        &mut self.tables[table].picture_widths,
                    );
                }
                if block.callout_start.is_some() {
                    callout = Some(self.callouts.len());
                    self.callouts.push(position..position + 1);
                }
                self.decorations.push(callout);
                if let Some(slot) = callout {
                    self.callouts[slot].end = position + 1;
                }
                if block.callout_end {
                    callout = None;
                }
            }
        }
        self.spacing =
            read_layout::spacing(&self.blocks, &self.decorations, self.typography.reading);
        self.folding = crate::projection::details_folding(&self.blocks, &self.details_toggled);
        self.update_highlight();
        self.selection = None;
        self.focus = focus;
        self.search = None;
        self.search_all.clear();
        self.active_wide = None;
        self.reset_layout(self.restore);
        // A typing pause re-renders the note: keep the shaped tiles of
        // blocks laid out exactly as before, so only the edited ones shape
        // again and the page does not reflow from estimates.
        let mut kept = false;
        for (new, old) in carried {
            let same = old_spacing.get(old) == self.spacing.get(new)
                && old_decorations.get(old).is_some_and(|slot| slot.is_none())
                && self.decorations.get(new).is_some_and(|slot| slot.is_none())
                && old_tables.get(old).is_some_and(|table| table.is_none())
                && self.table_at.get(new).is_some_and(|table| table.is_none())
                && !old_hidden.get(old).copied().unwrap_or(false)
                && !self.folding.hidden.get(new).copied().unwrap_or(false)
                && old_collapsed.contains(&old) == self.collapsed.contains(&new);
            if !same {
                continue;
            }
            if let (Some(tile), Some(height)) = (old_tiles.remove(&old), old_heights.get(old)) {
                self.heights[new] = *height;
                self.tiles.insert(new, tile);
                kept = true;
            }
        }
        if kept {
            self.rebuild_offsets();
            self.restore(self.restore);
        }
        self.follow_source();
    }

    fn update_highlight(&mut self) {
        self.highlight = self
            .source_position
            .and_then(|position| {
                let after = self
                    .source_blocks
                    .partition_point(|(offset, _)| *offset <= position);
                let start = self.source_blocks.get(after.checked_sub(1)?)?.1;
                let end = self
                    .source_blocks
                    .get(after)
                    .map_or(self.blocks.len(), |entry| entry.1);
                Some(start..end.max(start + 1))
            })
            .unwrap_or(0..0);
    }

    fn follow_source(&mut self) {
        let Some(top) = self
            .offsets
            .get(self.highlight.start)
            .copied()
            .filter(|_| !self.highlight.is_empty())
        else {
            return;
        };
        let bottom = self.offsets.get(self.highlight.end).copied().unwrap_or(top);
        if bottom <= self.scroll || top >= self.scroll + self.view_height() {
            self.glide = None;
            self.scroll = (top - 24.0).clamp(0.0, self.max_scroll());
        }
    }

    unsafe fn prepare(&mut self) {
        let anchor = self.anchor();
        // A glide (Home, Page Up, the wheel) keeps going through the reflow.
        let glide = self.glide;
        // Estimates make scrollbar jumps independent of document length. As
        // tiles are shaped, keep the leading block anchored through reflow.
        for _ in 0..3 {
            let range = self.range(self.view_height() * 0.35);
            let width = self.column().1;
            let mut changed = false;
            for index in range {
                if self.tiles.contains_key(&index) {
                    continue;
                }
                let columns =
                    if let Some(table) = self.table_at[index].map(|slot| &mut self.tables[slot]) {
                        if table.columns.is_none() {
                            // Sample the header and a bounded set of rows. Far-off
                            // tables do not create DirectWrite layouts on launch.
                            let rows = table.rows.clone().take(40);
                            table.columns = self
                                .typography
                                .columns(
                                    rows.map(|row| (&self.blocks[row], self.pictures.get(&row))),
                                    &table.picture_widths,
                                    width,
                                    1.0,
                                )
                                .ok();
                        }
                        table.columns.as_deref()
                    } else {
                        None
                    };
                // A folded callout keeps only its title row; it takes the
                // closing margin of the box's last block.
                let fold = self.decorations[index]
                    .map(|slot| self.callouts[slot].clone())
                    .filter(|group| {
                        self.blocks[group.start].callout_fold.is_some()
                            && self.collapsed.contains(&group.start)
                    });
                let closed = self.folding.hidden.get(index).copied().unwrap_or(false);
                if closed || fold.as_ref().is_some_and(|group| group.start != index) {
                    changed |= self.heights[index].abs() > 0.01;
                    self.heights[index] = 0.0;
                    self.tiles.insert(index, read_layout::Tile::hidden());
                    continue;
                }
                let mut spacing = self.spacing[index];
                if let Some(group) = &fold {
                    spacing.below = self.spacing[group.end - 1].below;
                }
                if let Ok(tile) = self.typography.block(
                    &self.blocks[index],
                    self.pictures.get(&index),
                    width,
                    1.0,
                    spacing,
                    self.decorations[index].is_some(),
                    columns,
                    self.collapsed.contains(&index),
                    self.folding.summaries.get(index).copied().flatten().map(|(_, open)| open),
                ) {
                    changed |= (self.heights[index] - tile.height).abs() > 0.01;
                    self.heights[index] = tile.height;
                    self.tiles.insert(index, tile);
                }
            }
            if !changed {
                break;
            }
            self.rebuild_offsets();
            self.restore(anchor);
            self.glide = glide.map(|to| to.clamp(0.0, self.max_scroll()));
        }
        let keep = self.ahead(0.55);
        self.tiles.retain(|index, _| keep.contains(index));
        self.trim_pictures();
        let visible = self.range(0.0);
        let onscreen: HashSet<_> = visible
            .clone()
            .filter_map(|index| self.tiles.get(&index))
            .flat_map(|tile| &tile.lines)
            .flat_map(|line| &line.graphics)
            .map(|graphic| picture_key(&graphic.picture))
            .collect();
        self.bitmaps.retain(|key, _| onscreen.contains(key));
        self.animations.retain(|key, _| onscreen.contains(key));
        self.request_visuals(visible);
    }

    /// Tell the formula worker how wide the column is, in engine points, in
    /// 40-point steps so a resize typesets each formula once per step.
    fn track_wrap_width(&mut self) {
        use std::sync::atomic::Ordering;
        if !crate::formulas::BREAK_EQUATIONS.load(Ordering::Relaxed) {
            return;
        }
        // Drawn width = engine points × 1.19 × reading size / 18.
        let per_point = 1.19 * self.typography.reading.size as f32 / 18.0;
        let points = (self.column().1 / per_point.max(0.1)) as u32 / 40 * 40;
        if crate::formulas::WRAP_POINTS.swap(points, Ordering::Relaxed) != points {
            self.pictures.clear();
            self.bitmaps.clear();
            self.pending = false;
        }
    }

    /// Keep typeset pictures within budget, dropping the farthest first.
    fn trim_pictures(&mut self) {
        let bytes = |pictures: &reader::Pictures| {
            pictures
                .images
                .values()
                .map(|p| p.png.len() + 256)
                .sum::<usize>()
        };
        let mut total: usize = self.pictures.values().map(bytes).sum();
        if total <= PICTURE_BUDGET {
            return;
        }
        let visible = self.range(0.0);
        let centre = (visible.start + visible.end) / 2;
        let mut far: Vec<usize> = self
            .pictures
            .keys()
            .copied()
            .filter(|index| !visible.contains(index))
            .collect();
        far.sort_by_key(|index| std::cmp::Reverse(index.abs_diff(centre)));
        for index in far {
            if total <= PICTURE_BUDGET {
                break;
            }
            if let Some(pictures) = self.pictures.remove(&index) {
                total -= bytes(&pictures);
                self.tiles.remove(&index);
            }
        }
    }

    /// Presenter slides grow to fill the screen, capped, once every block
    /// and picture is laid out; a slide taller than the screen scrolls.
    fn fit_slide(&mut self) {
        if !self.fit || self.loading || self.pending || self.blocks.is_empty() {
            return;
        }
        if self.tiles.len() < self.blocks.len()
            || (0..self.blocks.len()).any(|index| {
                reader::has_visuals(&self.blocks[index]) && !self.pictures.contains_key(&index)
            })
        {
            return;
        }
        self.fit = false;
        let content = *self.offsets.last().unwrap_or(&0.0);
        if content <= 0.0 {
            return;
        }
        let (_, column) = self.column();
        let centre = column / 2.0;
        let extent = self
            .tiles
            .values()
            .flat_map(|tile| tile.lines.iter())
            .map(|line| {
                (line.x - centre)
                    .abs()
                    .max((line.x + line.width - centre).abs())
            })
            .fold(1.0_f32, f32::max);
        let tall = self.viewport[1] * 0.92 / content;
        let wide = (self.viewport[0] / 2.0 - 24.0) / extent;
        let zoom = tall.min(wide).clamp(1.0, 1.6);
        if zoom > 1.01 {
            self.zoom = zoom;
            self.scroll = 0.0;
        }
    }

    fn request_visuals(&mut self, visible: Range<usize>) {
        if self.pending || self.loading {
            return;
        }
        let mut missing = self.ahead(0.35).filter(|index| {
            reader::has_visuals(&self.blocks[*index]) && !self.pictures.contains_key(index)
        });
        let first = visible
            .clone()
            .find(|index| {
                reader::has_visuals(&self.blocks[*index]) && !self.pictures.contains_key(index)
            })
            .or_else(|| missing.next());
        if let Some(first) = first {
            let end = (first + VISUAL_BATCH).min(self.ahead(0.35).end);
            self.worker.paint(first..end);
            self.pending = true;
        }
    }

    fn accept_visuals(&mut self, visuals: reader::Visuals) {
        self.pending = false;
        let keep = self.ahead(0.55);
        for (index, pictures) in visuals {
            if !keep.contains(&index) {
                continue;
            }
            // Retain already measured table widths so scrolling past a row
            // keeps all rows aligned. Widen columns when a new formula needs it.
            if let Some(table) = self.table_at[index].map(|slot| &mut self.tables[slot]) {
                if crate::read_layout::widen_picture_columns(
                    &self.blocks[index],
                    &pictures,
                    &mut table.picture_widths,
                ) {
                    table.columns = None;
                    self.tiles.retain(|row, _| !table.rows.contains(row));
                }
            }
            self.tiles.remove(&index);
            self.pictures.insert(index, pictures);
        }
    }

    unsafe fn target(
        &mut self,
        hwnd: HWND,
        hdc: HDC,
        client: RECT,
        rect: RECT,
    ) -> windows::core::Result<ID2D1RenderTarget> {
        let size = D2D_SIZE_U {
            width: client.right.max(1) as u32,
            height: client.bottom.max(1) as u32,
        };
        if let Some(gpu) = &self.gpu {
            let current = gpu.GetPixelSize();
            if current.width != size.width || current.height != size.height {
                gpu.Resize(&size)?;
            }
        }
        if let Some(target) = &self.target {
            if self.gpu.is_none() {
                target
                    .cast::<ID2D1DCRenderTarget>()?
                    .BindDC(D2DDc(hdc), &rect_d2d(rect))?;
            }
            return Ok(target.clone());
        }
        let properties = |kind| D2D1_RENDER_TARGET_PROPERTIES {
            r#type: kind,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.dpi,
            dpiY: self.dpi,
            ..Default::default()
        };
        let gpu = if std::env::var_os("REZE_SOFTWARE_RENDER").is_none() {
            self.factory
                .CreateHwndRenderTarget(
                    &properties(D2D1_RENDER_TARGET_TYPE_HARDWARE),
                    &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                        hwnd: windows::Win32::Foundation::HWND(hwnd as _),
                        pixelSize: size,
                        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                    },
                )
                .ok()
        } else {
            None
        };
        let target: ID2D1RenderTarget = match &gpu {
            Some(gpu) => gpu.cast()?,
            None => {
                let target = self
                    .factory
                    .CreateDCRenderTarget(&properties(D2D1_RENDER_TARGET_TYPE_SOFTWARE))?;
                target.BindDC(D2DDc(hdc), &rect_d2d(rect))?;
                target.cast()?
            }
        };
        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        if let Some(rendering) = self.typography.rendering() {
            target.SetTextRenderingParams(rendering);
        }
        self.gpu = gpu;
        self.target = Some(target.clone());
        Ok(target)
    }

    /// Glide toward `to`: frame-rate independent easing, so a 60 Hz panel and
    /// a 240 Hz one take the same time and the faster one just shows more frames.
    fn glide_to(&mut self, to: f32) {
        let to = to.clamp(0.0, self.max_scroll());
        if self.reduce_motion {
            self.scroll = to;
            self.glide = None;
            return;
        }
        if self.glide.is_none() {
            self.glide_frame = Some(Instant::now());
        }
        self.glide = Some(to);
    }

    /// Where scrolling is heading: the glide's end, or where it is now.
    fn scroll_goal(&self) -> f32 {
        self.glide.unwrap_or(self.scroll)
    }

    fn advance_glide(&mut self, now: Instant) {
        let Some(to) = self.glide else { return };
        let to = to.min(self.max_scroll());
        let dt = self
            .glide_frame
            .map_or(0.0, |last| {
                now.saturating_duration_since(last).as_secs_f32()
            })
            .min(0.05);
        self.glide_frame = Some(now);
        // About 140 ms to settle, like a browser's smooth wheel.
        let step = 1.0 - (-dt * 24.0).exp();
        self.scroll += (to - self.scroll) * step;
        if (to - self.scroll).abs() < 0.35 {
            self.scroll = to;
            self.glide = None;
            self.glide_frame = None;
        }
    }

    unsafe fn paint(
        &mut self,
        hwnd: HWND,
        hdc: HDC,
        rect: RECT,
        damage: RECT,
    ) -> windows::core::Result<()> {
        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let scale = 96.0 / dpi;
        let viewport = [rect.right as f32 * scale, rect.bottom as f32 * scale];
        if dpi != self.dpi || viewport[0] != self.viewport[0] {
            let anchor = self.anchor();
            if dpi != self.dpi {
                // A new monitor: the text follows its size.
                let reading = self
                    .typography
                    .reading
                    .sized(logical_height(hwnd))
                    .normalized();
                if reading != self.typography.reading {
                    self.typography.reading = reading;
                    self.spacing = read_layout::spacing(&self.blocks, &self.decorations, reading);
                }
                self.target = None;
                self.gpu = None;
                self.cats = None;
                self.bitmaps.clear();
                self.animations.clear();
            }
            self.dpi = dpi;
            self.viewport = viewport;
            self.reset_layout(anchor);
        }
        self.viewport = viewport;
        self.advance_glide(Instant::now());
        self.scroll = self.scroll.min(self.max_scroll());
        if (self.scroll - self.last_scroll).abs() > 0.5 {
            self.heading = (self.scroll - self.last_scroll).signum();
            self.last_scroll = self.scroll;
            if !self.embedded {
                PostMessageW(GetParent(hwnd), READER_SCROLLED, 0, 0);
            }
        }
        self.track_wrap_width();
        self.prepare();
        self.fit_slide();
        if self.embedded && !self.loading {
            let height = (self.offsets.last().copied().unwrap_or(0.0) * dpi / 96.0).ceil() as i32;
            if height != self.reported {
                self.reported = height;
                PostMessageW(GetParent(hwnd), EMBED_HEIGHT, hwnd as usize, height as isize);
            }
        }
        let target = self.target(hwnd, hdc, rect, damage)?;
        // The GPU target is the whole window: draw all of it.
        let damage = if self.gpu.is_some() { rect } else { damage };
        let canvas = ink(self.colors.background);
        let text = target.CreateSolidColorBrush(&ink(self.colors.text), None)?;
        let surface = target.CreateSolidColorBrush(&ink(self.colors.surface), None)?;
        let accent = target.CreateSolidColorBrush(&ink(self.colors.accent), None)?;
        // On-surface-variant: task boxes' borders and done tasks' text.
        let muted = target.CreateSolidColorBrush(&ink(self.colors.muted), None)?;
        let border = target.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                a: 0.24,
                ..ink(self.colors.text)
            },
            None,
        )?;
        let tint = D2D1_COLOR_F {
            a: 0.16,
            ..ink(self.colors.accent)
        };
        let highlight = target.CreateSolidColorBrush(&tint, None)?;
        let selection = target.CreateSolidColorBrush(&D2D1_COLOR_F { a: 0.34, ..tint }, None)?;
        let others = target.CreateSolidColorBrush(&D2D1_COLOR_F { a: 0.14, ..tint }, None)?;
        let mut formula_error = None;
        let mut syntax_brushes: [Option<ID2D1SolidColorBrush>; 7] = Default::default();
        let selected = self.selection.map(|(a, b)| (a.min(b), a.max(b)));
        let (left, width) = self.column();
        let now = Instant::now();
        let mut visible_animations = HashSet::new();
        let mut animation_damage = RECT::default();
        let mut motion = None;
        let origin = self.view_x_origin();
        let y_origin = self.view_y_origin();
        let zoom = self.zoom;
        let height = self.view_height();
        target.BeginDraw();
        target.Clear(Some(&canvas));
        target.SetTransform(&Matrix3x2 {
            M11: 1.0,
            M22: 1.0,
            M31: -(damage.left as f32) * scale,
            M32: -(damage.top as f32) * scale,
            ..Default::default()
        });
        if !self.embedded {
            self.paint_backdrop(&target, viewport)?;
        }
        target.SetTransform(&Matrix3x2 {
            M11: zoom,
            M22: zoom,
            M31: origin - damage.left as f32 * scale,
            M32: y_origin - damage.top as f32 * scale,
            ..Default::default()
        });
        if !self.step_controls.is_empty() && !self.callout_icons.contains_key(STEP_FULLSCREEN) {
            if let Some(paths) = crate::icons::load_geometries(&self.factory, STEP_FULLSCREEN) {
                self.callout_icons.insert(STEP_FULLSCREEN, paths);
            }
        }
        let visible = self.range(0.0);
        // Split's active block, as GTK: a faint rounded wash with a 3 px
        // accent bar, behind the block's content.
        if !self.highlight.is_empty()
            && self.highlight.start < visible.end
            && self.highlight.end > visible.start
        {
            let top = self.offsets[self.highlight.start] - self.scroll - 4.0;
            let bottom = self
                .offsets
                .get(self.highlight.end)
                .copied()
                .unwrap_or(top + self.scroll)
                - self.scroll
                + 4.0;
            let area = bounds(left - 14.0, top, width + 28.0, (bottom - top).max(1.0));
            let accent_ink = ink(self.colors.accent);
            highlight.SetColor(&D2D1_COLOR_F { a: 0.07, ..accent_ink });
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT { rect: area, radiusX: 10.0, radiusY: 10.0 },
                &highlight,
            );
            highlight.SetColor(&D2D1_COLOR_F { a: 0.75, ..accent_ink });
            let layer = target.CreateLayer(None)?;
            let geometry = self.factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                rect: area,
                radiusX: 10.0,
                radiusY: 10.0,
            })?;
            target.PushLayer(
                &D2D1_LAYER_PARAMETERS {
                    contentBounds: area,
                    geometricMask: std::mem::ManuallyDrop::new(Some(geometry.cast()?)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                },
                &layer,
            );
            target.FillRectangle(&bounds(area.left, area.top, 3.0, area.bottom - area.top), &highlight);
            target.PopLayer();
            highlight.SetColor(&tint);
        }
        for index in visible.clone() {
            let Some(tile) = self.tiles.get(&index) else {
                continue;
            };
            let block = &self.blocks[index];
            let y = self.offsets[index] - self.scroll;
            if let Some((end, step)) = self.step_controls.range(index..).next() {
                if index == step.start.max(visible.start) {
                    let top = self.offsets[step.start] - self.scroll;
                    let bottom = self.offsets[*end + 1] - self.scroll;
                    let shape = D2D1_ROUNDED_RECT {
                        rect: bounds(
                            left - 11.0,
                            top,
                            width + 22.0,
                            (bottom - top - 2.0).max(1.0),
                        ),
                        radiusX: 15.0,
                        radiusY: 15.0,
                    };
                    target.FillRoundedRectangle(&shape, &surface);
                    target.DrawRoundedRectangle(&shape, &border, 1.0, None::<&ID2D1StrokeStyle>);
                }
            }
            if let Some(group) = self.decorations[index].map(|slot| &self.callouts[slot]) {
                if index == group.start.max(visible.start) {
                    let start = self.offsets[group.start] - self.scroll
                        + self.spacing[group.start].callout_inset;
                    let end = self.offsets[group.end] - self.scroll;
                    if let Some(kind) = self.blocks[group.start].callout_start.as_deref() {
                        let callout_ink = crate::callout::accent(
                            kind,
                            canvas.r + canvas.g + canvas.b > 1.5,
                            ink(self.colors.accent),
                        );
                        let shape = D2D1_ROUNDED_RECT {
                            rect: bounds(
                                left + 0.5,
                                start + 0.5,
                                width - 1.0,
                                (end - start - 1.0).max(1.0),
                            ),
                            radiusX: 14.0,
                            radiusY: 14.0,
                        };
                        accent.SetColor(&D2D1_COLOR_F {
                            a: 0.985,
                            ..ink(self.colors.callout_surface)
                        });
                        target.FillRoundedRectangle(&shape, &accent);
                        let neutral = kind == "properties";
                        accent.SetColor(&D2D1_COLOR_F {
                            a: if neutral { 0.0 } else { 0.08 },
                            ..callout_ink
                        });
                        target.FillRoundedRectangle(&shape, &accent);
                        accent.SetColor(&D2D1_COLOR_F {
                            a: 0.36,
                            ..callout_ink
                        });
                        target.DrawRoundedRectangle(
                            &shape,
                            &accent,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );
                        // The properties card is neutral, as GTK's: no side bar.
                        accent.SetColor(&D2D1_COLOR_F { a: if neutral { 0.0 } else { 1.0 }, ..callout_ink });
                        let bar = bounds(left, start + 12.0, 4.0, (end - start - 24.0).max(1.0));
                        target.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: bar,
                                radiusX: 2.0,
                                radiusY: 4.0,
                            },
                            &accent,
                        );
                        target.FillRectangle(
                            &D2D_RECT_F {
                                right: bar.left + 2.0,
                                ..bar
                            },
                            &accent,
                        );
                    }
                }
            }
            let (width, overflow) = self.block_width(tile, left, width);
            if let Some((offset, thickness, thematic)) = tile.rule {
                let (rgb, alpha) = if thematic {
                    (self.colors.text, 0.72)
                } else {
                    (self.colors.outline, 1.0)
                };
                accent.SetColor(&D2D1_COLOR_F {
                    a: alpha,
                    ..ink(rgb)
                });
                target.FillRectangle(&bounds(left, y + offset, width, thickness), &accent);
                accent.SetColor(&ink(self.colors.accent));
            }
            let clip = bounds(left, y, width, tile.height);
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            let horizontal = self
                .horizontal
                .get(&self.group(index))
                .copied()
                .unwrap_or(0.0)
                .min(overflow);
            if let Some((top, height, folded)) = tile.fold {
                // The fold chevron: down when folded, up when open.
                let arm = height * 0.16;
                let cx = left + width - height * 0.9;
                let cy = y + top + height * 0.5;
                let (a, b, c) = if folded {
                    ((cx - arm, cy - arm * 0.5), (cx, cy + arm * 0.5), (cx + arm, cy - arm * 0.5))
                } else {
                    ((cx - arm, cy + arm * 0.5), (cx, cy - arm * 0.5), (cx + arm, cy + arm * 0.5))
                };
                let point = |(x, y): (f32, f32)| Vector2 { X: x, Y: y };
                accent.SetColor(&ink(self.colors.text));
                target.DrawLine(point(a), point(b), &accent, height * 0.07, None);
                target.DrawLine(point(b), point(c), &accent, height * 0.07, None);
                accent.SetColor(&ink(self.colors.accent));
            }
            if let Some((dx, top, wide, height, open)) = tile.summary {
                // A `<details>` summary's chevron in the accent: right when
                // closed, down when open (GTK's ▸/▾).
                let arm = height * 0.17;
                let cx = left + dx - horizontal + wide * 0.4;
                let cy = y + top + height * 0.5;
                let (a, b, c) = if open {
                    ((cx - arm, cy - arm * 0.5), (cx, cy + arm * 0.5), (cx + arm, cy - arm * 0.5))
                } else {
                    ((cx - arm * 0.5, cy - arm), (cx + arm * 0.5, cy), (cx - arm * 0.5, cy + arm))
                };
                let point = |(x, y): (f32, f32)| Vector2 { X: x, Y: y };
                accent.SetColor(&ink(self.colors.accent));
                target.DrawLine(point(a), point(b), &accent, height * 0.08, None);
                target.DrawLine(point(b), point(c), &accent, height * 0.08, None);
            }
            if let Some(task) = &tile.task {
                self.paint_task(&target, task, left - horizontal, y, &accent, &muted)?;
            }
            if let Some(header) = &tile.code {
                let em = header.em;
                let card = D2D1_ROUNDED_RECT {
                    rect: bounds(
                        left + 0.5,
                        y + header.top + 0.5,
                        width - 1.0,
                        tile.body_bottom - header.top - 1.0,
                    ),
                    radiusX: em * 1.1,
                    radiusY: em * 1.1,
                };
                target.FillRoundedRectangle(&card, &surface);
                target.DrawRoundedRectangle(&card, &border, 1.0, None);
                let middle = y + header.top + header.height * 0.5;
                let tonal = |alpha: f32| D2D1_COLOR_F {
                    a: alpha,
                    ..ink(self.colors.accent)
                };
                // The caret in a tonal circle leads the row.
                let well = left + em * 1.0 + em * 0.88;
                accent.SetColor(&tonal(0.14));
                target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: well, Y: middle },
                        radiusX: em * 0.88,
                        radiusY: em * 0.88,
                    },
                    &accent,
                );
                accent.SetColor(&ink(self.colors.accent));
                let arm = em * 0.32;
                let (a, b, c) = if header.collapsed {
                    (
                        Vector2 {
                            X: well - arm * 0.5,
                            Y: middle - arm,
                        },
                        Vector2 {
                            X: well + arm * 0.5,
                            Y: middle,
                        },
                        Vector2 {
                            X: well - arm * 0.5,
                            Y: middle + arm,
                        },
                    )
                } else {
                    (
                        Vector2 {
                            X: well - arm,
                            Y: middle - arm * 0.5,
                        },
                        Vector2 {
                            X: well,
                            Y: middle + arm * 0.5,
                        },
                        Vector2 {
                            X: well + arm,
                            Y: middle - arm * 0.5,
                        },
                    )
                };
                target.DrawLine(a, b, &accent, em * 0.16, None);
                target.DrawLine(b, c, &accent, em * 0.16, None);
                let mut x = well + em * 0.88 + em * 0.6;
                if let Some(language) = &header.language {
                    let mut metrics =
                        windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                    let _ = language.GetMetrics(&mut metrics);
                    let pad = em * 0.62;
                    let chip = D2D1_ROUNDED_RECT {
                        rect: bounds(
                            x,
                            middle - metrics.height * 0.5 - em * 0.14,
                            metrics.width + pad * 2.0,
                            metrics.height + em * 0.28,
                        ),
                        radiusX: metrics.height,
                        radiusY: metrics.height,
                    };
                    accent.SetColor(&tonal(0.12));
                    target.FillRoundedRectangle(&chip, &accent);
                    accent.SetColor(&ink(self.colors.accent));
                    target.DrawTextLayout(
                        Vector2 {
                            X: x + pad,
                            Y: middle - metrics.height * 0.5,
                        },
                        language,
                        &accent,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                    x += metrics.width + pad * 2.0 + em * 0.6;
                }
                let mut metrics =
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                let _ = header.count.GetMetrics(&mut metrics);
                text.SetOpacity(0.68);
                target.DrawTextLayout(
                    Vector2 {
                        X: x,
                        Y: middle - metrics.height * 0.5,
                    },
                    &header.count,
                    &text,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                text.SetOpacity(1.0);
                // Python cells: a filled Run pill left of the copy button.
                if header.runnable {
                    if let Ok(label) = self.typography.label("Run", em, 700, false) {
                        let mut size =
                            windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                        let _ = label.GetMetrics(&mut size);
                        let (w, h) = run_pill(em, size.width);
                        let x = left + width - em * 1.0 - em * 2.1 - em * 0.6 - w;
                        accent.SetColor(&ink(self.colors.accent));
                        target.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: bounds(x, middle - h / 2.0, w, h),
                                radiusX: h / 2.0,
                                radiusY: h / 2.0,
                            },
                            &accent,
                        );
                        accent.SetColor(&canvas_on(self.colors.accent));
                        target.DrawTextLayout(
                            Vector2 {
                                X: x + (w - size.width) / 2.0,
                                Y: middle - size.height / 2.0,
                            },
                            &label,
                            &accent,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
                // A round tonal copy button; a filled check after copying.
                let button = left + width - em * 1.0 - em * 1.05;
                let copied = self.copied == Some(index);
                accent.SetColor(&tonal(if copied { 1.0 } else { 0.14 }));
                target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: button,
                            Y: middle,
                        },
                        radiusX: em * 1.05,
                        radiusY: em * 1.05,
                    },
                    &accent,
                );
                let glyph = em * 0.42;
                if copied {
                    let on = canvas_on(self.colors.accent);
                    accent.SetColor(&on);
                    target.DrawLine(
                        Vector2 {
                            X: button - glyph,
                            Y: middle,
                        },
                        Vector2 {
                            X: button - glyph * 0.3,
                            Y: middle + glyph * 0.7,
                        },
                        &accent,
                        em * 0.16,
                        None,
                    );
                    target.DrawLine(
                        Vector2 {
                            X: button - glyph * 0.3,
                            Y: middle + glyph * 0.7,
                        },
                        Vector2 {
                            X: button + glyph,
                            Y: middle - glyph * 0.7,
                        },
                        &accent,
                        em * 0.16,
                        None,
                    );
                } else {
                    accent.SetColor(&ink(self.colors.accent));
                    let back = D2D1_ROUNDED_RECT {
                        rect: bounds(button - glyph, middle - glyph, glyph * 1.4, glyph * 1.4),
                        radiusX: em * 0.12,
                        radiusY: em * 0.12,
                    };
                    let front = D2D1_ROUNDED_RECT {
                        rect: bounds(
                            button - glyph * 0.4,
                            middle - glyph * 0.4,
                            glyph * 1.4,
                            glyph * 1.4,
                        ),
                        radiusX: em * 0.12,
                        radiusY: em * 0.12,
                    };
                    target.DrawRoundedRectangle(&back, &accent, em * 0.12, None);
                    accent.SetColor(&tonal(0.14));
                    target.FillRoundedRectangle(&front, &surface);
                    target.FillRoundedRectangle(&front, &accent);
                    accent.SetColor(&ink(self.colors.accent));
                    target.DrawRoundedRectangle(&front, &accent, em * 0.12, None);
                }
                accent.SetColor(&ink(self.colors.accent));
            } else if block.kind == BlockKind::Code && !tile.diagram {
                target.FillRectangle(&clip, &surface);
            }
            if let Some(columns) =
                self.table_at[index].and_then(|table| self.tables[table].columns.as_deref())
            {
                let start =
                    left + tile.lines.first().map_or(0.0, |line| line.x - 12.0) - horizontal;
                let width: f32 = columns.iter().sum();
                let row_top = tile.lines.first().map_or(y, |line| y + line.y - 12.0);
                let height = y + tile.body_bottom - row_top;
                if block.table_header {
                    target.FillRectangle(&bounds(start, row_top, width, height), &surface);
                    target.FillRectangle(&bounds(start, row_top, width, 1.0), &border);
                }
                let mut edge = start;
                target.FillRectangle(&bounds(edge, row_top, 1.0, height), &border);
                for column in columns {
                    edge += column;
                    target.FillRectangle(&bounds(edge - 1.0, row_top, 1.0, height), &border);
                }
                target.FillRectangle(&bounds(start, row_top + height - 1.0, width, 1.0), &border);
            }
            let step = self.step_controls.get(&index);
            if let Some(step) = step {
                let center = y + tile.body_bottom * 0.5;
                let previous = left + width * 0.5 - 72.0;
                let next = left + width * 0.5 + 72.0;
                if step.current > 0 {
                    arrow(&target, &text, &surface, previous, center, -1.0);
                }
                if step.current + 1 < step.count {
                    arrow(&target, &text, &surface, next, center, 1.0);
                }
                if let Some(paths) = self.callout_icons.get(STEP_FULLSCREEN) {
                    let mut transform = Matrix3x2::default();
                    target.GetTransform(&mut transform);
                    target.SetTransform(&Matrix3x2 {
                        M11: transform.M11 * 0.8,
                        M22: transform.M22 * 0.8,
                        M31: transform.M31 + (left + width - 32.0) * transform.M11,
                        M32: transform.M32 + (center - 10.0) * transform.M22,
                        ..Default::default()
                    });
                    for path in paths {
                        target.FillGeometry(path, &text, None::<&ID2D1Brush>);
                    }
                    target.SetTransform(&transform);
                }
            }
            for (line_index, line) in tile.lines.iter().enumerate() {
                let x = if step.is_some() {
                    left + (width - line.width) * 0.5
                } else {
                    left + line.x - horizontal
                };
                let y = y + line.y;
                if let Some((from, to)) =
                    selected.filter(|(from, to)| (from.0..=to.0).contains(&index))
                {
                    let start = if index == from.0 { from.1 } else { 0 };
                    let end = if index == to.0 { to.1 } else { u32::MAX };
                    for rect in line.selection_rects(start..end).iter().map(|r| line.hug(r)) {
                        target.FillRectangle(
                            &bounds(x + rect.left, y + rect.top, rect.width, rect.height),
                            &selection,
                        );
                    }
                }
                let first = self.search_all.partition_point(|(block, _)| *block < index);
                for (_, range) in self.search_all[first..].iter().take_while(|(block, _)| *block == index) {
                    for rect in line.selection_rects(range.clone()).iter().map(|r| line.hug(r)) {
                        target.FillRectangle(
                            &bounds(x + rect.left, y + rect.top, rect.width, rect.height),
                            &others,
                        );
                    }
                }
                if let Some((block, range)) = &self.search {
                    if *block == index {
                        for rect in line
                            .selection_rects(range.clone())
                            .iter()
                            .map(|r| line.hug(r))
                        {
                            target.FillRectangle(
                                &bounds(x + rect.left, y + rect.top, rect.width, rect.height),
                                &selection,
                            );
                        }
                    }
                }
                let title = block.callout_start.as_deref().filter(|_| line_index == 0);
                if title == Some("properties") {
                    // The card's title reads in the text colour, as GTK's.
                    accent.SetColor(&ink(self.colors.text));
                }
                if let Some(kind) = title.filter(|kind| *kind != "properties") {
                    accent.SetColor(&crate::callout::accent(
                        kind,
                        canvas.r + canvas.g + canvas.b > 1.5,
                        ink(self.colors.accent),
                    ));
                    let svg = crate::callout::icon(kind);
                    if !self.callout_icons.contains_key(svg) {
                        if let Some(paths) = crate::icons::load_geometries(&self.factory, svg) {
                            self.callout_icons.insert(svg, paths);
                        }
                    }
                    if let Some(paths) = self.callout_icons.get(svg) {
                        let mut transform = Matrix3x2::default();
                        target.GetTransform(&mut transform);
                        let em = self.typography.reading.size as f32;
                        let size = 1.15 * 0.89 * em;
                        let density = size / 24.0;
                        target.SetTransform(&Matrix3x2 {
                            M11: transform.M11 * density,
                            M22: transform.M22 * density,
                            M31: transform.M31
                                + (x - (1.65_f32 * 0.89 * em).round()) * transform.M11,
                            M32: transform.M32
                                + (y + (line.height - size) * 0.5 + 0.5) * transform.M22,
                            ..Default::default()
                        });
                        for path in paths {
                            target.FillGeometry(path, &accent, None::<&ID2D1Brush>);
                        }
                        target.SetTransform(&transform);
                    }
                }
                if !line.rejected.is_empty() {
                    if formula_error.is_none() {
                        let error = crate::callout::accent(
                            "error",
                            canvas.r + canvas.g + canvas.b > 1.5,
                            ink(self.colors.text),
                        );
                        formula_error = Some(target.CreateSolidColorBrush(&error, None)?);
                    }
                    if let Some(brush) = &formula_error {
                        for &span in &line.rejected {
                            let _ = line.layout.SetDrawingEffect(brush, span);
                        }
                    }
                }
                if !line.pills.is_empty() {
                    let em = self.typography.reading.size as f32;
                    for [left, top, wide, tall] in line.pill_rects() {
                        let pad = em * 0.1;
                        let inset = tall * 0.13;
                        let pill = D2D1_ROUNDED_RECT {
                            rect: bounds(
                                x + left - pad,
                                y + top + inset,
                                wide + pad * 2.0,
                                tall - inset * 2.0,
                            ),
                            radiusX: em * 0.28,
                            radiusY: em * 0.28,
                        };
                        target.FillRoundedRectangle(&pill, &surface);
                        target.DrawRoundedRectangle(&pill, &border, 1.0, None);
                    }
                }
                for (range, kind) in &line.syntax {
                    let key = *kind as usize;
                    if syntax_brushes[key].is_none() {
                        let dark = canvas.r + canvas.g + canvas.b <= 1.5;
                        let colour = match crate::syntax::color(*kind, dark) {
                            "" if dark => D2D1_COLOR_F {
                                a: 0.66,
                                ..ink(self.colors.text)
                            },
                            "" => ink(0x75665d),
                            hex => u32::from_str_radix(&hex[1..], 16)
                                .map(|rgb| ink((rgb & 0xff) << 16 | (rgb & 0xff00) | rgb >> 16))
                                .unwrap_or_else(|_| ink(self.colors.text)),
                        };
                        syntax_brushes[key] = target.CreateSolidColorBrush(&colour, None).ok();
                    }
                    if let Some(brush) = &syntax_brushes[key] {
                        let _ = line.layout.SetDrawingEffect(brush, *range);
                    }
                }
                // Rules and callouts recolour the shared brush; links are always the accent.
                if !line.links.is_empty() && title.is_none() {
                    accent.SetColor(&ink(self.colors.accent));
                }
                for range in &line.links {
                    let _ = line.layout.SetDrawingEffect(&accent, *range);
                }
                // A done task's text reads muted.
                let body = if tile.task.as_ref().is_some_and(|task| task.checked) { &muted } else { &text };
                target.DrawTextLayout(
                    Vector2 { X: x, Y: y },
                    &line.layout,
                    if title.is_some() { &accent } else { body },
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                // `<sub>`/`<sup>` runs, over their inline objects.
                if line.raised.iter().any(|raised| raised.link) {
                    accent.SetColor(&ink(self.colors.accent));
                }
                for raised in &line.raised {
                    target.DrawTextLayout(
                        Vector2 { X: x + raised.x, Y: y + raised.y },
                        &raised.layout,
                        if raised.link || title.is_some() { &accent } else { body },
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
                for range in &line.links {
                    let _ = line
                        .layout
                        .SetDrawingEffect(None::<&windows::core::IUnknown>, *range);
                }
                if !line.links.is_empty() {
                    // Below the descenders, as Android and GTK draw it.
                    let em = self.typography.reading.size as f32;
                    for [left, baseline, wide] in line.link_rows() {
                        let top = y + baseline + em * 0.2;
                        target.FillRectangle(&bounds(x + left, top, wide, (em * 0.06).max(1.0)), &accent);
                    }
                }
                for (range, _) in &line.syntax {
                    let _ = line
                        .layout
                        .SetDrawingEffect(None::<&windows::core::IUnknown>, *range);
                }
                // A cached text layout may outlive its current render target.
                for &span in &line.rejected {
                    let _ = line
                        .layout
                        .SetDrawingEffect(None::<&windows::core::IUnknown>, span);
                }
                for graphic in &line.graphics {
                    let dest = bounds(x + graphic.x, y + graphic.y, graphic.width, graphic.height);
                    if dest.right <= left
                        || dest.left >= left + width
                        || dest.bottom <= 0.0
                        || dest.top >= height
                    {
                        continue;
                    }
                    let mut image = None;
                    if let Some(source) = &graphic.picture.gif {
                        let key = picture_key(&graphic.picture);
                        visible_animations.insert(key);
                        let motion = *motion
                            .get_or_insert_with(|| !self.reduce_motion && animation_enabled(hwnd));
                        if motion && self.animations.len() < MAX_ANIMATIONS {
                            self.animations
                                .entry(key)
                                .or_insert_with(|| AnimatedBitmap {
                                    _picture: graphic.picture.clone(),
                                    playback: Playback::new(source.clone(), now),
                                    bitmap: None,
                                });
                        }
                        if let Some(animation) = self.animations.get_mut(&key) {
                            if let Some(mut pixels) = animation
                                .playback
                                .as_mut()
                                .and_then(|playback| playback.tick(now, motion))
                            {
                                let (width, height) = pixels.dimensions();
                                for pixel in pixels.as_mut().chunks_exact_mut(4) {
                                    let alpha = u16::from(pixel[3]);
                                    for channel in &mut pixel[..3] {
                                        *channel =
                                            ((u16::from(*channel) * alpha + 127) / 255) as u8;
                                    }
                                    pixel.swap(0, 2);
                                }
                                animation.bitmap =
                                    upload_bitmap(&target, width, height, pixels.as_raw());
                            }
                            image = animation.bitmap.clone();
                            if animation
                                .playback
                                .as_ref()
                                .and_then(Playback::next_tick)
                                .is_some()
                            {
                                let damage = RECT {
                                    left: ((dest.left.max(left) * zoom + origin).max(0.0) / scale)
                                        .floor() as i32,
                                    top: ((dest.top.max(clip.top).max(0.0) * zoom + y_origin)
                                        / scale)
                                        .floor() as i32,
                                    right: ((dest.right.min(left + width) * zoom + origin)
                                        .min(self.viewport[0])
                                        / scale)
                                        .ceil() as i32,
                                    bottom: (dest.bottom.min(clip.bottom).min(height) * zoom
                                        / scale)
                                        .ceil() as i32,
                                };
                                let previous = animation_damage;
                                UnionRect(&mut animation_damage, &previous, &damage);
                            }
                        }
                    }
                    if let Some(bitmap) =
                        image.or_else(|| bitmap(&target, &mut self.bitmaps, &graphic.picture))
                    {
                        target.DrawBitmap(
                            &bitmap,
                            Some(&dest),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                }
            }
            if overflow > 0.0 {
                // GTK's scroll-edge fade: the side with more to scroll toward
                // fades out over 28 px, growing in over the first 28 px moved.
                let fade = 28.0_f32;
                let before = horizontal.min(fade);
                let after = (overflow - horizontal).min(fade);
                for (edge, reach, inward) in [(left, before, 1.0_f32), (left + width, after, -1.0)]
                {
                    if reach <= 0.5 {
                        continue;
                    }
                    // Stepped strips rather than a gradient brush: identical on
                    // Windows and drawn the same under Wine.
                    const STEPS: usize = 14;
                    let strip = reach / STEPS as f32;
                    for step in 0..STEPS {
                        let t = (step as f32 + 0.5) / STEPS as f32;
                        accent.SetColor(&D2D1_COLOR_F {
                            a: (1.0 - t).powf(1.6),
                            ..canvas
                        });
                        let x0 = edge + inward * strip * step as f32;
                        let x1 = x0 + inward * strip;
                        target.FillRectangle(
                            &bounds(x0.min(x1), y, strip + 0.25, tile.height),
                            &accent,
                        );
                    }
                    accent.SetColor(&ink(self.colors.accent));
                }
            }
            if overflow > 0.0 && self.active_wide == Some(self.group(index)) {
                // A 3 px accent bar under the block shows where the view is.
                let track = y + tile.body_bottom + 3.0;
                let share = width / (width + overflow);
                let thumb = width * share;
                accent.SetColor(&D2D1_COLOR_F {
                    a: 0.85,
                    ..ink(self.colors.accent)
                });
                target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: bounds(
                            left + (width - thumb) * (horizontal / overflow),
                            track,
                            thumb,
                            3.0,
                        ),
                        radiusX: 1.5,
                        radiusY: 1.5,
                    },
                    &accent,
                );
                accent.SetColor(&ink(self.colors.accent));
                let center = self.arrow_y(index, tile);
                if horizontal > 0.0 {
                    arrow(&target, &text, &surface, left + 10.0, center, -1.0);
                }
                if horizontal < overflow {
                    arrow(&target, &text, &surface, left + width - 10.0, center, 1.0);
                }
            }
            target.PopAxisAlignedClip();
        }
        // The keyboard focus ring around the focused control (Tab).
        if self.focus.is_some() && GetFocus() == hwnd {
            let strong = crate::chrome::STRONG_FOCUS.load(std::sync::atomic::Ordering::Relaxed);
            let stroke = if strong { 3.0 } else { 2.0 };
            accent.SetColor(&ink(self.colors.accent));
            for [x, y, w, h] in self.focus_boxes() {
                let ring = D2D1_ROUNDED_RECT {
                    rect: bounds(x - 3.0, y - self.scroll - 2.0, w + 6.0, h + 4.0),
                    radiusX: 6.0,
                    radiusY: 6.0,
                };
                target.DrawRoundedRectangle(&ring, &accent, stroke / zoom.max(0.25), None);
            }
        }
        target.SetTransform(&Matrix3x2 {
            M11: 1.0,
            M22: 1.0,
            M31: -(damage.left as f32) * scale,
            M32: -(damage.top as f32) * scale,
            ..Default::default()
        });
        if let Some(thumb) = self.scrollbar_thumb() {
            let opacity = self.scrollbar_opacity(now);
            if opacity > 0.0 {
                let hovered = self.scrollbar_hover || self.scrollbar_drag.is_some();
                if hovered {
                    accent.SetColor(&D2D1_COLOR_F {
                        a: 0.07,
                        ..ink(self.colors.text)
                    });
                    target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: bounds(
                                self.viewport[0] - SCROLLBAR_ZONE,
                                SCROLLBAR_INSET,
                                SCROLLBAR_ZONE,
                                self.viewport[1] - 2.0 * SCROLLBAR_INSET,
                            ),
                            radiusX: 8.0,
                            radiusY: 8.0,
                        },
                        &accent,
                    );
                }
                let (color, alpha) = if self.scrollbar_drag.is_some() {
                    (self.colors.accent, 1.0)
                } else if hovered {
                    (self.colors.accent, 0.85)
                } else {
                    (self.colors.text, 0.34)
                };
                accent.SetColor(&D2D1_COLOR_F {
                    a: opacity * alpha,
                    ..ink(color)
                });
                let radius = (thumb.right - thumb.left) * 0.5;
                target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: thumb,
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &accent,
                );
            }
        }
        if let Some(toast) = &self.toast {
            if let Ok(layout) = self.typography.label(toast, 14.0, 600, false) {
                let mut metrics =
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    target.SetTransform(&Matrix3x2 {
                        M11: 1.0,
                        M22: 1.0,
                        M31: -(damage.left as f32) * scale,
                        M32: -(damage.top as f32) * scale,
                        ..Default::default()
                    });
                    let (w, h) = (metrics.width + 36.0, metrics.height + 18.0);
                    let x = (self.viewport[0] - w) / 2.0;
                    let y = self.viewport[1] - h - 28.0;
                    let pill = target.CreateSolidColorBrush(&ink(self.colors.text), None)?;
                    target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: bounds(x, y, w, h),
                            radiusX: h / 2.0,
                            radiusY: h / 2.0,
                        },
                        &pill,
                    );
                    let label = target.CreateSolidColorBrush(&ink(self.colors.background), None)?;
                    target.DrawTextLayout(
                        Vector2 {
                            X: x + 18.0,
                            Y: y + 9.0,
                        },
                        &layout,
                        &label,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
        }
        let painted = target.EndDraw(None, None);
        if painted.is_err() {
            self.bitmaps.clear();
            self.animations.clear();
            self.target = None;
            self.gpu = None;
            self.cats = None;
        }
        self.animations
            .retain(|key, _| visible_animations.contains(key));
        self.animation_damage = animation_damage;
        if self.glide.is_some() {
            InvalidateRect(hwnd, null(), 0);
            if self.gpu.is_none() {
                windows_sys::Win32::Graphics::Dwm::DwmFlush();
            }
        }
        KillTimer(hwnd, ANIMATION_TIMER);
        if let Some(next) = self
            .animations
            .values()
            .filter_map(|entry| entry.playback.as_ref()?.next_tick())
            .min()
        {
            let delay = next
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(10) as u32;
            SetTimer(hwnd, ANIMATION_TIMER, delay, None);
        }
        painted
    }

    fn scrollbar_thumb(&self) -> Option<D2D_RECT_F> {
        let maximum = self.max_scroll();
        let track = self.viewport[1] - 2.0 * SCROLLBAR_INSET;
        if maximum == 0.0 || track <= SCROLLBAR_MIN {
            return None;
        }
        let length =
            (track * self.view_height() / (self.view_height() + maximum)).max(SCROLLBAR_MIN);
        let top = SCROLLBAR_INSET + self.scroll / maximum * (track - length);
        let width = if self.scrollbar_hover || self.scrollbar_drag.is_some() {
            10.0
        } else {
            6.0
        };
        Some(bounds(
            self.viewport[0] - (SCROLLBAR_ZONE + width) / 2.0,
            top,
            width,
            length,
        ))
    }

    fn scrollbar_opacity(&self, now: Instant) -> f32 {
        if self.scrollbar_drag.is_some() || self.scrollbar_hover {
            return 1.0;
        }
        self.scrollbar_activity.map_or(0.0, |activity| {
            let elapsed = now.saturating_duration_since(activity).as_millis() as f32;
            if self.fade_scrollbar && !self.reduce_motion {
                (1.0 - (elapsed - SCROLLBAR_HOLD_MS as f32) / SCROLLBAR_FADE_MS as f32)
                    .clamp(0.0, 1.0)
            } else if elapsed < SCROLLBAR_HOLD_MS as f32 {
                1.0
            } else {
                0.0
            }
        })
    }

    unsafe fn reveal_scrollbar(&mut self, hwnd: HWND) {
        self.scrollbar_activity = Some(Instant::now());
        SetTimer(hwnd, SCROLLBAR_TIMER, SCROLLBAR_HOLD_MS as u32, None);
    }

    unsafe fn invalidate_scrollbar(&self, hwnd: HWND) {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect);
        rect.left = rect.right - (SCROLLBAR_ZONE * self.dpi / 96.0).ceil() as i32;
        InvalidateRect(hwnd, &rect, 0);
    }

    fn step_at(&self, index: usize, x: f32, y: f32) -> Option<(usize, isize)> {
        let step = self.step_controls.get(&index)?;
        let tile = self.tiles.get(&index)?;
        let (left, width) = self.column();
        let center = self.offsets[index] - self.scroll + tile.body_bottom * 0.5;
        if (y - center).abs() > 18.0 {
            return None;
        }
        let middle = left + width * 0.5;
        let action = if (x - (middle - 72.0)).abs() < 25.0 && step.current > 0 {
            -1
        } else if (x - (middle + 72.0)).abs() < 25.0 && step.current + 1 < step.count {
            1
        } else if (left + width - 40.0..left + width).contains(&x) {
            0
        } else {
            return None;
        };
        Some((step.source, action))
    }

    /// What can be copied at a page point: the picture or formula under it,
    /// the table or code block it is in.
    fn copyables(&self, x: f32, y: f32) -> Vec<Copyable> {
        let mut found = Vec::new();
        let index = self.block_at((y + self.scroll).max(0.0));
        let (Some(tile), Some(block)) = (self.tiles.get(&index), self.blocks.get(index)) else {
            return found;
        };
        let (left, width) = self.column();
        let (_, overflow) = self.block_width(tile, left, width);
        let shift = self
            .horizontal
            .get(&self.group(index))
            .copied()
            .unwrap_or(0.0);
        let px = x - left + shift.min(overflow);
        let py = y + self.scroll - self.offsets[index];
        for line in &tile.lines {
            for graphic in &line.graphics {
                let (gx, gy) = (line.x + graphic.x, line.y + graphic.y);
                if (gx..gx + graphic.width).contains(&px) && (gy..gy + graphic.height).contains(&py)
                {
                    let svg = (block.kind == BlockKind::Code && block.language == "svg")
                        .then(|| block.runs.iter().map(|run| run.text.as_str()).collect());
                    found.push(Copyable::Image {
                        png: graphic.picture.png.clone(),
                        svg,
                    });
                    if let Some(tex) = &graphic.tex {
                        found.push(Copyable::Tex(tex.clone()));
                    }
                }
            }
        }
        if let Some(table) = self.table_at[index].map(|slot| &self.tables[slot]) {
            let mut rows: Vec<String> = table
                .rows
                .clone()
                .map(|row| crate::read_layout::row_markdown(&self.blocks[row]))
                .collect();
            if self.blocks[table.rows.start].table_header && !rows.is_empty() {
                let columns = rows[0].matches(" | ").count() + 1;
                rows.insert(1, format!("|{}", "---|".repeat(columns)));
            }
            found.push(Copyable::Table(rows.join("\n")));
        }
        if let Some(header) = &tile.code {
            found.push(Copyable::Code(header.source.clone()));
        }
        found
    }

    /// A press on a code header: `Some(true)` for copy, `Some(false)` for
    /// the rest of the row, which folds or unfolds the block.
    /// Whether a page point is on a Python cell's Run pill.
    fn run_at(&self, index: usize, x: f32, y: f32) -> bool {
        let Some(header) = self.tiles.get(&index).and_then(|tile| tile.code.as_ref()) else {
            return false;
        };
        let (left, width) = self.column();
        let y = y + self.scroll - self.offsets[index];
        let em = header.em;
        let (w, _) = run_pill(em, em * 1.9);
        let right = left + width - em * 1.0 - em * 2.1 - em * 0.6;
        header.runnable
            && (header.top..header.top + header.height).contains(&y)
            && (right - w - em * 0.4..right + em * 0.2).contains(&x)
    }

    /// Whether (x, y) is on a foldable callout's title row.
    fn fold_at(&self, index: usize, x: f32, y: f32) -> bool {
        let Some((top, height, _)) = self.tiles.get(&index).and_then(|tile| tile.fold) else {
            return false;
        };
        let (left, width) = self.column();
        let y = y + self.scroll - self.offsets[index];
        (top..top + height).contains(&y) && (left..left + width).contains(&x)
    }

    /// The `<details>` section whose summary row is at (x, y): the whole
    /// row toggles it, as GTK's summary link.
    fn summary_at(&self, index: usize, x: f32, y: f32) -> Option<usize> {
        let (number, _) = self.folding.summaries.get(index).copied().flatten()?;
        let tile = self.tiles.get(&index)?;
        let (left, width) = self.column();
        let y = y + self.scroll - self.offsets[index];
        let top = tile.lines.first().map_or(0.0, |line| line.y);
        let bottom = tile.lines.iter().map(|line| line.y + line.height).fold(top, f32::max);
        ((top..bottom).contains(&y) && (left..left + width).contains(&x)).then_some(number)
    }

    fn code_at(&self, index: usize, x: f32, y: f32) -> Option<bool> {
        let tile = self.tiles.get(&index)?;
        let header = tile.code.as_ref()?;
        let (left, width) = self.column();
        let y = y + self.scroll - self.offsets[index];
        if !(header.top..header.top + header.height).contains(&y)
            || !(left..left + width).contains(&x)
        {
            return None;
        }
        let button = left + width - 12.0 - header.em * 1.05;
        Some((x - button).abs() <= header.em * 1.3)
    }

    fn media_at(&self, index: usize, x: f32, y: f32) -> Option<usize> {
        let tile = self.tiles.get(&index)?;
        let block = self.blocks.get(index)?;
        let (left, width) = self.column();
        let (width, overflow) = self.block_width(tile, left, width);
        if !(left..left + width).contains(&x) {
            return None;
        }
        let y = y + self.scroll - self.offsets[index];
        let x = x - left
            + self
                .horizontal
                .get(&self.group(index))
                .copied()
                .unwrap_or(0.0)
                .min(overflow);
        let slot = tile.lines.iter().find_map(|line| {
            line.graphics.iter().find_map(|graphic| {
                let left = line.x + graphic.x;
                let top = line.y + graphic.y;
                if (left..left + graphic.width).contains(&x)
                    && (top..top + graphic.height).contains(&y)
                {
                    graphic.media_slot
                } else {
                    None
                }
            })
        })?;
        let ordinal = self.media_offsets[index];
        if slot == usize::MAX {
            Some(ordinal)
        } else {
            let before = block.runs[..slot]
                .iter()
                .filter(|run| run.kind == smd_document::RunKind::Image && run.target.is_some())
                .count();
            Some(ordinal + usize::from(is_diagram(block)) + before)
        }
    }

    /// The link under a page point, only when the point is on its line.
    unsafe fn link_at(&self, x: f32, y: f32) -> Option<String> {
        let index = self.block_at((y + self.scroll).max(0.0));
        let tile = self.tiles.get(&index)?;
        let (left, width) = self.column();
        let (_, overflow) = self.block_width(tile, left, width);
        let horizontal = self.horizontal.get(&self.group(index)).copied().unwrap_or(0.0).min(overflow);
        let (lx, ly) = (x - left + horizontal, y + self.scroll - self.offsets[index]);
        let line = tile.lines.iter().find(|line| {
            ly >= line.y && ly < line.y + line.height && lx >= line.x && lx < line.x + line.width
        })?;
        let offset = line.hit(lx - line.x, ly - line.y)?;
        let mut at = 0u32;
        for run in &self.blocks.get(index)?.runs {
            let length = run.text.encode_utf16().count() as u32;
            // A picture with no alt text has no length of its own.
            let picture = length == 0 && offset == at && run.kind == smd_document::RunKind::Image;
            if offset < at + length || picture && run.link.is_some() {
                return match run.kind {
                    smd_document::RunKind::Text => run.target.clone(),
                    // A picture inside `<a href>` (a README badge) or a
                    // YouTube card goes where its link does.
                    smd_document::RunKind::Image => run.link.clone(),
                    _ => None,
                };
            }
            at += length;
        }
        None
    }

    /// A tooltip at the pointer with the hovered link's preview.
    unsafe fn show_link_tip(&mut self, hwnd: HWND) {
        use windows_sys::Win32::UI::Controls::*;
        if self.link_tip.is_null() {
            self.link_tip = CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                0, 0, 0, 0,
                hwnd,
                null_mut(),
                null_mut(),
                null(),
            );
            if self.link_tip.is_null() {
                return;
            }
            let mut tool = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_TRACK | TTF_ABSOLUTE,
                hwnd,
                ..Default::default()
            };
            SendMessageW(self.link_tip, TTM_ADDTOOLW, 0, (&mut tool as *mut TTTOOLINFOW) as isize);
            SendMessageW(self.link_tip, TTM_SETMAXTIPWIDTH, 0, (420 * self.dpi as isize) / 96);
            SendMessageW(self.link_tip, WM_SETFONT, crate::platform::ui_font(hwnd) as usize, 0);
        }
        let mut tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd,
            ..Default::default()
        };
        let Some(target) = self.hovered_link.clone() else {
            SendMessageW(self.link_tip, TTM_TRACKACTIVATE, 0, (&mut tool as *mut TTTOOLINFOW) as isize);
            return;
        };
        let mut text: Vec<u16> = link_preview(&target).encode_utf16().chain([0]).collect();
        tool.lpszText = text.as_mut_ptr();
        SendMessageW(self.link_tip, TTM_UPDATETIPTEXTW, 0, (&mut tool as *mut TTTOOLINFOW) as isize);
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        point.y += (22.0 * self.dpi / 96.0) as i32;
        SendMessageW(
            self.link_tip,
            TTM_TRACKPOSITION,
            0,
            ((point.y as isize & 0xffff) << 16) | (point.x as isize & 0xffff),
        );
        SendMessageW(self.link_tip, TTM_TRACKACTIVATE, 1, (&mut tool as *mut TTTOOLINFOW) as isize);
    }

    unsafe fn text_at(&self, x: f32, y: f32) -> Option<(usize, u32)> {
        let index = self.block_at((y + self.scroll).max(0.0));
        let tile = self.tiles.get(&index)?;
        let (left, width) = self.column();
        let (_, overflow) = self.block_width(tile, left, width);
        let horizontal = self
            .horizontal
            .get(&self.group(index))
            .copied()
            .unwrap_or(0.0)
            .min(overflow);
        let x = x - left + horizontal;
        let y = y + self.scroll - self.offsets[index];
        let line = tile.lines.iter().min_by(|a, b| {
            let distance = |line: &crate::read_layout::Line| {
                (y - y.clamp(line.y, line.y + line.height)).abs() * 4.0
                    + (x - x.clamp(line.x, line.x + line.width)).abs()
            };
            distance(a).total_cmp(&distance(b))
        })?;
        Some((index, line.hit(x - line.x, y - line.y)?))
    }

    unsafe fn copy(&self, hwnd: HWND) {
        if let Some(text) = self.selected_text() {
            crate::clipboard::write_text(hwnd, &text);
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection.filter(|(a, b)| a != b)?;
        let (from, to) = (a.min(b), a.max(b));
        let mut units = Vec::new();
        for (index, block) in self.blocks.iter().enumerate().take(to.0 + 1).skip(from.0) {
            if index > from.0 {
                units.extend([13, 10]);
            }
            let start = if index == from.0 { from.1 as usize } else { 0 };
            let end = if index == to.0 {
                to.1 as usize
            } else {
                usize::MAX
            };
            units.extend(
                block
                    .runs
                    .iter()
                    .flat_map(|run| run.text.encode_utf16())
                    .skip(start)
                    .take(end.saturating_sub(start)),
            );
        }
        Some(String::from_utf16_lossy(&units))
    }

    fn group(&self, index: usize) -> usize {
        self.table_at
            .get(index)
            .copied()
            .flatten()
            .map_or(index, |table| self.tables[table].rows.start)
    }

    fn arrow_y(&self, index: usize, tile: &Tile) -> f32 {
        let top = self.offsets[index] - self.scroll;
        let bottom = (top + tile.body_bottom).min(self.view_height());
        ((top.max(0.0) + bottom) * 0.5).clamp(12.0, self.view_height().max(24.0) - 12.0)
    }

    fn arrow_hit(&self, index: usize, x: f32, y: f32) -> Option<f32> {
        let tile = self.tiles.get(&index)?;
        let (left, width) = self.column();
        let (width, overflow) = self.block_width(tile, left, width);
        if overflow <= 0.0 || (self.arrow_y(index, tile) - y).abs() > 10.0 {
            return None;
        }
        let position = self
            .horizontal
            .get(&self.group(index))
            .copied()
            .unwrap_or(0.0)
            .min(overflow);
        if position > 0.0 && (left..=left + 20.0).contains(&x) {
            Some(-width * 0.7)
        } else if position < overflow && (left + width - 20.0..=left + width).contains(&x) {
            Some(width * 0.7)
        } else {
            None
        }
    }

    fn select_wide(&mut self, index: usize) -> bool {
        let (left, width) = self.column();
        self.active_wide = self
            .tiles
            .get(&index)
            .filter(|tile| self.block_width(tile, left, width).1 > 0.0)
            .map(|_| self.group(index));
        self.active_wide.is_some()
    }

    fn horizontal(&mut self, amount: f32) -> bool {
        let Some(group) = self.active_wide else {
            return false;
        };
        let (left, width) = self.column();
        let extent = self
            .tiles
            .iter()
            .filter(|(index, _)| self.group(**index) == group)
            .map(|(_, tile)| self.block_width(tile, left, width).1)
            .fold(0.0, f32::max);
        let position = self.horizontal.entry(group).or_default();
        *position = (*position + amount).clamp(0.0, extent);
        true
    }
}

fn picture_key(picture: &Arc<Picture>) -> usize {
    Arc::as_ptr(picture) as usize
}

unsafe fn bitmap(
    target: &ID2D1RenderTarget,
    cache: &mut HashMap<usize, Bitmap>,
    picture: &Arc<Picture>,
) -> Option<ID2D1Bitmap> {
    let key = picture_key(picture);
    if let Some(bitmap) = cache.get(&key) {
        return Some(bitmap.image.clone());
    }
    let mut raster = resvg::tiny_skia::Pixmap::decode_png(&picture.png).ok()?;
    for pixel in raster.data_mut().chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let bitmap = upload_bitmap(target, raster.width(), raster.height(), raster.data())?;
    let bytes = raster.data().len();
    if cache.values().map(|entry| entry.bytes).sum::<usize>() + bytes <= BITMAP_LIMIT {
        cache.insert(
            key,
            Bitmap {
                _picture: picture.clone(),
                image: bitmap.clone(),
                bytes,
            },
        );
    }
    Some(bitmap)
}

impl Surface {
    /// A task list item's box (anti-aliased Direct2D geometry): hollow in
    /// on-surface-variant, or the accent with an on-accent check.
    unsafe fn paint_task(
        &self,
        target: &ID2D1RenderTarget,
        task: &crate::read_layout::TaskMark,
        dx: f32,
        dy: f32,
        accent: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
    ) -> windows::core::Result<()> {
        let g = task.geometry;
        let rect = bounds(g.left + dx, g.top + dy, g.size, g.size);
        if task.checked {
            accent.SetColor(&ink(self.colors.accent));
            target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: g.radius, radiusY: g.radius }, accent);
            let check = self.factory.CreatePathGeometry()?;
            let sink = check.Open()?;
            let point = |(x, y): (f32, f32)| Vector2 { X: x + dx, Y: y + dy };
            sink.BeginFigure(point(g.check[0]), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(point(g.check[1]));
            sink.AddLine(point(g.check[2]));
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            let round = self.factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let on = target.CreateSolidColorBrush(&ink(self.colors.on_accent), None)?;
            target.DrawGeometry(&check, &on, g.check_stroke, &round);
        } else {
            // At least 1.5 px, inset so the border stays inside the box.
            let width = g.border.max(1.5);
            let half = width / 2.0;
            let inner = bounds(rect.left + half, rect.top + half, g.size - width, g.size - width);
            let radius = (g.radius - half).max(0.0);
            target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT { rect: inner, radiusX: radius, radiusY: radius },
                muted,
                width,
                None::<&ID2D1StrokeStyle>,
            );
        }
        Ok(())
    }

    /// GTK's reader background: a quiet repeat pattern fixed to the view,
    /// or the cats picture cover-fitted at the theme's opacity.
    unsafe fn paint_backdrop(
        &mut self,
        target: &ID2D1RenderTarget,
        [width, height]: [f32; 2],
    ) -> windows::core::Result<()> {
        use crate::accents::Backdrop;
        let pattern = |ink: u32, opacity: f32| D2D1_COLOR_F {
            r: ((ink >> 16) & 255) as f32 / 255.0,
            g: ((ink >> 8) & 255) as f32 / 255.0,
            b: (ink & 255) as f32 / 255.0,
            a: opacity,
        };
        match self.colors.backdrop {
            Backdrop::Plain => {}
            Backdrop::Grid {
                ink,
                opacity,
                spacing,
            } => {
                let brush = target.CreateSolidColorBrush(&pattern(ink, opacity), None)?;
                let mut x = 0.0;
                while x < width {
                    target.FillRectangle(&bounds(x, 0.0, 1.0, height), &brush);
                    x += spacing;
                }
                let mut y = 0.0;
                while y < height {
                    target.FillRectangle(&bounds(0.0, y, width, 1.0), &brush);
                    y += spacing;
                }
            }
            Backdrop::Dots {
                ink,
                opacity,
                spacing,
            } => {
                let brush = target.CreateSolidColorBrush(&pattern(ink, opacity), None)?;
                let mut y = spacing / 2.0;
                while y < height + spacing {
                    let mut x = spacing / 2.0;
                    while x < width + spacing {
                        target.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: windows_numerics::Vector2 { X: x, Y: y },
                                radiusX: 1.5,
                                radiusY: 1.5,
                            },
                            &brush,
                        );
                        x += spacing;
                    }
                    y += spacing;
                }
            }
            Backdrop::Diagonal {
                ink,
                opacity,
                spacing,
                angle,
            } => {
                let brush = target.CreateSolidColorBrush(&pattern(ink, opacity), None)?;
                // CSS angles: 0deg points up and turns clockwise; stripes
                // run across that direction, one pixel thick per period.
                let radians = angle.to_radians();
                let (dx, dy) = (radians.sin(), -radians.cos());
                let (tx, ty) = (-dy, dx);
                let reach = (width * width + height * height).sqrt();
                let mut k = -(reach / spacing).ceil();
                while k * spacing <= reach {
                    let offset = k * spacing + spacing - 0.5;
                    let (cx, cy) = (dx * offset, dy * offset);
                    target.DrawLine(
                        windows_numerics::Vector2 {
                            X: cx - tx * reach,
                            Y: cy - ty * reach,
                        },
                        windows_numerics::Vector2 {
                            X: cx + tx * reach,
                            Y: cy + ty * reach,
                        },
                        &brush,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                    k += 1.0;
                }
            }
            Backdrop::Cats { opacity } => {
                if self.cats.is_none() {
                    if let Some(picture) = crate::accents::cats() {
                        let picture = if picture.width() > 1440 {
                            let height = picture.height() * 1440 / picture.width();
                            image::imageops::resize(
                                picture,
                                1440,
                                height,
                                image::imageops::FilterType::Triangle,
                            )
                        } else {
                            picture.clone()
                        };
                        let (w, h) = picture.dimensions();
                        let mut bgra = picture.into_raw();
                        for pixel in bgra.chunks_exact_mut(4) {
                            let alpha = pixel[3] as u32;
                            let [r, g, b] = [pixel[0], pixel[1], pixel[2]]
                                .map(|c| (c as u32 * alpha / 255) as u8);
                            pixel[0] = b;
                            pixel[1] = g;
                            pixel[2] = r;
                        }
                        self.cats = upload_bitmap(target, w, h, &bgra);
                    }
                }
                if let Some(cats) = &self.cats {
                    let size = cats.GetSize();
                    let fit = (width / size.width).max(height / size.height);
                    let (w, h) = (size.width * fit, size.height * fit);
                    target.DrawBitmap(
                        cats,
                        Some(&bounds((width - w) / 2.0, (height - h) / 2.0, w, h)),
                        opacity,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            }
        }
        Ok(())
    }
}

unsafe fn upload_bitmap(
    target: &ID2D1RenderTarget,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Option<ID2D1Bitmap> {
    target
        .CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(bgra.as_ptr().cast()),
            width * 4,
            &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            },
        )
        .ok()
}

unsafe fn animation_enabled(hwnd: HWND) -> bool {
    IsWindowVisible(hwnd) != 0
        && GetForegroundWindow() == GetAncestor(hwnd, GA_ROOT)
        && system_motion_enabled()
}

unsafe fn system_motion_enabled() -> bool {
    let mut enabled = 1i32;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut enabled as *mut i32).cast(),
        0,
    ) == 0
        || enabled != 0
}

/// Text on a filled accent: near-white on dark accents, near-black on light.
/// Black or white, whichever reads on `accent` (0xBBGGRR).
pub fn readable_on(accent: u32) -> u32 {
    let c = ink(accent);
    if 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b > 0.55 {
        0x1b1b1f
    } else {
        0xffffff
    }
}

fn canvas_on(accent: u32) -> D2D1_COLOR_F {
    let c = ink(accent);
    if 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b > 0.55 {
        ink(0x1f1b1b)
    } else {
        ink(0xffffff)
    }
}

/// Something the reader's right-click menu can copy.
pub enum Copyable {
    Image { png: Vec<u8>, svg: Option<String> },
    Tex(String),
    Table(String),
    Code(String),
}

/// What can be copied under a screen point of the reader.
pub unsafe fn copyables(hwnd: HWND, screen: POINT) -> Vec<Copyable> {
    let Some(state) = state(hwnd) else {
        return Vec::new();
    };
    let surface = state.borrow();
    let mut point = screen;
    ScreenToClient(hwnd, &mut point);
    let scale = 96.0 / surface.dpi;
    let (x, y) = surface.page_point(point.x as f32 * scale, point.y as f32 * scale);
    surface.copyables(x, y)
}

pub fn is_diagram(block: &Block) -> bool {
    block.kind == BlockKind::Code
        && matches!(
            block.language.as_str(),
            "mermaid" | "svg" | "smd-chart" | "smd-tree" | "smd-diagram"
        )
}

fn bounds(x: f32, y: f32, width: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

fn rect_d2d(rect: RECT) -> D2DRect {
    D2DRect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

fn ink(color: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (color & 255) as f32 / 255.0,
        g: ((color >> 8) & 255) as f32 / 255.0,
        b: ((color >> 16) & 255) as f32 / 255.0,
        a: 1.0,
    }
}

unsafe fn arrow(
    target: &ID2D1RenderTarget,
    text: &ID2D1SolidColorBrush,
    surface: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    direction: f32,
) {
    let point = Vector2 { X: x, Y: y };
    target.FillEllipse(
        &D2D1_ELLIPSE {
            point,
            radiusX: 10.0,
            radiusY: 10.0,
        },
        surface,
    );
    let tip = Vector2 {
        X: x + 2.0 * direction,
        Y: y,
    };
    for delta in [-4.0, 4.0] {
        target.DrawLine(
            Vector2 {
                X: x - 2.0 * direction,
                Y: y + delta,
            },
            tip,
            text,
            1.5,
            None::<&ID2D1StrokeStyle>,
        );
    }
}

pub unsafe fn create(hwnd: HWND, id: i32, colors: Colors) -> HWND {
    let instance = GetWindowLongPtrW(hwnd, GWLP_HINSTANCE) as _;
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: CLASS,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    });
    let reader = CreateWindowExW(
        0,
        CLASS,
        windows_sys::w!("Rendered note"),
        WS_CHILD | WS_TABSTOP | WS_CLIPSIBLINGS,
        0,
        0,
        0,
        0,
        hwnd,
        id as HMENU,
        instance,
        (&colors as *const Colors).cast(),
    );
    access::attach(reader);
    reader
}

#[path = "read_access.rs"]
mod access;

unsafe fn state(hwnd: HWND) -> Option<&'static RefCell<Surface>> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Surface>).as_ref()
}

pub unsafe fn anchor(hwnd: HWND) -> Anchor {
    state(hwnd)
        .map(|state| state.borrow().anchor())
        .unwrap_or_default()
}

pub unsafe fn clear(hwnd: HWND) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        surface.restore = Anchor::default();
        surface.pending = false;
        surface.loading = false;
        surface.animations.clear();
        surface.worker.cancel();
        surface.install(Arc::from([]), Vec::new(), BTreeMap::new());
    }
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn request(hwnd: HWND, preview: Preview, anchor: Anchor) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        surface.restore = if surface.blocks.is_empty() {
            anchor
        } else {
            surface.anchor()
        };
        surface.loading = true;
        surface.pending = false;
        surface.worker.request(preview);
    }
}

/// Draw inside Live's editor (see `Surface::embedded`).
pub unsafe fn embed(hwnd: HWND) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        surface.embedded = true;
        surface.zoom = 1.0;
        surface.layout_zoom = 1.0;
        surface.reported = 0;
        let anchor = Anchor { block: 0, offset: 0.0 };
        surface.restore = anchor;
        surface.reset_layout(anchor);
    }
}

/// The next document is a presenter slide: grow it to fill the screen.
pub unsafe fn fit(hwnd: HWND) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        surface.fit = true;
        surface.zoom = 1.0;
    }
}

pub unsafe fn center_media(hwnd: HWND) {
    if let Some(state) = state(hwnd) {
        state.borrow_mut().center_media = true;
    }
}

pub unsafe fn theme(hwnd: HWND, colors: Colors) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        surface.colors = colors;
        surface.fade_scrollbar = system_motion_enabled();
    }
    InvalidateRect(hwnd, null(), 0);
}

/// The window's monitor height in device-independent pixels.
pub unsafe fn logical_height(hwnd: HWND) -> f32 {
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return 900.0;
    }
    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
    (info.rcMonitor.bottom - info.rcMonitor.top) as f32 * 96.0 / dpi
}

pub unsafe fn reading(hwnd: HWND, reading: Reading, reduce_motion: bool) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        let reading = reading.sized(logical_height(hwnd)).normalized();
        if surface.typography.reading != reading {
            let anchor = surface.anchor();
            surface.typography.reading = reading;
            surface.spacing = read_layout::spacing(&surface.blocks, &surface.decorations, reading);
            surface.reset_layout(anchor);
        }
        if surface.reduce_motion != reduce_motion {
            surface.reduce_motion = reduce_motion;
            surface.animations.clear();
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn zoom(hwnd: HWND, percent: usize, center_lock: bool) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        let center = surface.scroll + surface.view_height() / 2.0;
        surface.zoom = percent as f32 / 100.0;
        surface.center_lock = center_lock;
        if center_lock {
            surface.horizontal_pan = 0.0;
        }
        surface.glide = None;
        surface.scroll = (center - surface.view_height() / 2.0).clamp(0.0, surface.max_scroll());
    }
    SetTimer(hwnd, SHARPEN_TIMER, 300, None);
    InvalidateRect(hwnd, null(), 0);
}

/// Tab or Shift+Tab in the page: true when the focus moved to one of its
/// controls, false past the last (the window moves focus on).
pub unsafe fn tab(hwnd: HWND, forward: bool) -> bool {
    access::tab(hwnd, forward)
}

/// Split's view of the page: its scroll, the most it scrolls, the block at
/// the top and the source anchors (UTF-16 offset, block).
pub unsafe fn split_view(hwnd: HWND) -> Option<(f32, f32, usize, Vec<(usize, usize)>)> {
    let surface = state(hwnd)?.try_borrow().ok()?;
    if surface.blocks.is_empty() || surface.loading {
        return None;
    }
    Some((surface.scroll, surface.max_scroll(), surface.block_at(surface.scroll), surface.source_blocks.clone()))
}

/// Where block `index` starts on the page.
pub unsafe fn block_top(hwnd: HWND, index: usize) -> Option<f32> {
    state(hwnd)?.try_borrow().ok()?.offsets.get(index).copied()
}

/// Scroll the page to `y` at once (Split following the source).
pub unsafe fn scroll_to(hwnd: HWND, y: f32) {
    let Some(state) = state(hwnd) else { return };
    let Ok(mut surface) = state.try_borrow_mut() else { return };
    let y = y.clamp(0.0, surface.max_scroll());
    if (surface.scroll - y).abs() < 0.5 && surface.glide.is_none() {
        return;
    }
    surface.glide = None;
    surface.scroll = y;
    drop(surface);
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn highlight(hwnd: HWND, source_position: Option<usize>) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        if surface.source_position != source_position {
            surface.source_position = source_position;
            surface.update_highlight();
            surface.follow_source();
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

/// What an agent sees: the text on screen and the selection, if any.
pub unsafe fn context(hwnd: HWND, limit: usize) -> (String, Option<String>) {
    let Some(state) = state(hwnd) else {
        return (String::new(), None);
    };
    let surface = state.borrow();
    let mut visible = String::new();
    for block in &surface.blocks[surface.range(0.0)] {
        if !visible.is_empty() {
            visible.push('\n');
        }
        visible.extend(block.runs.iter().map(|run| run.text.as_str()));
        if visible.chars().count() >= limit {
            break;
        }
    }
    let visible = visible.chars().take(limit).collect();
    let selection = surface
        .selected_text()
        .map(|text| text.chars().take(limit).collect());
    (visible, selection)
}

/// Show a brief note at the foot of the reader, as GTK's "Copied" toast.
pub unsafe fn toast(hwnd: HWND, text: &str) {
    if let Some(state) = state(hwnd) {
        state.borrow_mut().toast = Some(text.to_owned());
        SetTimer(hwnd, TOAST_TIMER, 1300, None);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// A Python cell's code, by block index.
pub unsafe fn cell_code(hwnd: HWND, index: usize) -> Option<String> {
    let state = state(hwnd)?;
    let surface = state.borrow();
    surface
        .tiles
        .get(&index)
        .and_then(|tile| tile.code.as_ref())
        .filter(|header| header.runnable)
        .map(|header| header.source.clone())
}

pub unsafe fn has_selection(hwnd: HWND) -> bool {
    state(hwnd).is_some_and(|state| {
        state
            .borrow()
            .selection
            .is_some_and(|(start, end)| start != end)
    })
}

pub unsafe fn select_all(hwnd: HWND) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        if !surface.blocks.is_empty() {
            surface.selection = Some(((0, 0), (surface.blocks.len() - 1, u32::MAX)));
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn find_matches(
    hwnd: HWND,
    search: &crate::find::Search,
    loose: bool,
) -> Vec<(usize, Range<u32>)> {
    let Some(state) = state(hwnd) else {
        return Vec::new();
    };
    state
        .borrow()
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(index, block)| {
            let text: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            search
                .matches(&text, loose)
                .into_iter()
                .map(move |range| (index, range))
        })
        .collect()
}

pub unsafe fn show_match(hwnd: HWND, search: Option<(usize, Range<u32>)>, all: Vec<(usize, Range<u32>)>) {
    if let Some(state) = state(hwnd) {
        let mut surface = state.borrow_mut();
        surface.search_all = all;
        if let Some((index, _)) = &search {
            if let Some(top) = surface.offsets.get(*index) {
                surface.scroll =
                    (top - surface.view_height() * 0.20).clamp(0.0, surface.max_scroll());
                surface.reveal_scrollbar(hwnd);
            }
        }
        surface.search = search;
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_CREATE {
        let setup = &*(l as *const CREATESTRUCTW);
        let colors = *(setup.lpCreateParams as *const Colors);
        let Ok(surface) = Surface::new(hwnd, colors) else {
            return -1;
        };
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Box::into_raw(Box::new(RefCell::new(surface))) as isize,
        );
        return 0;
    }
    if message == WM_NCDESTROY {
        KillTimer(hwnd, ANIMATION_TIMER);
        KillTimer(hwnd, SCROLLBAR_TIMER);
        let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<Surface>;
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
        }
        return DefWindowProcW(hwnd, message, w, l);
    }
    let Some(state) = state(hwnd) else {
        return DefWindowProcW(hwnd, message, w, l);
    };
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect);
            if rect.right > 0
                && rect.bottom > 0
                && paint.rcPaint.right > paint.rcPaint.left
                && paint.rcPaint.bottom > paint.rcPaint.top
            {
                let mut surface = state.borrow_mut();
                if surface.paint(hwnd, hdc, rect, paint.rcPaint).is_err() {
                    let brush = CreateSolidBrush(surface.colors.background);
                    FillRect(hdc, &paint.rcPaint, brush);
                    DeleteObject(brush);
                }
            }
            EndPaint(hwnd, &paint);
            return 0;
        }
        WM_SIZE => {}
        WM_SHOWWINDOW => {
            if w == 0 {
                KillTimer(hwnd, ANIMATION_TIMER);
                KillTimer(hwnd, SCROLLBAR_TIMER);
                let mut surface = state.borrow_mut();
                surface.scrollbar_activity = None;
                surface.animations.clear();
            }
            return DefWindowProcW(hwnd, message, w, l);
        }
        WM_TIMER if w == ANIMATION_TIMER => {
            KillTimer(hwnd, ANIMATION_TIMER);
            let damage = state.borrow().animation_damage;
            InvalidateRect(hwnd, &damage, 0);
            return 0;
        }
        WM_GETDLGCODE => return (DLGC_WANTARROWS | DLGC_WANTCHARS) as isize,
        reader::READY => {
            let mut surface = state.borrow_mut();
            match surface.worker.take() {
                Some(reader::Result::Document {
                    blocks,
                    anchors,
                    controls,
                }) => {
                    surface.loading = false;
                    surface.install(blocks, anchors, controls);
                    if !surface.embedded {
                        PostMessageW(GetParent(hwnd), crate::platform::FIND_DOCUMENT_READY, 0, 0);
                    }
                }
                Some(reader::Result::Visuals(visuals)) => surface.accept_visuals(visuals),
                None => return 0,
            }
        }
        WM_TIMER if w == SHARPEN_TIMER => {
            KillTimer(hwnd, SHARPEN_TIMER);
            use std::sync::atomic::Ordering;
            let mut surface = state.borrow_mut();
            // A settled zoom-out lays the page out again at the wider width.
            let fit = if REFIT.load(Ordering::Relaxed) && surface.zoom < 0.999 { surface.zoom } else { 1.0 };
            if (fit - surface.layout_zoom).abs() > 0.001 {
                let anchor = surface.anchor();
                surface.layout_zoom = fit;
                surface.reset_layout(anchor);
                InvalidateRect(hwnd, null(), 0);
            }
            // Device pixels per layout pixel, with a little headroom, in
            // half steps so small zoom changes do not typeset again.
            let needed = surface.zoom * surface.dpi / 96.0 * 1.15;
            let density = ((needed * 2.0).ceil() / 2.0).clamp(3.0, 8.0);
            let target = (density * 100.0) as u32;
            let current = crate::formulas::DENSITY.load(Ordering::Relaxed);
            crate::formulas::DENSITY.store(target, Ordering::Relaxed);
            if target > current {
                // Sharper copies replace the blurry ones in place.
                surface.pictures.clear();
                surface.bitmaps.clear();
                surface.pending = false;
                drop(surface);
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        WM_TIMER if w == TOAST_TIMER => {
            KillTimer(hwnd, TOAST_TIMER);
            state.borrow_mut().toast = None;
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        WM_TIMER if w == COPIED_TIMER => {
            KillTimer(hwnd, COPIED_TIMER);
            state.borrow_mut().copied = None;
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        WM_TIMER if w == SCROLLBAR_TIMER => {
            let surface = state.borrow();
            KillTimer(hwnd, SCROLLBAR_TIMER);
            if surface.scrollbar_drag.is_none()
                && !surface.scrollbar_hover
                && surface.scrollbar_opacity(Instant::now()) > 0.0
            {
                SetTimer(hwnd, SCROLLBAR_TIMER, 16, None);
            }
            surface.invalidate_scrollbar(hwnd);
            return 0;
        }
        WM_CAPTURECHANGED => {
            let mut surface = state.borrow_mut();
            surface.dragging = false;
            if surface.scrollbar_drag.take().is_some() {
                surface.reveal_scrollbar(hwnd);
                surface.invalidate_scrollbar(hwnd);
            }
            return 0;
        }
        WM_LBUTTONUP => {
            let clicked = {
                let mut surface = state.borrow_mut();
                let pressed = std::mem::take(&mut surface.pressed_text) && !surface.embedded;
                let scale = 96.0 / surface.dpi;
                let (x, y) = surface.page_point(l as i16 as f32 * scale, (l >> 16) as i16 as f32 * scale);
                let collapsed = surface.selection.is_none_or(|(a, b)| a == b);
                // In Live, as in its editor, a link opens with Ctrl+click;
                // a plain click edits the block.
                let follow = !surface.embedded || GetKeyState(VK_CONTROL as i32) < 0;
                let link = if collapsed && follow { surface.link_at(x, y) } else { None };
                // A plain click (no selection, no link) in the text: Split
                // puts the source caret at its block.
                if let (None, Some(((index, _), _)), true) = (&link, surface.selection, pressed) {
                    if collapsed {
                        PostMessageW(GetParent(hwnd), READER_SOURCE, index, 0);
                    }
                }
                link
            };
            ReleaseCapture();
            // A link inside the note (`#heading`, `\ref`'s `#eq-x`) scrolls here.
            if let Some(fragment) = clicked.as_deref().and_then(|target| target.strip_prefix('#')) {
                let mut surface = state.borrow_mut();
                if surface.embedded {
                    return 0;
                }
                // Anchor on the target itself: the blocks above may still be
                // estimates, and reflow keeps the anchored block in place.
                if let Some(block) = anchor_block(&surface.blocks, fragment) {
                    // Shaping the blocks near it corrects their estimated
                    // heights (and the scroll limit); settle in a few passes.
                    for _ in 0..8 {
                        surface.restore(Anchor { block, offset: 0.0 });
                        let before = surface.offsets.last().copied();
                        surface.prepare();
                        if surface.offsets.last().copied() == before {
                            break;
                        }
                    }
                    surface.restore(Anchor { block, offset: 0.0 });
                    surface.reveal_scrollbar(hwnd);
                    drop(surface);
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            if let Some(target) = clicked {
                if let Ok(mut slot) = CLICKED_LINK.lock() {
                    *slot = Some(target);
                }
                PostMessageW(GetParent(hwnd), READER_LINK, 0, 0);
            }
            return 0;
        }
        WM_SETCURSOR if (l & 0xffff) as u32 == HTCLIENT && state.borrow().hovered_link.is_some() => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        WM_MOUSEMOVE => {
            let mut surface = state.borrow_mut();
            let scale = 96.0 / surface.dpi;
            let x = l as i16 as f32 * scale;
            let y = (l >> 16) as i16 as f32 * scale;
            if let Some(offset) = surface.scrollbar_drag {
                if let Some(thumb) = surface.scrollbar_thumb() {
                    let track =
                        surface.viewport[1] - 2.0 * SCROLLBAR_INSET - (thumb.bottom - thumb.top);
                    let fraction = ((y - offset - SCROLLBAR_INSET) / track).clamp(0.0, 1.0);
                    surface.glide = None;
                    surface.scroll = fraction * surface.max_scroll();
                }
            } else if w & 1 != 0 && surface.dragging {
                let (x, y) = surface.page_point(x, y);
                if let Some(end) = surface.text_at(x, y) {
                    if let Some((_, current)) = &mut surface.selection {
                        *current = end;
                    }
                }
            } else {
                let (px, py) = surface.page_point(x, y);
                let link = surface.link_at(px, py);
                if link != surface.hovered_link {
                    surface.hovered_link = link;
                    surface.show_link_tip(hwnd);
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                }
                let hovered = x >= surface.viewport[0] - SCROLLBAR_ZONE
                    && surface.scrollbar_thumb().is_some();
                if surface.scrollbar_hover != hovered {
                    surface.scrollbar_hover = hovered;
                    if hovered {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut track);
                    } else {
                        surface.reveal_scrollbar(hwnd);
                    }
                    surface.invalidate_scrollbar(hwnd);
                }
                return 0;
            }
        }
        WM_MOUSELEAVE => {
            let mut surface = state.borrow_mut();
            if surface.hovered_link.take().is_some() {
                surface.show_link_tip(hwnd);
            }
            if surface.scrollbar_hover {
                surface.scrollbar_hover = false;
                surface.reveal_scrollbar(hwnd);
                surface.invalidate_scrollbar(hwnd);
            }
            return 0;
        }
        // Live's editor offers its own menu over its rendered blocks.
        WM_CONTEXTMENU if state.borrow().embedded => return DefWindowProcW(hwnd, message, w, l),
        // Wheel scrolling over a rendered block scrolls Live's editor.
        WM_MOUSEWHEEL | WM_KEYDOWN | WM_KEYUP | WM_CHAR if state.borrow().embedded => {
            return SendMessageW(GetParent(hwnd), message, w, l);
        }
        WM_CONTEXTMENU => {
            let point = if l == -1 {
                let mut cursor = POINT::default();
                GetCursorPos(&mut cursor);
                ((cursor.y as u16 as usize) << 16 | cursor.x as u16 as usize) as isize
            } else {
                l
            };
            PostMessageW(GetParent(hwnd), crate::platform::READER_MENU, 0, point);
            return 0;
        }
        WM_COPY => state.borrow().copy(hwnd),
        // Enter or Space acts on the focused control; Escape drops the ring.
        WM_KEYDOWN if matches!(w, 0x0D | 0x20) && state.borrow().focus.is_some() => {
            access::activate_focus(hwnd);
            return 0;
        }
        WM_KEYDOWN if w == 0x1B && state.borrow().focus.is_some() => {
            state.borrow_mut().focus = None;
        }
        WM_SETFOCUS | WM_KILLFOCUS => {}
        WM_KEYDOWN if GetKeyState(VK_CONTROL as i32) < 0 && matches!(w, 0x41 | 0x43) => {
            let mut surface = state.borrow_mut();
            if w == 0x43 {
                surface.copy(hwnd);
            } else if !surface.blocks.is_empty() {
                surface.selection = Some(((0, 0), (surface.blocks.len() - 1, u32::MAX)));
            }
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_KEYDOWN | WM_LBUTTONDOWN => {
            PostMessageW(GetParent(hwnd), READER_INPUT, 0, 0);
            let mut surface = state.borrow_mut();
            let scroll = surface.scroll;
            let page = surface.view_height();
            let delta = (w >> 16) as i16 as f32 / 120.0;
            let next = match message {
                WM_MOUSEHWHEEL => {
                    let mut point = POINT {
                        x: l as i16 as i32,
                        y: (l >> 16) as i16 as i32,
                    };
                    ScreenToClient(hwnd, &mut point);
                    let index = surface
                        .block_at(scroll + point.y as f32 * 96.0 / (surface.dpi * surface.zoom));
                    if surface.select_wide(index) {
                        surface.horizontal(delta * 72.0);
                    } else {
                        surface.pan(delta * 72.0);
                    }
                    scroll
                }
                WM_MOUSEWHEEL => {
                    let raw = (w >> 16) as i16 as i32;
                    if raw % 120 == 0 {
                        let goal = surface.scroll_goal() - delta * 96.0 / surface.zoom;
                        surface.glide_to(goal);
                        surface.reveal_scrollbar(hwnd);
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    }
                    // Touchpads send fine steps; Settings › Reading scales them.
                    surface.wheel += delta * 96.0
                        * TOUCHPAD_SPEED.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
                    let pixels = surface.wheel.trunc();
                    surface.wheel -= pixels;
                    if let Some(goal) = surface.glide {
                        surface.glide =
                            Some((goal - pixels / surface.zoom).clamp(0.0, surface.max_scroll()));
                        scroll
                    } else {
                        scroll - pixels / surface.zoom
                    }
                }
                WM_LBUTTONDOWN => {
                    surface.pressed_text = false;
                    surface.focus = None;
                    let dpi = surface.dpi;
                    let y = (l >> 16) as i16 as f32 * 96.0 / dpi;
                    let x = l as i16 as f32 * 96.0 / dpi;
                    if x >= surface.viewport[0] - SCROLLBAR_ZONE {
                        if let Some(thumb) = surface.scrollbar_thumb() {
                            surface.reveal_scrollbar(hwnd);
                            if (thumb.top..=thumb.bottom).contains(&y) {
                                surface.scrollbar_drag = Some(y - thumb.top);
                                SetCapture(hwnd);
                            } else {
                                let direction = if y < thumb.top { -1.0 } else { 1.0 };
                                surface.scroll = (scroll + direction * page * 0.9)
                                    .clamp(0.0, surface.max_scroll());
                            }
                            InvalidateRect(hwnd, null(), 0);
                            return 0;
                        }
                    }
                    let (x, y) = surface.page_point(x, y);
                    let index = surface.block_at(scroll + y);
                    let arrow = (surface.active_wide == Some(surface.group(index)))
                        .then(|| surface.arrow_hit(index, x, y))
                        .flatten();
                    surface.select_wide(index);
                    if let Some(delta) = arrow {
                        surface.horizontal(delta);
                    } else if !surface.embedded && surface.run_at(index, x, y) {
                        PostMessageW(GetParent(hwnd), crate::platform::READER_RUN, index, 0);
                    } else if let Some(number) = surface.summary_at(index, x, y) {
                        surface.toggle_details(number);
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    } else if surface.fold_at(index, x, y) {
                        if !surface.collapsed.remove(&index) {
                            surface.collapsed.insert(index);
                        }
                        if let Some(group) = surface.decorations[index].map(|slot| surface.callouts[slot].clone()) {
                            for block in group {
                                surface.tiles.remove(&block);
                            }
                        }
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    } else if let Some(copy) = surface.code_at(index, x, y) {
                        if copy {
                            if let Some(header) = surface
                                .tiles
                                .get(&index)
                                .and_then(|tile| tile.code.as_ref())
                            {
                                crate::clipboard::write_text(hwnd, &header.source);
                            }
                            surface.copied = Some(index);
                            SetTimer(hwnd, COPIED_TIMER, COPIED_MS, None);
                        } else {
                            if !surface.collapsed.remove(&index) {
                                surface.collapsed.insert(index);
                            }
                            surface.tiles.remove(&index);
                        }
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    } else if let Some((source, action)) = surface.step_at(index, x, y) {
                        if surface.embedded {
                            PostMessageW(GetParent(hwnd), EMBED_STEP, hwnd as usize, source as isize * 4 + action + 1);
                        } else {
                            PostMessageW(
                                GetParent(hwnd),
                                crate::platform::READER_STEP,
                                source,
                                action,
                            );
                        }
                        return 0;
                    } else if let Some(media) = surface
                        .media_at(index, x, y)
                        .filter(|_| surface.link_at(x, y).is_none())
                    {
                        if surface.embedded {
                            PostMessageW(GetParent(hwnd), EMBED_MEDIA, hwnd as usize, media as isize);
                        } else {
                            PostMessageW(GetParent(hwnd), crate::platform::READER_MEDIA, media, 0);
                        }
                        return 0;
                    } else if surface.embedded {
                        // Anywhere else edits the block, unless Ctrl+click
                        // is about to follow a link (on button up).
                        if GetKeyState(VK_CONTROL as i32) >= 0 || surface.link_at(x, y).is_none() {
                            PostMessageW(GetParent(hwnd), EMBED_CLICK, hwnd as usize, 0);
                        }
                        return 0;
                    } else {
                        surface.selection = surface.text_at(x, y).map(|point| (point, point));
                        surface.dragging = surface.selection.is_some();
                        surface.pressed_text = surface.dragging;
                        if surface.dragging {
                            SetCapture(hwnd);
                        }
                    }
                    if !surface.embedded {
                        SetFocus(hwnd);
                    }
                    scroll
                }
                _ => match w {
                    0x21 | 0x22 | 0x23 | 0x24 | 0x26 | 0x28 => {
                        let goal = surface.scroll_goal();
                        let to = match w {
                            0x21 => goal - page * 0.9,
                            0x22 => goal + page * 0.9,
                            0x23 => surface.max_scroll(),
                            0x24 => 0.0,
                            0x26 => goal - 36.0,
                            _ => goal + 36.0,
                        };
                        surface.glide_to(to);
                        surface.reveal_scrollbar(hwnd);
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    }
                    0x25 | 0x27 => {
                        let delta = if w == 0x25 { -72.0 } else { 72.0 };
                        if surface.active_wide.is_some() {
                            surface.horizontal(delta);
                        } else {
                            surface.pan(delta);
                        }
                        scroll
                    }
                    _ => return DefWindowProcW(hwnd, message, w, l),
                },
            };
            surface.scroll = next.clamp(0.0, surface.max_scroll());
            if surface.scroll != scroll {
                surface.reveal_scrollbar(hwnd);
            }
        }
        _ => return DefWindowProcW(hwnd, message, w, l),
    }
    InvalidateRect(hwnd, null(), 0);
    0
}

/// A block's height before it is shaped, from its length.
fn estimate(block: &Block, width: f32, zoom: f32) -> f32 {
    let units: usize = block.runs.iter().map(|run| run.text.len()).sum();
    let lines = if block.kind == BlockKind::Code {
        block
            .runs
            .iter()
            .map(|run| run.text.bytes().filter(|&ch| ch == b'\n').count())
            .sum::<usize>() as f32
            + 1.0
    } else {
        (units as f32 * 8.0 * zoom / width).ceil().max(1.0)
    };
    let extra = match block.kind {
        BlockKind::Heading => 42.0,
        BlockKind::TableRow => 10.0,
        _ => 17.0,
    };
    (lines * 26.0 + extra) * zoom
}

/// A Run pill's size for a label `text_width` wide.
fn run_pill(em: f32, text_width: f32) -> (f32, f32) {
    (text_width + em * 1.6, em * 1.9)
}
