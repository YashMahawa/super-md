//! Read's heavy pictures, made off the main thread and kept: formulas
//! typeset by the engine and rasterised, figures turned into SVG and
//! rasterised at a size, picture files read from disk. Plain Rust (no
//! AppKit): the main thread asks `lookup_*`, queues what is missing with
//! `submit`, and wraps finished PNGs in images when they arrive, as GTK and
//! Windows keep theirs.
//!
//! Every stage is cached on its own inputs, so a resize re-rasterises only
//! figures (formulas do not depend on the width), a new theme re-rasterises
//! without typesetting again, and an edit typesets only the new formulas.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use resvg::{tiny_skia, usvg};
use smd_document::{FormulaImage, MathSnippet};

/// GTK and Windows draw the engine's formulas 1.19× larger to match the text.
pub const FORMULA_FIT: f64 = 1.19;
/// Hard cap on a drawn figure's pixels per side.
const MAX_PIXELS: f64 = 8192.0;
/// Formulas typeset in one engine pass (the engine takes up to 128).
const FORMULA_BATCH: usize = 48;
/// Kept rasters before the oldest go (about 1,500 notes' worth of formulas
/// is far more than one window shows; the engine stage is kept longer).
const MAX_PICTURES: usize = 6000;

/// A picture ready to wrap: a PNG and its size in points.
#[derive(Debug)]
pub struct Png {
    pub png: Vec<u8>,
    pub width: f64,
    pub height: f64,
}

/// A float as a key (sizes, scales).
fn bits(value: f64) -> u64 {
    // Rounded to a hundredth of a point, so recomputed sizes still match.
    ((value * 100.0).round() as i64) as u64
}

/// One formula as drawn: its TeX, style, text size, screen scale and ink.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FormulaKey {
    pub tex: String,
    pub display: bool,
    size: u64,
    scale: u64,
    pub ink: [u8; 3],
}

impl FormulaKey {
    pub fn new(tex: &str, display: bool, size: f64, scale: f64, ink: [u8; 3]) -> Self {
        Self { tex: tex.to_owned(), display, size: bits(size), scale: bits(scale), ink }
    }

    pub fn size(&self) -> f64 {
        self.size as i64 as f64 / 100.0
    }

    fn scale(&self) -> f64 {
        self.scale as i64 as f64 / 100.0
    }
}

/// A formula's place in its line, in points: as wide and tall as drawn,
/// reaching `descent` below the baseline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Metrics {
    pub width: f64,
    pub height: f64,
    pub descent: f64,
}

/// Where the engine's formula sits at text `size` (as Live and Read place it).
pub fn metrics(image: &FormulaImage, size: f64) -> Metrics {
    let zoom = FORMULA_FIT * size / 18.0;
    let descent = (image.height - image.baseline.unwrap_or(image.height)) * zoom - 0.75 * zoom;
    Metrics { width: image.width * zoom, height: image.height * zoom, descent: descent.max(0.0) }
}

/// A rough place for a formula not typeset yet: about half an em a
/// character of its TeX, an em tall (display ones taller).
pub fn estimate(tex: &str, display: bool, size: f64) -> Metrics {
    let letters = tex.chars().filter(|ch| !matches!(ch, '\\' | '{' | '}' | '^' | '_' | ' ')).count().max(1) as f64;
    let width = (letters * 0.42 * size).min(if display { 30.0 * size } else { 16.0 * size });
    let height = if display { 2.0 * size } else { 1.1 * size };
    Metrics { width, height, descent: if display { 0.0 } else { 0.25 * size } }
}

/// A figure's source: a fenced block (its language, text and page look) or
/// an SVG file (its path, when it changed, and the look).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum SvgKey {
    Block { language: String, source: String, look: crate::visual::Look },
    File { path: PathBuf, stamp: Stamp, look: crate::visual::Look },
}

/// A file's modification time and length: a change draws it again.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Stamp(u128, u64);

impl Stamp {
    /// A picture inside a portable note: its data's hash and length.
    pub fn embedded(hash: u64, len: usize) -> Self {
        Self(u128::from(hash), len as u64)
    }

    pub fn of(path: &std::path::Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        let time = meta.modified().ok().and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |since| since.as_nanos());
        Some(Self(time, meta.len()))
    }
}

/// A figure's SVG, themed, and its natural size.
#[derive(Debug)]
pub struct Svg {
    pub text: String,
    pub natural: (f64, f64),
    /// A short name for the SVG (its hash), for raster keys.
    pub id: u64,
}

