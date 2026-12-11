//! Python cells in Read, as GTK's: a ```` ```python ```` block's header has a
//! play button (a stop button while it runs), and the cell's printed output,
//! errors and Matplotlib figures show in a box inside the code block.
//! Nothing runs on open or export, only after Run. `crate::python` runs it.
//!
//! The controls are links in the text (`reze-python:…`), so the app's link
//! handler reaches `follow`; the app repaints Read when a cell finishes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringAttachmentConveniences, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSMutableParagraphStyle, NSParagraphStyle, NSParagraphStyleAttributeName, NSTextAlignment, NSTextAttachment, NSTextBlock,
    NSTextBlockDimension, NSTextBlockLayer, NSTextBlockValueType, NSTextTab, NSTextTable, NSTextTableBlock, NSTextTableLayoutAlgorithm,
};
use objc2_foundation::{NSArray, NSAttributedString, NSDictionary, NSMutableAttributedString, NSPoint, NSRange, NSRect, NSRectEdge, NSSize, NSString};

use crate::python::{self, Output, Progress};
use crate::style::Ink;

/// The links the controls carry: `reze-python:run:<cell>`,
/// `reze-python:install:<cell>` and `reze-python:settings`.
pub const LINK: &str = "reze-python:";

/// What the app is asked to do.
pub enum Event {
    /// A cell started or finished: paint Read again where it is.
    Repaint,
    /// Open Settings › Python.
    Settings,
}

enum State {
    Running(Arc<AtomicBool>),
    Done(Result<Output, String>),
}

enum Install {
    Busy(String),
    Done(String),
    Failed(String),
}

#[derive(Default)]
struct Cells {
    states: HashMap<u64, State>,
    /// Each cell's code and folder, as Read last drew it.
    sources: HashMap<u64, (String, Option<PathBuf>)>,
    installs: HashMap<u64, Install>,
    /// The folder of the note last shown, whose `.venv` Settings lists.
    folder: Option<PathBuf>,
    host: Option<Rc<dyn Fn(Event)>>,
    /// The probe's "click" has been made.
    probed: bool,
}

thread_local! {
    static CELLS: RefCell<Cells> = RefCell::default();
}

/// How the app hears about cells.
pub fn connect(host: impl Fn(Event) + 'static) {
    CELLS.with(|cells| cells.borrow_mut().host = Some(Rc::new(host)));
}

fn notify(event: Event) {
    let host = CELLS.with(|cells| cells.borrow().host.clone());
    if let Some(host) = host {
        host(event);
    }
}

/// A fenced block Read runs as a Python cell.
pub fn is_cell(language: &str) -> bool {
    matches!(language.trim().to_ascii_lowercase().as_str(), "python" | "py")
}

fn key(code: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    code.hash(&mut hasher);
    hasher.finish()
}

/// The folder Settings › Python looks in for a `.venv`.
pub fn folder() -> Option<PathBuf> {
    CELLS.with(|cells| cells.borrow().folder.clone())
}

/// A link the controls carry: handled here when it is one (`true`).
pub fn follow(target: &str) -> bool {
    let Some(rest) = target.strip_prefix(LINK) else { return false };
    if rest == "settings" {
        notify(Event::Settings);
    } else if let Some(cell) = rest.strip_prefix("run:").and_then(|cell| cell.parse::<u64>().ok()) {
        let running = CELLS.with(|cells| match cells.borrow().states.get(&cell) {
            Some(State::Running(stop)) => Some(stop.clone()),
            _ => None,
        });
        match running {
            Some(stop) => stop.store(true, Ordering::Relaxed),
            None => start(cell),
        }
    } else if let Some(cell) = rest.strip_prefix("install:").and_then(|cell| cell.parse::<u64>().ok()) {
        install(cell);
    }
    true
}

