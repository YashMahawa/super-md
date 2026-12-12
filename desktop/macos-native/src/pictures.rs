//! The main thread's side of `render_cache`: Read asks here for a
//! formula, figure or picture as a text attachment. What is drawn already
//! comes back at once (its image kept, so a repaint makes none anew); what
//! is not comes back as a placeholder of the right size where known, its
//! job queued and its character tagged with a slot, so the view fills it in
//! place when the drawing thread is done (`fill`).
//!
//! Outside `deferring(true, ..)` (the presenter, a nested reader) a missing
//! picture is drawn on the spot, as before.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::{NSAttributedStringAttachmentConveniences, NSImage, NSTextAttachment};
use objc2_foundation::{NSAttributedString, NSCopying, NSData, NSMutableAttributedString, NSNumber, NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::render_cache::{self as cache, FileKey, FormulaKey, Got, Job, RasterKey, Stamp, SvgKey};

/// The attribute on a placeholder's character: its slot's number.
pub const SLOT: &str = "RezeSlot";

/// How a figure takes the room it is given.
#[derive(Clone, Debug)]
pub enum Fit {
    /// A fenced block's figure (`visual::fit_block`).
    Block { language: String, room: f64, max_height: f64 },
    /// A picture file, shrunk to the room (`layout::fit`).
    Picture { room: f64 },
}

impl Fit {
    fn size(&self, natural: (f64, f64)) -> (f64, f64) {
        match self {
            Fit::Block { language, room, max_height } => crate::visual::fit_block(language, natural, *room, *max_height),
            Fit::Picture { room } => crate::layout::fit(natural, *room),
        }
    }

    fn room(&self) -> f64 {
        match self {
            Fit::Block { room, .. } | Fit::Picture { room } => *room,
        }
    }
}

/// A placeholder waiting for its picture.
#[derive(Clone, Debug)]
pub enum Slot {
    Formula(FormulaKey),
    Figure { svg: SvgKey, fit: Fit, scale: f64 },
    Bitmap { file: FileKey, room: f64 },
}

/// A view's placeholders, by slot number, and whether one sits where its
/// size changes more than its own line (a table cell, measured once).
#[derive(Default)]
pub struct Slots {
    pub slots: Vec<Slot>,
    pub relayout: Vec<bool>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum ImageKey {
    Formula(FormulaKey),
    Raster(RasterKey),
    File(FileKey),
}

thread_local! {
    static DEFER: Cell<bool> = const { Cell::new(false) };
    /// Placeholders are being made where a late size moves more than the line.
    static RELAYOUT: Cell<bool> = const { Cell::new(false) };
    static JOBS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    static SLOTS: RefCell<Slots> = RefCell::new(Slots::default());
    static IMAGES: RefCell<HashMap<ImageKey, (Retained<NSImage>, (f64, f64))>> = RefCell::new(HashMap::new());
    /// The last raster of each SVG, shown stretched while a new size draws.
    static LAST: RefCell<HashMap<u64, Retained<NSImage>>> = RefCell::new(HashMap::new());
}

/// Run `make` with missing pictures deferred (`true`) or drawn now.
pub fn deferring<R>(on: bool, make: impl FnOnce() -> R) -> R {
    let before = DEFER.with(|defer| defer.replace(on));
    let out = make();
    DEFER.with(|defer| defer.set(before));
    out
}

/// Placeholders made inside `make` are flagged for a relayout when filled.
pub fn relayout<R>(make: impl FnOnce() -> R) -> R {
    let before = RELAYOUT.with(|flag| flag.replace(true));
    let out = make();
    RELAYOUT.with(|flag| flag.set(before));
    out
}

/// Start a new top-level render: its slots start at zero.
pub fn begin() {
    SLOTS.with(|slots| *slots.borrow_mut() = Slots::default());
}

/// The slots the last render made.
pub fn take_slots() -> Slots {
    SLOTS.with(|slots| std::mem::take(&mut *slots.borrow_mut()))
}

/// The jobs queued since the last call.
pub fn take_jobs() -> Vec<Job> {
    JOBS.with(|jobs| std::mem::take(&mut *jobs.borrow_mut()))
}

fn want(job: Job) {
    if DEFER.with(Cell::get) {
        JOBS.with(|jobs| jobs.borrow_mut().push(job));
    } else {
        cache::run_now(vec![job]);
    }
}

fn deferred() -> bool {
    DEFER.with(Cell::get)
}

fn image_from(png: &cache::Png) -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png.png))?;
    image.setSize(NSSize::new(png.width, png.height));
    Some(image)
}