/// One SVG rasterised at a size (points) for a screen scale.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct RasterKey {
    pub svg: u64,
    width: u64,
    height: u64,
    scale: u64,
}

impl RasterKey {
    pub fn new(svg: u64, size: (f64, f64), scale: f64) -> Self {
        Self { svg, width: bits(size.0), height: bits(size.1), scale: bits(scale) }
    }
}

/// A picture file's bytes, by path and stamp.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FileKey {
    pub path: PathBuf,
    pub stamp: Stamp,
}

/// Work for the drawing thread.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Job {
    Formula(FormulaKey),
    Svg(SvgKey),
    Raster(RasterKey),
    File(FileKey),
}

/// What a lookup found: the thing, that it cannot be made (the caller
/// falls back as before: code, the TeX, "[alt]"), or not yet.
#[derive(Debug)]
pub enum Got<T> {
    Ready(T),
    Failed,
    Missing,
}

impl<T> Got<T> {
    fn from(found: Option<&Option<T>>) -> Self
    where
        T: Clone,
    {
        match found {
            Some(Some(value)) => Got::Ready(value.clone()),
            Some(None) => Got::Failed,
            None => Got::Missing,
        }
    }
}

#[derive(Default)]
struct Store {
    /// The engine's formulas by TeX and style (no size or colour).
    engine: HashMap<(String, bool), Option<Arc<FormulaImage>>>,
    formulas: HashMap<FormulaKey, Option<Arc<Png>>>,
    svgs: HashMap<SvgKey, Option<Arc<Svg>>>,
    /// SVG texts by id, for raster jobs.
    svg_texts: HashMap<u64, Arc<Svg>>,
    rasters: HashMap<RasterKey, Option<Arc<Png>>>,
    files: HashMap<FileKey, Option<Arc<Vec<u8>>>>,
    /// Waiting, most wanted first, and the same jobs as a set.
    queue: VecDeque<Job>,
    queued: HashSet<Job>,
}

impl Store {
    fn trim(&mut self) {
        if self.formulas.len() > MAX_PICTURES {
            self.formulas.clear();
        }
        if self.rasters.len() > MAX_PICTURES / 8 {
            self.rasters.clear();
        }
        if self.files.len() > 200 {
            self.files.clear();
        }
        if self.engine.len() > 4 * MAX_PICTURES {
            self.engine.clear();
        }
        if self.svgs.len() > 1000 {
            self.svgs.clear();
            self.svg_texts.clear();
        }
    }

    fn done(&self, job: &Job) -> bool {
        match job {
            Job::Formula(key) => self.formulas.contains_key(key),
            Job::Svg(key) => self.svgs.contains_key(key),
            Job::Raster(key) => self.rasters.contains_key(key) || !self.svg_texts.contains_key(&key.svg),
            Job::File(key) => self.files.contains_key(key),
        }
    }
}

struct Shared {
    store: Mutex<Store>,
    wake: Condvar,
    /// Bumped whenever something lands, so the main thread knows to look.
    landed: AtomicU64,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("reze-pictures".into()).spawn(work);
        Shared { store: Mutex::new(Store::default()), wake: Condvar::new(), landed: AtomicU64::new(0) }
    })
}

fn store() -> std::sync::MutexGuard<'static, Store> {
    shared().store.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn lookup_engine(tex: &str, display: bool) -> Got<Arc<FormulaImage>> {
    Got::from(store().engine.get(&(tex.to_owned(), display)))
}

pub fn lookup_formula(key: &FormulaKey) -> Got<Arc<Png>> {
    Got::from(store().formulas.get(key))
}

pub fn lookup_svg(key: &SvgKey) -> Got<Arc<Svg>> {
    Got::from(store().svgs.get(key))
}

pub fn lookup_raster(key: &RasterKey) -> Got<Arc<Png>> {
    Got::from(store().rasters.get(key))
}

pub fn lookup_file(key: &FileKey) -> Got<Arc<Vec<u8>>> {
    Got::from(store().files.get(key))
}

/// Queue `jobs` ahead of older ones (the newest view matters most), in
/// their order. Jobs already done or waiting are skipped.
pub fn submit(jobs: Vec<Job>) {
    let shared = shared();
    let mut store = store();
    let mut first = Vec::new();
    let mut seen = HashSet::new();
    for job in jobs {
        if store.done(&job) || !seen.insert(job.clone()) {
            continue;
        }
        store.queued.insert(job.clone());
        first.push(job);
    }
    if first.is_empty() {
        return;
    }
    // Jobs waiting already move up with the rest; the others keep their order.
    let older: Vec<Job> = store.queue.drain(..).filter(|job| !seen.contains(job)).collect();
    store.queue.extend(first);
    store.queue.extend(older);
    shared.wake.notify_one();
}