/// Run a cell off the main thread; Read shows its stop button meanwhile.
fn start(cell: u64) {
    let Some((code, folder)) = CELLS.with(|cells| cells.borrow().sources.get(&cell).cloned()) else { return };
    let stop = Arc::new(AtomicBool::new(false));
    CELLS.with(|cells| cells.borrow_mut().states.insert(cell, State::Running(stop.clone())));
    notify(Event::Repaint);
    spawn(
        move |_| python::run(python::interpreter().as_deref(), &code, folder.as_deref(), &stop),
        |_| {},
        move |result| {
            CELLS.with(|cells| {
                let mut cells = cells.borrow_mut();
                cells.installs.remove(&cell);
                cells.states.insert(cell, State::Done(result));
            });
            notify(Event::Repaint);
        },
    );
}

/// "Install numpy" under a cell that could not import it: installs into the
/// cell's Python, or opens Settings › Python when that Python takes no
/// packages (externally managed, no pip).
fn install(cell: u64) {
    let module = CELLS.with(|cells| match cells.borrow().states.get(&cell) {
        Some(State::Done(Ok(output))) => output.missing.clone(),
        _ => None,
    });
    let Some(module) = module else { return };
    let package = python::package_for_module(&module).to_owned();
    if CELLS.with(|cells| matches!(cells.borrow().installs.get(&cell), Some(Install::Busy(_)))) {
        return;
    }
    CELLS.with(|cells| cells.borrow_mut().installs.insert(cell, Install::Busy(format!("Installing {package}…"))));
    notify(Event::Repaint);
    let name = package.clone();
    spawn(
        move |report| {
            let cancel = AtomicBool::new(false);
            let Some(found) = python::interpreter().and_then(|path| python::resolve(&path)).and_then(|path| python::probe(&path)) else {
                return Err(None);
            };
            if found.managed || !found.pip {
                return Err(None);
            }
            python::pip(&found.path, &["install", &name], &cancel, report).map_err(Some)?;
            Ok(python::packages(&found.path)
                .into_iter()
                .find(|(installed, _)| installed.eq_ignore_ascii_case(&name) || installed.replace('_', "-").eq_ignore_ascii_case(&name))
                .map(|(_, version)| version)
                .unwrap_or_default())
        },
        |_| {},
        move |result: Result<String, Option<String>>| {
            let state = match result {
                Ok(version) => Some(Install::Done(format!("{package} {version} installed."))),
                Err(Some(_)) => Some(Install::Failed(format!("Couldn't install {package}."))),
                Err(None) => None,
            };
            CELLS.with(|cells| {
                let mut cells = cells.borrow_mut();
                match state {
                    Some(state) => cells.installs.insert(cell, state),
                    None => cells.installs.remove(&cell),
                };
            });
            if CELLS.with(|cells| !cells.borrow().installs.contains_key(&cell)) {
                notify(Event::Settings);
            }
            notify(Event::Repaint);
        },
    );
}

/// Run `work` on a thread; `progress` and `done` are called on the main
/// thread (a timer polls for them, as GTK's main-loop source does).
pub fn spawn<T: Send + 'static>(
    work: impl FnOnce(&dyn Fn(Progress)) -> T + Send + 'static,
    progress: impl Fn(Progress) + 'static,
    done: impl FnOnce(T) + 'static,
) {
    enum Message<T> {
        Progress(Progress),
        Done(T),
    }
    let (sender, receiver) = std::sync::mpsc::channel::<Message<T>>();
    std::thread::spawn(move || {
        let report_to = sender.clone();
        let report = move |step: Progress| {
            let _ = report_to.send(Message::Progress(step));
        };
        let result = work(&report);
        let _ = sender.send(Message::Done(result));
    });
    let done = RefCell::new(Some(done));
    let block = RcBlock::new(move |timer: std::ptr::NonNull<objc2_foundation::NSTimer>| loop {
        match receiver.try_recv() {
            Ok(Message::Progress(step)) => progress(step),
            Ok(Message::Done(result)) => {
                unsafe { timer.as_ref() }.invalidate();
                if let Some(done) = done.borrow_mut().take() {
                    done(result);
                }
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                unsafe { timer.as_ref() }.invalidate();
                return;
            }
        }
    });
    unsafe {
        let timer = objc2_foundation::NSTimer::timerWithTimeInterval_repeats_block(0.06, true, &block);
        // In the common modes, so a cell finishing while a menu is open still shows.
        objc2_foundation::NSRunLoop::mainRunLoop().addTimer_forMode(&timer, objc2_foundation::NSRunLoopCommonModes);
    }
}

