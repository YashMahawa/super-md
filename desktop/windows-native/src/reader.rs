use crate::{formulas, media, projection};
use smd_document::{Block, BlockKind, RunKind};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const READY: u32 = WM_APP + 1;

pub enum Source {
    Note(Arc<smd_portable::Note>),
    Edited(String),
}

impl Source {
    fn text(&self) -> &str {
        match self {
            Self::Note(note) => match note.as_ref() {
                smd_portable::Note::Markdown { text, .. } => text,
                smd_portable::Note::Portable { document, .. } => &document.markdown,
            },
            Self::Edited(text) => text,
        }
    }
}

pub struct Preview {
    pub source: Source,
    pub origin: Option<media::Source>,
    pub palette: smd_document::mermaid::Palette,
    pub text: u32,
    pub step_positions: projection::StepPositions,
    /// Python cell output by cell key (see python::cell_key).
    pub cells: Arc<HashMap<u64, crate::python::CellView>>,
}

/// Put each run cell's output right after its code block, moving the step
/// controls that follow.
fn with_cells(
    blocks: Vec<Block>,
    controls: BTreeMap<usize, projection::StepControl>,
    cells: &HashMap<u64, crate::python::CellView>,
) -> (Vec<Block>, BTreeMap<usize, projection::StepControl>) {
    if cells.is_empty() {
        return (blocks, controls);
    }
    let mut out = Vec::with_capacity(blocks.len());
    let mut shifts: Vec<usize> = Vec::new();
    // Each output block's input block, to recount `<details>` bodies.
    let mut origins = Vec::with_capacity(blocks.len());
    for (input, block) in blocks.into_iter().enumerate() {
        let view = (block.kind == BlockKind::Code
            && matches!(
                block.language.to_ascii_lowercase().as_str(),
                "python" | "py"
            ))
        .then(|| {
            let code: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            cells.get(&crate::python::cell_key(&code))
        })
        .flatten()
        .cloned();
        let source_start = block.source_start;
        out.push(block);
        origins.push((input, true));
        let Some(view) = view else { continue };
        let original = out.len() - shifts.len();
        let run = |text: String, kind: RunKind, target: Option<String>| smd_document::Run {
            text,
            kind,
            marks: 0,
            target,
            source_syntax: None,
            link: None,
            tag: None,
            anchors: Vec::new(),
        };
        if !view.text.is_empty() {
            out.push(Block {
                kind: BlockKind::Code,
                language: "output".into(),
                runs: vec![run(view.text.clone(), RunKind::Text, None)],
                source_start,
                ..Default::default()
            });
            origins.push((input, false));
            shifts.push(original);
        }
        for figure in &view.figures {
            out.push(Block {
                kind: BlockKind::Paragraph,
                runs: vec![run("Figure".into(), RunKind::Image, Some(figure.clone()))],
                source_start,
                ..Default::default()
            });
            origins.push((input, false));
            shifts.push(original);
        }
    }
    projection::refold(&mut out, &origins);
    let shift = |index: usize| index + shifts.iter().filter(|&&at| at <= index).count();
    let controls = controls
        .into_iter()
        .map(|(index, mut control)| {
            control.start = shift(control.start);
            (shift(index), control)
        })
        .collect();
    (out, controls)
}

type Blocks = Arc<[Block]>;
#[derive(Default)]
pub struct Pictures {
    pub images: HashMap<usize, Arc<formulas::Picture>>,
    pub rejected: HashSet<usize>,
}
pub type Visuals = Vec<(usize, Pictures)>;
pub const DIAGRAM: usize = usize::MAX;

pub fn has_visuals(block: &Block) -> bool {
    block.runs.iter().any(|run| {
        matches!(
            run.kind,
            RunKind::Math | RunKind::DisplayMath | RunKind::Image
        )
    }) || (block.kind == BlockKind::Code
        && matches!(
            block.language.as_str(),
            "mermaid" | "svg" | "smd-chart" | "smd-tree" | "smd-diagram"
        ))
}

enum Job {
    Clear,
    Parse(Preview),
    Paint(Range<usize>),
}

pub enum Result {
    Document {
        blocks: Blocks,
        anchors: Vec<(usize, usize)>,
        controls: BTreeMap<usize, projection::StepControl>,
    },
    Visuals(Visuals),
}

#[derive(Default)]
struct State {
    closed: bool,
    revision: u64,
    job: Option<Job>,
    result: Option<Result>,
}