/// How many times something landed (compare with the last count seen).
pub fn landed() -> u64 {
    shared().landed.load(Ordering::Acquire)
}

/// Jobs still waiting or being drawn.
pub fn waiting() -> usize {
    store().queued.len()
}

/// Do `jobs` now, on this thread (a nested reader, the presenter, export).
pub fn run_now(jobs: Vec<Job>) {
    let formulas: Vec<FormulaKey> = jobs.iter().filter_map(|job| if let Job::Formula(key) = job { Some(key.clone()) } else { None }).collect();
    if !formulas.is_empty() {
        draw_formulas(&formulas);
    }
    for job in jobs.into_iter().filter(|job| !matches!(job, Job::Formula(_))) {
        draw(&job);
    }
}

/// The drawing thread: the next jobs, most wanted first; formulas a batch
/// at a time (one engine pass), anything else one by one.
fn work() {
    let shared = shared();
    loop {
        let batch: Vec<Job> = {
            let mut store = store();
            while store.queue.is_empty() {
                store = shared.wake.wait(store).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            let first = store.queue.pop_front().expect("a job");
            let mut batch = vec![first];
            if matches!(batch[0], Job::Formula(_)) {
                while batch.len() < FORMULA_BATCH && matches!(store.queue.front(), Some(Job::Formula(_))) {
                    batch.extend(store.queue.pop_front());
                }
            }
            batch
        };
        if let Job::Formula(_) = batch[0] {
            let keys: Vec<FormulaKey> = batch.iter().filter_map(|job| if let Job::Formula(key) = job { Some(key.clone()) } else { None }).collect();
            draw_formulas(&keys);
        } else {
            draw(&batch[0]);
        }
        {
            let mut store = store();
            for job in &batch {
                store.queued.remove(job);
            }
        }
        shared.landed.fetch_add(1, Ordering::AcqRel);
    }
}

/// Typeset the formulas the engine has not seen, then rasterise each.
fn draw_formulas(keys: &[FormulaKey]) {
    let mut unseen: Vec<MathSnippet> = {
        let store = store();
        keys.iter()
            .filter(|key| !store.engine.contains_key(&(key.tex.clone(), key.display)))
            .map(|key| MathSnippet { tex: key.tex.clone(), display: key.display })
            .collect()
    };
    unseen.sort_by(|a, b| (&a.tex, a.display).cmp(&(&b.tex, b.display)));
    unseen.dedup_by(|a, b| a.tex == b.tex && a.display == b.display);
    let mut typeset = Vec::with_capacity(unseen.len());
    for chunk in unseen.chunks(128) {
        match smd_core::reader_plan::formula_images_partial(chunk) {
            Ok(images) => typeset.extend(images),
            Err(_) => typeset.extend(chunk.iter().map(|_| None)),
        }
    }
    {
        let mut store = store();
        for (snippet, image) in unseen.into_iter().zip(typeset) {
            store.engine.insert((snippet.tex, snippet.display), image.map(Arc::new));
        }
    }
    for key in keys {
        let image = match lookup_engine(&key.tex, key.display) {
            Got::Ready(image) => Some(image),
            _ => None,
        };
        let png = image.and_then(|image| formula_png(&image, key.size(), key.scale(), key.ink)).map(Arc::new);
        let mut store = store();
        store.formulas.insert(key.clone(), png);
        store.trim();
    }
}

fn draw(job: &Job) {
    match job {
        Job::Formula(key) => draw_formulas(std::slice::from_ref(key)),
        Job::Svg(key) => {
            let svg = make_svg(key).map(Arc::new);
            let mut store = store();
            if let Some(svg) = &svg {
                store.svg_texts.insert(svg.id, svg.clone());
            }
            store.svgs.insert(key.clone(), svg);
            store.trim();
        }
        Job::Raster(key) => {
            let Some(svg) = store().svg_texts.get(&key.svg).cloned() else { return };
            let size = (key.width as i64 as f64 / 100.0, key.height as i64 as f64 / 100.0);
            let png = svg_png(&svg.text, size, key.scale as i64 as f64 / 100.0).map(Arc::new);
            let mut store = store();
            store.rasters.insert(key.clone(), png);
            store.trim();
        }
        Job::File(key) => {
            let bytes = read_file(&key.path).filter(|bytes| !bytes.is_empty()).map(Arc::new);
            store().files.insert(key.clone(), bytes);
        }
    }
}

/// Pictures stored inside portable notes, by the stand-in path
/// `pictures::set_assets` gave each (their `data:` URLs).
fn embedded() -> &'static Mutex<HashMap<PathBuf, Arc<str>>> {
    static EMBEDDED: OnceLock<Mutex<HashMap<PathBuf, Arc<str>>>> = OnceLock::new();
    EMBEDDED.get_or_init(Default::default)
}