fn hex(color: &NSColor) -> String {
    let [r, g, b] = rgb(color);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn rgb(color: &NSColor) -> [u8; 3] {
    let srgb = objc2_app_kit::NSColorSpace::sRGBColorSpace();
    let color = color.colorUsingColorSpace(&srgb).unwrap_or_else(|| objc2::Message::retain(color));
    let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(color.redComponent()), byte(color.greenComponent()), byte(color.blueComponent())]
}

/// GTK's error red (`callout_color` for errors), for a failed cell.
fn error_color(ink: &Ink) -> Retained<NSColor> {
    let rgb: u32 = if ink.dark { 0xdf6f72 } else { 0xa52b30 };
    let channel = |shift: u32| f64::from((rgb >> shift) & 0xff) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(channel(16), channel(8), channel(0), 1.0)
}

fn append(out: &NSMutableAttributedString, text: &str, font: &NSFont, color: &NSColor, para: &NSParagraphStyle) -> NSRange {
    let start = out.length();
    let keys: [&NSString; 3] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
    let values: [&AnyObject; 3] = [font, color, para];
    let attributes = NSDictionary::from_slices(&keys, &values);
    let piece = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
    out.appendAttributedString(&piece);
    NSRange::new(start, out.length() - start)
}

fn link(out: &NSMutableAttributedString, range: NSRange, target: &str, tip: &str) {
    unsafe {
        out.addAttribute_value_range(objc2_app_kit::NSLinkAttributeName, &NSString::from_str(target), range);
        out.addAttribute_value_range(objc2_app_kit::NSCursorAttributeName, &objc2_app_kit::NSCursor::pointingHandCursor(), range);
        if !tip.is_empty() {
            out.addAttribute_value_range(objc2_app_kit::NSToolTipAttributeName, &NSString::from_str(tip), range);
        }
    }
}

fn picture(svg: &str, scale: f64, size: (f64, f64), rise: f64) -> Option<Retained<NSAttributedString>> {
    let (image, (width, height)) = crate::figures::svg_image(svg, scale, |_| size)?;
    image.setSize(NSSize::new(width, height));
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(&image));
    attachment.setBounds(NSRect::new(NSPoint::new(0.0, rise), NSSize::new(width, height)));
    Some(NSAttributedString::attributedStringWithAttachment(&attachment))
}

/// The probe runs cells without a click: `REZE_PROBE_RUN_CELLS=all` runs
/// each as Read first draws it (waiting for it), `click` starts the first
/// one as a click would.
fn probe_run(cell: u64) {
    let Some(mode) = std::env::var_os("REZE_PROBE_RUN_CELLS") else { return };
    if CELLS.with(|cells| cells.borrow().states.contains_key(&cell)) {
        return;
    }
    if mode == "all" {
        let Some((code, folder)) = CELLS.with(|cells| cells.borrow().sources.get(&cell).cloned()) else { return };
        let result = python::run(python::interpreter().as_deref(), &code, folder.as_deref(), &AtomicBool::new(false));
        CELLS.with(|cells| cells.borrow_mut().states.insert(cell, State::Done(result)));
    } else if mode == "click" && !CELLS.with(|cells| std::mem::replace(&mut cells.borrow_mut().probed, true)) {
        // After this paint, as the click lands on a drawn button.
        let block = RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            eprintln!("reze-probe cell run");
            start(cell);
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.5, false, &block) };
    }
}

/// The right tab stop the play button sits at: set on the language line's
/// paragraph before its text, as a paragraph takes its style from its first
/// character.
pub fn tabs(label: &NSMutableParagraphStyle, width: f64) {
    let at = (width - 12.0).max(40.0);
    let tabs = [unsafe { NSTextTab::initWithTextAlignment_location_options(NSTextTab::alloc(), NSTextAlignment::Right, at, &NSDictionary::new()) }];
    label.setTabStops(Some(&NSArray::from_retained_slice(&tabs)));
}

