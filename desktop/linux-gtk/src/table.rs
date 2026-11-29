use gtk::{gio, glib, pango, prelude::*};
use smd_document::{Block, FormulaImage, MathSnippet, Run, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsStr;

pub(super) struct Model {
    rows: Vec<Vec<Vec<Run>>>,
}

impl Model {
    pub(super) fn search_text(&self) -> String {
        self.rows
            .iter()
            .flat_map(|row| row.iter())
            .map(|cell| cell.iter().map(|run| run.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    pub(super) fn from_blocks(blocks: &[Block]) -> Self {
        let rows = blocks
            .iter()
            .map(|row| {
                let mut cells = vec![Vec::new()];
                for run in &row.runs {
                    if run.kind != RunKind::Text || !run.text.contains('\t') {
                        cells.last_mut().unwrap().push(run.clone());
                        continue;
                    }
                    for (index, fragment) in run.text.split('\t').enumerate() {
                        if index > 0 {
                            cells.push(Vec::new());
                        }
                        if !fragment.is_empty() {
                            let mut run = run.clone();
                            run.text = fragment.into();
                            cells.last_mut().unwrap().push(run);
                        }
                    }
                }
                cells
            })
            .collect();
        Self { rows }
    }

    pub(super) fn logical_size(&self) -> (usize, usize) {
        (
            self.rows.len(),
            self.rows.iter().map(Vec::len).max().unwrap_or(0),
        )
    }

    pub(super) fn mount(self, view: &gtk::TextView) -> Table {
        let grid = gtk::Grid::new();
        grid.add_css_class("native-table");
        grid.set_column_spacing(1);
        grid.set_row_spacing(1);
        let font_size =
            crate::fonts::ReadingFont::get().map_or(crate::fonts::DEFAULT_SIZE, |font| font.size());
        let (_, column_count) = self.logical_size();
        let mut columns = Vec::with_capacity(column_count);
        columns.resize_with(column_count, Column::default);
        let measure = view.create_pango_layout(None);
        let mut formulas = Formulas::default();
        for (row, cells) in self.rows.into_iter().enumerate() {
            for (column, runs) in cells.into_iter().enumerate() {
                let label = gtk::Box::new(gtk::Orientation::Vertical, 0);
                label.add_css_class("table-cell");
                if row == 0 {
                    label.add_css_class("table-header");
                }
                let text: String = runs.iter().map(|run| run.text.as_str()).collect();
                measure.set_text(&text);
                let natural_width = measure.pixel_size().0.saturating_add(29);
                columns[column].desired = columns[column].desired.max(natural_width.clamp(76, 680));
                let elem: gtk::Widget = if runs
                    .iter()
                    .any(|run| matches!(run.kind, RunKind::Math | RunKind::DisplayMath))
                {
                    let editor = crate::decorations::ReaderView::new();
                    editor.set_editable(false);
                    editor.set_cursor_visible(false);
                    editor.set_wrap_mode(gtk::WrapMode::WordChar);
                    editor.set_accepts_tab(false);
                    editor.set_vexpand(true);
                    editor.add_css_class("table-content");
                    populate_cell(&editor, &runs, &mut formulas);
                    editor.upcast()
                } else {
                    let line = gtk::Label::builder()
                        .selectable(true)
                        .wrap(true)
                        .wrap_mode(pango::WrapMode::WordChar)
                        .xalign(0.0)
                        .build();
                    line.set_markup(&runs.iter().map(markup).collect::<String>());
                    line.upcast()
                };
                label.append(&elem);
                columns[column].cells.push(label.clone());
                grid.attach(&label, column as i32, row as i32, 1, 1);
            }
        }
        let slide = gtk::ScrolledWindow::builder()
            .child(&grid)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        slide.add_css_class("native-table-scroll");
        if !formulas.sources.is_empty() {
            let formulas = std::cell::RefCell::new(Some(formulas));
            slide.connect_map(move |slide| {
                if let Some(formulas) = formulas.take() {
                    formulas.render(slide, font_size);
                }
            });
        }
        Table {
            widget: slide,
            columns,
            width: Cell::new(0),
        }
    }
}

#[derive(Default)]
struct Column {
    desired: i32,
    cells: Vec<gtk::Box>,
}

pub(super) struct Table {
    pub widget: gtk::ScrolledWindow,
    columns: Vec<Column>,
    width: Cell<i32>,
}

impl Table {
    pub(super) fn resize(&self, width: i32) {
        let desired: i32 = self.columns.iter().map(|column| column.desired).sum();
        let spacing = self.columns.len() as i32 + 1;
        let width = width.max(180).min(desired + spacing);
        if self.width.replace(width) == width {
            return;
        }
        self.widget.set_width_request(width);
        let ratio = f64::from(width - spacing) / f64::from(desired.max(1));
        for column in &self.columns {
            let width = (f64::from(column.desired) * ratio).floor().max(76.0) as i32;
            for cell in &column.cells {
                cell.set_width_request(width);
            }
        }
    }
}

fn markup(run: &Run) -> String {
    let mut text = glib::markup_escape_text(&run.text).to_string();
    if run.marks & BOLD != 0 {
        text = format!("<b>{text}</b>");
    }
    if run.marks & ITALIC != 0 {
        text = format!("<i>{text}</i>");
    }
    if run.marks & STRIKE != 0 {
        text = format!("<s>{text}</s>");
    }
    if run.kind == RunKind::Code {
        text = format!("<tt>{text}</tt>");
    }
    text
}

#[derive(Default)]
struct Formulas {
    sources: Vec<MathSnippet>,
    indices: HashMap<MathSnippet, usize>,
    placements: Vec<(gtk::TextView, gtk::TextMark, gtk::TextMark, usize, String)>,
}

fn populate_cell(editor: &gtk::TextView, runs: &[Run], formulas: &mut Formulas) {
    let buffer = editor.buffer();
    for run in runs {
        let mut end = buffer.end_iter();
        let from = end.offset();
        buffer.insert_markup(&mut end, &markup(run));
        if matches!(run.kind, RunKind::Math | RunKind::DisplayMath) && run.text.len() <= 8192 {
            let formula = MathSnippet {
                tex: run.text.clone(),
                display: false,
            };
            let index = if let Some(index) = formulas.indices.get(&formula) {
                *index
            } else {
                if formulas.sources.len() >= 128 {
                    continue;
                }
                let index = formulas.sources.len();
                formulas.indices.insert(formula.clone(), index);
                formulas.sources.push(formula);
                index
            };
            let start = buffer.create_mark(None, &buffer.iter_at_offset(from), false);
            let end = buffer.create_mark(None, &end, true);
            let original = run
                .source_syntax
                .clone()
                .unwrap_or_else(|| run.text.clone());
            formulas
                .placements
                .push((editor.clone(), start, end, index, original));
        }
    }
}

impl Formulas {
    fn render(self, widget: &gtk::ScrolledWindow, font_size: f64) {
        let Some(engine) = crate::engine_path() else {
            return;
        };
        let Ok(input) = serde_json::to_string(&self.sources) else {
            return;
        };
        let Ok(worker) = gio::Subprocess::newv(
            &[
                engine.as_os_str(),
                OsStr::new("formula-images-partial-json"),
            ],
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_PIPE
                | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            return;
        };
        let target = widget.downgrade();
        let completed = worker.clone();
        let watchdog = worker.clone();
        let timeout = glib::timeout_add_local_once(std::time::Duration::from_secs(10), move || {
            watchdog.force_exit();
        });
        worker.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |response| {
            if let Some(source) = glib::MainContext::default().find_source_by_id(&timeout) {
                source.destroy();
            }
            let Some(widget) = target.upgrade() else {
                return;
            };
            if let Ok((Some(json), _)) = response {
                if completed.is_successful() {
                    if let Ok(images) = serde_json::from_str::<Vec<Option<FormulaImage>>>(&json) {
                        let density = f64::from(widget.scale_factor().clamp(2, 4));
                        let mut budget = 4 * 1024 * 1024;
                        let paintables = crate::graphics::formula_paintables(
                            &images,
                            &widget.color(),
                            font_size / crate::fonts::DEFAULT_SIZE,
                            density,
                            &mut budget,
                        );
                        for (editor, start, end, index, original) in self.placements {
                            let buffer = editor.buffer();
                            if let Some(Some((paintable, rise))) = paintables.get(index) {
                                let mut from = buffer.iter_at_mark(&start);
                                let mut to = buffer.iter_at_mark(&end);
                                buffer.delete(&mut from, &mut to);
                                buffer.insert_paintable(&mut from, paintable);
                                let tag = gtk::TextTag::builder().rise(*rise).build();
                                buffer.tag_table().add(&tag);
                                buffer.apply_tag(
                                    &tag,
                                    &buffer.iter_at_offset(from.offset() - 1),
                                    &from,
                                );
                                if let Some(reader) =
                                    editor.downcast_ref::<crate::decorations::ReaderView>()
                                {
                                    reader.retain_formula_source(
                                        buffer.iter_at_offset(from.offset() - 1),
                                        original,
                                    );
                                }
                                editor.set_height_request(
                                    editor
                                        .height_request()
                                        .max(paintable.intrinsic_height() + 2),
                                );
                            }
                            buffer.delete_mark(&start);
                            buffer.delete_mark(&end);
                        }
                    }
                }
            }
        });
    }
}