/// Keep a portable note's picture (`data:` URL) under `path`.
pub fn embed(path: PathBuf, data: Arc<str>) {
    let mut embedded = embedded().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if embedded.len() > 2048 {
        embedded.clear();
    }
    embedded.insert(path, data);
}

/// A picture's bytes: from a portable note, else the file.
fn read_file(path: &std::path::Path) -> Option<Vec<u8>> {
    let data = embedded().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(path).cloned();
    match data {
        Some(data) => smd_portable::image_bytes(&data).ok().map(|(_, bytes)| bytes),
        None => std::fs::read(path).ok(),
    }
}

fn make_svg(key: &SvgKey) -> Option<Svg> {
    let text = match key {
        SvgKey::Block { language, source, look } => crate::visual::svg(language, source, look)?,
        SvgKey::File { path, look, .. } => crate::visual::themed(&String::from_utf8(read_file(path)?).ok()?, look),
    };
    if text.len() > 1_000_000 {
        return None;
    }
    let tree = parse(&text)?;
    let natural = (f64::from(tree.size().width()), f64::from(tree.size().height()));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    Some(Svg { id: hasher.finish(), text, natural })
}

thread_local! {
    /// System fonts, loaded once a thread, so chart, tree and Mermaid
    /// labels draw. External references in an SVG are never fetched (as in GTK).
    static OPTIONS: usvg::Options<'static> = {
        let mut options = usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        options.font_family = "Helvetica Neue".to_owned();
        let fonts = options.fontdb_mut();
        fonts.load_system_fonts();
        fonts.set_sans_serif_family("Helvetica Neue");
        fonts.set_serif_family("Times New Roman");
        fonts.set_monospace_family("Menlo");
        options
    };
}

/// An SVG's tree; the system fonts are loaded (once a thread) only for one
/// with text in it.
fn parse(svg: &str) -> Option<usvg::Tree> {
    if svg.contains("<text") {
        OPTIONS.with(|options| usvg::Tree::from_str(svg, options)).ok()
    } else {
        let mut options = usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        usvg::Tree::from_str(svg, &options).ok()
    }
}

/// An SVG's own size, in points.
pub fn natural_size(svg: &str) -> Option<(f64, f64)> {
    if svg.len() > 1_000_000 {
        return None;
    }
    let tree = parse(svg)?;
    Some((f64::from(tree.size().width()), f64::from(tree.size().height())))
}

/// An SVG drawn at `size` points for a screen `scale`, as a PNG.
pub fn svg_png(svg: &str, size: (f64, f64), scale: f64) -> Option<Png> {
    if svg.len() > 1_000_000 || size.0 < 1.0 || size.1 < 1.0 {
        return None;
    }
    let tree = parse(svg)?;
    let pixels = (size.0 * scale).ceil().clamp(1.0, MAX_PIXELS) as u32;
    let rows = (size.1 * scale).ceil().clamp(1.0, MAX_PIXELS) as u32;
    let mut bitmap = tiny_skia::Pixmap::new(pixels, rows)?;
    let zoom_x = pixels as f32 / tree.size().width();
    let zoom_y = rows as f32 / tree.size().height();
    resvg::render(&tree, tiny_skia::Transform::from_scale(zoom_x, zoom_y), &mut bitmap.as_mut());
    Some(Png { png: bitmap.encode_png().ok()?, width: size.0, height: size.1 })
}