pub struct Worker {
    shared: Arc<(Mutex<State>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn new(hwnd: usize) -> Self {
        let shared: Arc<(Mutex<State>, Condvar)> = Default::default();
        let worker = shared.clone();
        let engine = crate::engine_path();
        let thread = thread::spawn(move || {
            let (lock, signal) = &*worker;
            let mut svg = None;
            let mut current = None;
            loop {
                let mut state = signal
                    .wait_while(lock.lock().unwrap(), |state| {
                        state.job.is_none() && !state.closed
                    })
                    .unwrap();
                if state.closed {
                    return;
                }
                let revision = state.revision;
                let job = state.job.take().unwrap();
                drop(state);
                let obsolete = || {
                    let state = lock.lock().unwrap();
                    state.closed || state.revision != revision
                };
                let result = match job {
                    Job::Clear => {
                        current = None;
                        continue;
                    }
                    Job::Parse(preview) => {
                        let source = preview.source.text();
                        let (blocks, controls) =
                            projection::interactive_blocks(source, &preview.step_positions);
                        let (blocks, controls) = with_cells(blocks, controls, &preview.cells);
                        let blocks: Blocks = blocks.into();
                        let anchors = projection::caret_anchors(source, &blocks);
                        current = Some((
                            revision,
                            blocks.clone(),
                            preview.origin,
                            preview.palette,
                            preview.text,
                        ));
                        Result::Document {
                            blocks,
                            anchors,
                            controls,
                        }
                    }
                    Job::Paint(range) => {
                        let Some((_, blocks, origin, palette, text)) =
                            current.as_ref().filter(|data| data.0 == revision)
                        else {
                            continue;
                        };
                        Result::Visuals(draw(
                            &blocks[range.clone()],
                            range.start,
                            engine.as_deref(),
                            origin.as_ref(),
                            palette,
                            *text,
                            &mut svg,
                            obsolete,
                        ))
                    }
                };
                let mut state = lock.lock().unwrap();
                if !state.closed && state.revision == revision {
                    state.result = Some(result);
                    unsafe { PostMessageW(hwnd as _, READY, 0, 0) };
                }
            }
        });
        Self {
            shared,
            thread: Some(thread),
        }
    }

    pub fn request(&self, preview: Preview) {
        let mut state = self.shared.0.lock().unwrap();
        state.revision += 1;
        state.result = None;
        state.job = Some(Job::Parse(preview));
        self.shared.1.notify_one();
    }

    pub fn cancel(&self) {
        let mut state = self.shared.0.lock().unwrap();
        state.revision += 1;
        state.job = Some(Job::Clear);
        state.result = None;
        self.shared.1.notify_one();
    }

    pub fn paint(&self, range: Range<usize>) {
        self.shared.0.lock().unwrap().job = Some(Job::Paint(range));
        self.shared.1.notify_one();
    }

    pub fn take(&self) -> Option<Result> {
        self.shared.0.lock().unwrap().result.take()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().closed = true;
        self.shared.1.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    blocks: &[Block],
    start: usize,
    engine: Option<&Path>,
    origin: Option<&media::Source>,
    palette: &smd_document::mermaid::Palette,
    text: u32,
    svg: &mut Option<resvg::usvg::Options<'static>>,
    obsolete: impl Fn() -> bool,
) -> Visuals {
    let mut seen = HashSet::new();
    let mut math = HashMap::new();
    let mut assets = media::render(origin, blocks, palette, svg, &obsolete);
    if let Some(engine) = engine.filter(|_| !obsolete()) {
        let snippets: Vec<_> = blocks
            .iter()
            .flat_map(|block| &block.runs)
            .filter_map(formulas::snippet)
            .filter(|part| part.tex.len() <= 8_192 && seen.insert(part.clone()))
            .collect();
        math = formulas::render(engine, &snippets, text, &obsolete);
        assets.diagrams.extend(media::render_engine_visuals(
            engine, blocks, palette, svg, &obsolete,
        ));
    }
    let images: HashMap<_, _> = assets
        .images
        .into_iter()
        .map(|(key, value)| (key, Arc::new(value)))
        .collect();
    blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| has_visuals(block))
        .map(|(index, block)| {
            let mut pictures = Pictures::default();
            if let Some(picture) = assets.diagrams.remove(&index) {
                pictures.images.insert(DIAGRAM, Arc::new(picture));
            }
            for (position, run) in block.runs.iter().enumerate() {
                let picture = if run.kind == RunKind::Image {
                    run.target.as_ref().and_then(|target| images.get(target))
                } else {
                    match formulas::snippet(run).and_then(|part| math.get(&part)) {
                        Some(formulas::Rendered::Picture(picture)) => Some(picture),
                        Some(formulas::Rendered::Rejected) => {
                            pictures.rejected.insert(position);
                            None
                        }
                        None => None,
                    }
                };
                if let Some(picture) = picture {
                    pictures.images.insert(position, picture.clone());
                }
            }
            (start + index, pictures)
        })
        .collect()
}