fn kept(key: &ImageKey) -> Option<(Retained<NSImage>, (f64, f64))> {
    IMAGES.with(|images| images.borrow().get(key).cloned())
}

fn keep(key: ImageKey, image: &Retained<NSImage>, size: (f64, f64)) {
    IMAGES.with(|images| {
        let mut images = images.borrow_mut();
        if images.len() > 8000 {
            images.clear();
        }
        images.insert(key, (image.clone(), size));
    });
}

fn attachment(image: &NSImage, bounds: NSRect) -> Retained<NSTextAttachment> {
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(image));
    attachment.setBounds(bounds);
    attachment
}

/// An image that draws nothing, `size` big.
fn blank(size: (f64, f64)) -> Retained<NSImage> {
    NSImage::initWithSize(NSImage::alloc(), NSSize::new(size.0.max(1.0), size.1.max(1.0)))
}

/// `attachment` as one character, tagged with a new slot when `slot` is given.
fn tagged(attachment: &NSTextAttachment, slot: Option<Slot>) -> Retained<NSAttributedString> {
    let piece = NSAttributedString::attributedStringWithAttachment(attachment);
    let Some(slot) = slot else { return piece };
    let number = SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        slots.slots.push(slot);
        slots.relayout.push(RELAYOUT.with(Cell::get));
        slots.slots.len() - 1
    });
    let marked = NSMutableAttributedString::from_attributed_nsstring(&piece);
    unsafe { marked.addAttribute_value_range(&NSString::from_str(SLOT), &NSNumber::new_usize(number), NSRange::new(0, marked.length())) };
    objc2::rc::Retained::into_super(marked)
}

/// The engine has typeset these already, or will in one pass now (outside
/// deferring); a reader calls this first so formulas go to the engine in
/// one batch.
pub fn typeset_ahead(snippets: &[(String, bool)]) {
    if deferred() {
        return;
    }
    let missing: Vec<Job> = snippets
        .iter()
        .filter(|(tex, display)| matches!(cache::lookup_engine(tex, *display), Got::Missing))
        .map(|(tex, display)| Job::Formula(FormulaKey::new(tex, *display, 18.0, 1.0, [0, 0, 0])))
        .collect();
    if !missing.is_empty() {
        cache::run_now(missing);
    }
}

/// A formula for text at `size` on a `scale` screen in `ink`: its
/// attachment, a placeholder, or `None` when it does not typeset.
pub fn formula(tex: &str, display: bool, size: f64, scale: f64, ink: [u8; 3]) -> Option<Retained<NSAttributedString>> {
    let key = FormulaKey::new(tex, display, size, scale, ink);
    match formula_attachment(&key) {
        Got::Ready(attachment) => Some(tagged(&attachment, None)),
        Got::Failed => None,
        Got::Missing => {
            // Its exact place when the engine has typeset it (a new size
            // or colour), else a guess; drawn when it lands.
            let place = match cache::lookup_engine(tex, display) {
                Got::Ready(image) => cache::metrics(&image, size),
                Got::Failed => return None,
                Got::Missing => cache::estimate(tex, display, size),
            };
            let bounds = NSRect::new(NSPoint::new(0.0, -place.descent), NSSize::new(place.width, place.height));
            Some(tagged(&attachment(&blank((place.width, place.height)), bounds), Some(Slot::Formula(key))))
        }
    }
}