/// A formula rasterised for text at `size` points on a `scale` screen in
/// `ink`, as a PNG the size `metrics` gives.
pub fn formula_png(image: &FormulaImage, size: f64, scale: f64, ink: [u8; 3]) -> Option<Png> {
    let place = metrics(image, size);
    // Formulas carry no text nodes: no fonts needed.
    let tree = usvg::Tree::from_str(&image.svg, &usvg::Options::default()).ok()?;
    let pixels = (place.width * scale).ceil().max(1.0) as u32;
    let rows = (place.height * scale).ceil().max(1.0) as u32;
    let mut bitmap = tiny_skia::Pixmap::new(pixels, rows)?;
    let fit = pixels as f32 / tree.size().width();
    resvg::render(&tree, tiny_skia::Transform::from_scale(fit, fit), &mut bitmap.as_mut());
    for pixel in bitmap.pixels_mut() {
        let alpha = pixel.alpha();
        *pixel = tiny_skia::ColorU8::from_rgba(ink[0], ink[1], ink[2], alpha).premultiply();
    }
    Some(Png { png: bitmap.encode_png().ok()?, width: place.width, height: place.height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_sizes_so_recomputed_ones_match() {
        let a = FormulaKey::new("x", false, 80.0 / 3.0, 2.0, [0, 0, 0]);
        let b = FormulaKey::new("x", false, 26.666_666_7, 2.0, [0, 0, 0]);
        assert_eq!(a, b);
        assert!((a.size() - 26.67).abs() < 0.01);
        assert_ne!(a, FormulaKey::new("x", true, 80.0 / 3.0, 2.0, [0, 0, 0]));
        assert_eq!(RasterKey::new(7, (100.004, 50.0), 2.0), RasterKey::new(7, (100.0, 50.0), 2.0));
    }

    #[test]
    fn estimates_grow_with_the_formula_and_stay_bounded() {
        let short = estimate("x", false, 20.0);
        let long = estimate(r"\frac{a+b+c}{d+e+f}", false, 20.0);
        assert!(long.width > short.width);
        assert!(estimate(&"x".repeat(500), false, 20.0).width <= 16.0 * 20.0);
        assert!(estimate("x", true, 20.0).height > short.height);
    }

    #[test]
    fn formulas_are_typeset_once_and_rasterised_per_look() {
        let light = FormulaKey::new(r"\alpha_{render\_cache}", false, 20.0, 2.0, [0, 0, 0]);
        let dark = FormulaKey { ink: [255, 255, 255], ..light.clone() };
        run_now(vec![Job::Formula(light.clone())]);
        let Got::Ready(image) = lookup_engine(&light.tex, false) else { panic!("typeset") };
        let Got::Ready(png) = lookup_formula(&light) else { panic!("drawn") };
        let place = metrics(&image, 20.0);
        assert!((png.width - place.width).abs() < 1e-9 && png.png.starts_with(b"\x89PNG"));
        assert!(matches!(lookup_formula(&dark), Got::Missing));
        run_now(vec![Job::Formula(dark.clone())]);
        assert!(matches!(lookup_formula(&dark), Got::Ready(_)));
    }

    #[test]
    fn a_broken_formula_is_remembered_as_failed() {
        let key = FormulaKey::new(r"\notARealCommandXYZ{", false, 20.0, 2.0, [0, 0, 0]);
        run_now(vec![Job::Formula(key.clone())]);
        assert!(matches!(lookup_formula(&key), Got::Failed));
    }

    #[test]
    fn the_drawing_thread_answers_submitted_jobs() {
        let key = FormulaKey::new(r"\beta_{thread}", true, 18.0, 1.0, [1, 2, 3]);
        let before = landed();
        submit(vec![Job::Formula(key.clone())]);
        let start = std::time::Instant::now();
        while matches!(lookup_formula(&key), Got::Missing) && start.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(lookup_formula(&key), Got::Ready(_)));
        assert!(landed() > before);
        // Done jobs are not queued again.
        submit(vec![Job::Formula(key)]);
        assert_eq!(store().queue.iter().filter(|job| matches!(job, Job::Formula(k) if k.tex == r"\beta_{thread}")).count(), 0);
    }

    #[test]
    fn svg_blocks_get_their_natural_size_then_rasterise_at_any_size() {
        let look = crate::visual::Look { paper: [255, 255, 255], ink: [0, 0, 0], dark: false };
        let key = SvgKey::Block { language: "svg".into(), source: r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#.into(), look };
        run_now(vec![Job::Svg(key.clone())]);
        let Got::Ready(svg) = lookup_svg(&key) else { panic!("svg") };
        assert_eq!(svg.natural, (40.0, 20.0));
        let raster = RasterKey::new(svg.id, (80.0, 40.0), 2.0);
        run_now(vec![Job::Raster(raster.clone())]);
        let Got::Ready(png) = lookup_raster(&raster) else { panic!("raster") };
        assert_eq!((png.width, png.height), (80.0, 40.0));
    }
}