/// The play (or stop) button at the right end of a cell's language line:
/// `label` is that line's paragraph, `width` the code box's text width.
pub fn button(out: &NSMutableAttributedString, label: &NSMutableParagraphStyle, code: &str, folder: Option<&Path>, ink: &Ink, scale: f64, width: f64) {
    let cell = key(code);
    CELLS.with(|cells| {
        let mut cells = cells.borrow_mut();
        cells.sources.insert(cell, (code.to_owned(), folder.map(Path::to_path_buf)));
        if folder.is_some() {
            cells.folder = folder.map(Path::to_path_buf);
        }
    });
    probe_run(cell);
    let running = CELLS.with(|cells| matches!(cells.borrow().states.get(&cell), Some(State::Running(_))));
    let size = (crate::style::body() * 1.25).round();
    let accent = hex(&ink.accent);
    let glyph = if running {
        format!(r#"<rect x="{0}" y="{0}" width="{1}" height="{1}" rx="2" fill="{accent}"/>"#, size * 0.34, size * 0.32)
    } else {
        let (left, top, bottom, tip) = (size * 0.38, size * 0.3, size * 0.7, size * 0.72);
        format!(r#"<path d="M{left} {top} L{tip} {mid} L{left} {bottom} Z" fill="{accent}" stroke="{accent}" stroke-width="{round}" stroke-linejoin="round"/>"#, mid = size / 2.0, round = size * 0.06)
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}"><circle cx="{half}" cy="{half}" r="{half}" fill="{accent}" fill-opacity="0.14"/>{glyph}</svg>"#,
        half = size / 2.0
    );
    // `tabs` set the stop before the label was written.
    let _ = width;
    let font = NSFont::systemFontOfSize(crate::style::body() * 0.72);
    append(out, "\t", &font, &ink.muted, label);
    let Some(drawn) = picture(&svg, scale, (size, size), -0.3 * size) else { return };
    let start = out.length();
    out.appendAttributedString(&drawn);
    let range = NSRange::new(start, out.length() - start);
    unsafe { out.addAttribute_value_range(NSParagraphStyleAttributeName, label, range) };
    let tip = if running { "Stop" } else { "Run this Python cell locally" };
    link(out, range, &format!("{LINK}run:{cell}"), tip);
}

/// The cell's output box, inside its code block (`code` the paragraph the
/// code sits in), once the cell has run.
pub fn output(out: &NSMutableAttributedString, code_para: &NSParagraphStyle, code: &str, ink: &Ink, scale: f64, width: f64) {
    let cell = key(code);
    let done = CELLS.with(|cells| match cells.borrow().states.get(&cell) {
        Some(State::Done(result)) => Some(result.clone()),
        _ => None,
    });
    let Some(result) = done else { return };
    let install = CELLS.with(|cells| match cells.borrow().installs.get(&cell) {
        Some(Install::Busy(text)) => Some((text.clone(), false)),
        Some(Install::Done(text)) => Some((text.clone(), false)),
        Some(Install::Failed(text)) => Some((text.clone(), true)),
        None => None,
    });
    let failed = !matches!(&result, Ok(output) if output.ok);
    let red = error_color(ink);
    // GTK's `.cell-output`: a quieter box with a hairline (red when the
    // cell failed), padded, a little below the code.
    // A one-cell table as wide as the code: a lone text block would shrink
    // to its narrowest line (one character per line).
    let holder = NSTextTable::new();
    holder.setNumberOfColumns(1);
    holder.setLayoutAlgorithm(NSTextTableLayoutAlgorithm::AutomaticLayoutAlgorithm);
    holder.setValue_type_forDimension(100.0, NSTextBlockValueType::PercentageValueType, NSTextBlockDimension::Width);
    let cell_box = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(NSTextTableBlock::alloc(), &holder, 0, 1, 0, 1);
    let boxed: Retained<NSTextBlock> = Retained::into_super(cell_box);
    let fill = if failed { red.colorWithAlphaComponent(0.06) } else { ink.text.colorWithAlphaComponent(0.045) };
    boxed.setBackgroundColor(Some(&fill));
    let absolute = NSTextBlockValueType::AbsoluteValueType;
    let edge = if failed { red.colorWithAlphaComponent(0.55) } else { ink.line.colorWithAlphaComponent(0.45) };
    for side in [NSRectEdge::MinX, NSRectEdge::MaxX, NSRectEdge::MinY, NSRectEdge::MaxY] {
        boxed.setWidth_type_forLayer_edge(1.0, absolute, NSTextBlockLayer::Border, side);
        boxed.setBorderColor_forEdge(Some(&edge), side);
    }
    for (side, pad) in [(NSRectEdge::MinX, 14.0), (NSRectEdge::MaxX, 14.0), (NSRectEdge::MinY, 10.0), (NSRectEdge::MaxY, 10.0)] {
        boxed.setWidth_type_forLayer_edge(pad, absolute, NSTextBlockLayer::Padding, side);
    }
    boxed.setWidth_type_forLayer_edge(12.0, absolute, NSTextBlockLayer::Margin, NSRectEdge::MinY);
    let mut blocks: Vec<Retained<NSTextBlock>> = code_para.textBlocks().to_vec();
    blocks.push(boxed);
    let para = NSMutableParagraphStyle::new();
    para.setTextBlocks(&NSArray::from_retained_slice(&blocks));
    para.setLineHeightMultiple(1.15);
    para.setParagraphSpacing(4.0);
    // A figure's line at its own height (a line-height multiple would add
    // space above a tall plot).
    let figure_para = NSMutableParagraphStyle::new();
    figure_para.setTextBlocks(&NSArray::from_retained_slice(&blocks));
    figure_para.setParagraphSpacing(4.0);
    let mono = crate::chrome::mono(crate::style::body() * 0.72, 400.0);
    let bold = NSFont::boldSystemFontOfSize(crate::style::body() * 0.66);
    let text = |content: &str, color: &NSColor| {
        append(out, &format!("{}\n", content.trim_end()), &mono, color, &para);
    };
    let action = |label: &str, target: &str| {
        let range = append(out, label, &bold, &ink.accent, &para);
        link(out, range, target, "");
        append(out, "\n", &bold, &ink.accent, &para);
    };
    let room = (width - 30.0).max(160.0);
    let mut shown = false;
    match result {
        Err(reason) => {
            text(&reason, &red);
            if reason == python::NOT_SET_UP {
                action("Set up Python", &format!("{LINK}settings"));
            }
        }
        Ok(output) => {
            if !output.stdout.is_empty() {
                text(&output.stdout, &ink.text);
                shown = true;
            }
            if let Some(module) = &output.missing {
                text(&format!("{module} isn't installed for this Python."), &red);
                match &install {
                    Some((status, failed)) => text(status, if *failed { &red } else { &ink.muted }),
                    None => action(&format!("Install {}", python::package_for_module(module)), &format!("{LINK}install:{cell}")),
                }
                shown = true;
            } else if !output.stderr.is_empty() {
                text(&output.stderr, if output.ok { &ink.muted } else { &red });
                shown = true;
            }
            for svg in &output.figures {
                // Matplotlib's own size, narrowed to the box, in the page's colours.
                let svg = crate::visual::themed(svg, &ink.media);
                let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()) else { continue };
                let (natural, tall) = (f64::from(tree.size().width()), f64::from(tree.size().height()));
                let wide = natural.min(room);
                let high = (tall * wide / natural.max(1.0)).round();
                if let Some(drawn) = picture(&svg, scale, (wide, high), 0.0) {
                    let start = out.length();
                    out.appendAttributedString(&drawn);
                    unsafe { out.addAttribute_value_range(NSParagraphStyleAttributeName, &figure_para, NSRange::new(start, out.length() - start)) };
                    append(out, "\n", &mono, &ink.text, &figure_para);
                    shown = true;
                }
            }
            if !shown {
                text("The cell ran without output.", &ink.muted);
            }
        }
    }
}