fn formula_attachment(key: &FormulaKey) -> Got<Retained<NSTextAttachment>> {
    let image_key = ImageKey::Formula(key.clone());
    let image = match kept(&image_key) {
        Some((image, _)) => image,
        None => {
            let mut found = cache::lookup_formula(key);
            if matches!(found, Got::Missing) && !deferred() {
                want(Job::Formula(key.clone()));
                found = cache::lookup_formula(key);
            }
            match found {
                Got::Ready(png) => {
                    let Some(image) = image_from(&png) else { return Got::Failed };
                    keep(image_key, &image, (png.width, png.height));
                    image
                }
                Got::Failed => return Got::Failed,
                Got::Missing => {
                    want(Job::Formula(key.clone()));
                    return Got::Missing;
                }
            }
        }
    };
    let Got::Ready(engine) = cache::lookup_engine(&key.tex, key.display) else { return Got::Failed };
    let place = cache::metrics(&engine, key.size());
    Got::Ready(attachment(&image, NSRect::new(NSPoint::new(0.0, -place.descent), NSSize::new(place.width, place.height))))
}

/// A fenced block's figure (`visual::svg`) fitted by `fit`: its
/// attachment (and size), a placeholder, or `None` when it does not draw.
pub fn figure(svg: SvgKey, fit: Fit, scale: f64) -> Option<(Retained<NSAttributedString>, (f64, f64))> {
    match figure_attachment(&svg, &fit, scale) {
        Got::Ready((attachment, size)) => Some((tagged(&attachment, None), size)),
        Got::Failed => None,
        Got::Missing => {
            let (image, size) = figure_placeholder(&svg, &fit, scale);
            let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.0, size.1));
            Some((tagged(&attachment(&image, bounds), Some(Slot::Figure { svg, fit, scale })), size))
        }
    }
}

/// While a figure draws: the last drawing of it stretched to its new size,
/// else an empty space (a guess at its size).
fn figure_placeholder(svg: &SvgKey, fit: &Fit, _scale: f64) -> (Retained<NSImage>, (f64, f64)) {
    if let Got::Ready(found) = cache::lookup_svg(svg) {
        let size = fit.size(found.natural);
        if let Some(last) = LAST.with(|last| last.borrow().get(&found.id).cloned()) {
            let copy: Retained<NSImage> = last.copy();
            copy.setSize(NSSize::new(size.0, size.1));
            return (copy, size);
        }
        return (blank(size), size);
    }
    let width = fit.room().min(480.0);
    (blank((width, 0.5 * width)), (width, 0.5 * width))
}

fn figure_attachment(svg: &SvgKey, fit: &Fit, scale: f64) -> Got<(Retained<NSTextAttachment>, (f64, f64))> {
    let mut found = cache::lookup_svg(svg);
    if matches!(found, Got::Missing) {
        want(Job::Svg(svg.clone()));
        found = cache::lookup_svg(svg);
    }
    let shape = match found {
        Got::Ready(shape) => shape,
        Got::Failed => return Got::Failed,
        Got::Missing => return Got::Missing,
    };
    let size = fit.size(shape.natural);
    if size.0 < 1.0 || size.1 < 1.0 {
        return Got::Failed;
    }
    let key = RasterKey::new(shape.id, size, scale);
    let image_key = ImageKey::Raster(key.clone());
    let image = match kept(&image_key) {
        Some((image, _)) => image,
        None => {
            let mut drawn = cache::lookup_raster(&key);
            if matches!(drawn, Got::Missing) {
                want(Job::Raster(key.clone()));
                drawn = cache::lookup_raster(&key);
            }
            match drawn {
                Got::Ready(png) => {
                    let Some(image) = image_from(&png) else { return Got::Failed };
                    keep(image_key, &image, size);
                    LAST.with(|last| {
                        let mut last = last.borrow_mut();
                        if last.len() > 500 {
                            last.clear();
                        }
                        last.insert(shape.id, image.clone());
                    });
                    image
                }
                Got::Failed => return Got::Failed,
                Got::Missing => return Got::Missing,
            }
        }
    };
    Got::Ready((attachment(&image, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.0, size.1))), size))
}

thread_local! {
    /// The open note's own pictures (a portable `.smd`): each name's
    /// stand-in path and stamp, and what the set was made from.
    static ASSETS: RefCell<(u64, HashMap<String, (std::path::PathBuf, Stamp)>)> = RefCell::new((0, HashMap::new()));
}

fn quick_hash(name: &str, data: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hasher);
    data.len().hash(&mut hasher);
    // The ends and some of the middle: a different picture differs there.
    let bytes = data.as_bytes();
    for at in [0, bytes.len() / 3, bytes.len() / 2, 2 * bytes.len() / 3, bytes.len().saturating_sub(256)] {
        bytes[at.min(bytes.len())..(at + 256).min(bytes.len())].hash(&mut hasher);
    }
    hasher.finish()
}

/// The note being shown keeps these pictures inside it (`None`: a plain
/// Markdown note); readers then find `![](assets/…)` there first, as GTK
/// does. Cheap when the set is the same as last time.
pub fn set_assets(assets: Option<&std::collections::BTreeMap<String, String>>) {
    let entries: Vec<(&String, &String, u64)> = assets.into_iter().flatten().map(|(name, data)| (name, data, quick_hash(name, data))).collect();
    let signature = entries.iter().fold(entries.len() as u64, |sum, (.., hash)| sum.rotate_left(7) ^ hash);
    if ASSETS.with(|assets| assets.borrow().0 == signature) {
        return;
    }
    let mut found = HashMap::with_capacity(entries.len());
    for (name, data, hash) in entries {
        let path = std::path::PathBuf::from(format!("/.reze-embedded/{hash:016x}/{name}"));
        cache::embed(path.clone(), std::sync::Arc::from(data.as_str()));
        found.insert(name.clone(), (path, Stamp::embedded(hash, data.len())));
    }
    ASSETS.with(|assets| *assets.borrow_mut() = (signature, found));
}

/// A picture the open note keeps inside it, by its link (`assets/x.png`,
/// `./assets/x.png`, percent-encoded or not).
pub fn embedded(target: &str) -> Option<(std::path::PathBuf, Stamp)> {
    let target = target.trim();
    let target = target.strip_prefix("./").unwrap_or(target);
    ASSETS.with(|assets| {
        let assets = assets.borrow();
        if assets.1.is_empty() {
            return None;
        }
        assets.1.get(target).cloned().or_else(|| assets.1.get(&crate::layout::percent_decode(target)).cloned())
    })
}

/// A picture file shrunk to `room`: an SVG recoloured with `look`, else a
/// bitmap at its pixel size. `None` when it is not there or does not load.
pub fn picture(path: &Path, look: crate::visual::Look, room: f64, scale: f64) -> Option<Retained<NSAttributedString>> {
    picture_with(path, Stamp::of(path)?, look, room, scale)
}

/// `picture` for a file known by `stamp` (one inside a portable note).
pub fn picture_with(path: &Path, stamp: Stamp, look: crate::visual::Look, room: f64, scale: f64) -> Option<Retained<NSAttributedString>> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svg")) {
        let svg = SvgKey::File { path: path.to_owned(), stamp, look };
        return figure(svg, Fit::Picture { room }, scale).map(|(picture, _)| picture);
    }
    let file = FileKey { path: path.to_owned(), stamp };
    match bitmap_attachment(&file, room) {
        Got::Ready(attachment) => Some(tagged(&attachment, None)),
        Got::Failed => None,
        Got::Missing => {
            let width = room.min(480.0);
            let size = (width, 0.6 * width);
            let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.0, size.1));
            Some(tagged(&attachment(&blank(size), bounds), Some(Slot::Bitmap { file, room })))
        }
    }
}

fn bitmap_attachment(file: &FileKey, room: f64) -> Got<Retained<NSTextAttachment>> {
    let image_key = ImageKey::File(file.clone());
    let (image, pixels) = match kept(&image_key) {
        Some(found) => found,
        None => {
            let mut bytes = cache::lookup_file(file);
            if matches!(bytes, Got::Missing) {
                want(Job::File(file.clone()));
                bytes = cache::lookup_file(file);
            }
            let bytes = match bytes {
                Got::Ready(bytes) => bytes,
                Got::Failed => return Got::Failed,
                Got::Missing => return Got::Missing,
            };
            let Some(image) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&bytes)) else { return Got::Failed };
            // Pixels, as a browser and the GTK app size a picture: a photo's
            // DPI (577 in some scans) would otherwise shrink it to a stamp.
            let pixels = image
                .representations()
                .firstObject()
                .map(|rep| (rep.pixelsWide() as f64, rep.pixelsHigh() as f64))
                .filter(|(w, h)| *w > 0.0 && *h > 0.0)
                .unwrap_or_else(|| {
                    let size = image.size();
                    (size.width, size.height)
                });
            keep(image_key, &image, pixels);
            (image, pixels)
        }
    };
    let (width, height) = crate::layout::fit(pixels, room);
    if width <= 0.0 || height <= 0.0 {
        return Got::Failed;
    }
    let sized: Retained<NSImage> = image.copy();
    sized.setSize(NSSize::new(width, height));
    Got::Ready(attachment(&sized, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height))))
}

/// A placeholder's picture now: ready, still drawing (its next job may
/// have been queued: `take_jobs`), or failed (the view must render again).
pub fn fill(slot: &Slot) -> Got<Retained<NSTextAttachment>> {
    deferring(true, || match slot {
        Slot::Formula(key) => formula_attachment(key),
        Slot::Figure { svg, fit, scale } => match figure_attachment(svg, fit, *scale) {
            Got::Ready((attachment, _)) => Got::Ready(attachment),
            Got::Failed => Got::Failed,
            Got::Missing => Got::Missing,
        },
        Slot::Bitmap { file, room } => bitmap_attachment(file, *room),
    })
}

/// Fill `text`'s placeholders whose pictures have landed, in place.
/// Returns (placeholders left, whether one failed or moved more than its
/// line, so the view should render again).
pub fn fill_storage(storage: &objc2_app_kit::NSTextStorage, slots: &Slots) -> (usize, bool) {
    let key = NSString::from_str(SLOT);
    let length = storage.length();
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < length {
        let mut span = NSRange::new(0, 0);
        let value = unsafe { storage.attribute_atIndex_longestEffectiveRange_inRange(&key, at, &mut span, NSRange::new(at, length - at)) };
        if let Some(number) = value.and_then(|value| value.downcast::<NSNumber>().ok()) {
            found.push((span.location, number.as_usize()));
            at = span.location + 1;
        } else {
            at = (span.location + span.length).max(at + 1);
        }
    }
    let mut left = 0;
    let mut again = false;
    let mut edited = false;
    for (index, number) in found {
        let Some(slot) = slots.slots.get(number) else { continue };
        match fill(slot) {
            Got::Ready(attachment) => {
                if !edited {
                    storage.beginEditing();
                    edited = true;
                }
                let range = NSRange::new(index, 1);
                unsafe {
                    storage.addAttribute_value_range(objc2_app_kit::NSAttachmentAttributeName, &attachment, range);
                    storage.removeAttribute_range(&key, range);
                }
                again |= slots.relayout.get(number).copied().unwrap_or(false);
            }
            Got::Failed => again = true,
            Got::Missing => left += 1,
        }
    }
    if edited {
        storage.endEditing();
    }
    (left, again)
}

/// A small icon (no text in it) drawn now and kept: a callout's.
pub fn icon(svg: &str, size: f64, scale: f64) -> Option<Retained<NSImage>> {
    thread_local! {
        static ICONS: RefCell<HashMap<(String, u64, u64), Retained<NSImage>>> = RefCell::new(HashMap::new());
    }
    let key = (svg.to_owned(), size.to_bits(), scale.to_bits());
    if let Some(image) = ICONS.with(|icons| icons.borrow().get(&key).cloned()) {
        return Some(image);
    }
    let png = cache::svg_png(svg, (size, size), scale)?;
    let image = image_from(&png)?;
    ICONS.with(|icons| icons.borrow_mut().insert(key, image.clone()));
    Some(image)
}

/// The pictures still being drawn for everyone.
pub fn busy() -> bool {
    cache::waiting() > 0
}

pub fn submit(jobs: Vec<Job>) {
    if !jobs.is_empty() {
        cache::submit(jobs);
    }
}
