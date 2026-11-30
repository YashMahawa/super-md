use gtk::{glib, pango, prelude::*};
use smd_document::{Block, MathSnippet, Run, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::Cell;
use std::collections::HashMap;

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

    pub(super) fn mount(self, view: &gtk::TextView, font_size: f64) -> Table {
        let grid = gtk::Grid::new();
        grid.add_css_class("native-table");
        grid.set_column_spacing(1);
        grid.set_row_spacing(1);
        let (_, column_count) = self.logical_size();
        let mut columns = Vec::with_capacity(column_count);
        columns.resize_with(column_count, Column::default);
        let measure = view.create_pango_layout(None);
        let leading = crate::fonts::ReadingFont::get()
            .map_or(crate::fonts::DEFAULT_LEADING, |font| font.line_height());
        let line_height = (font_size * leading).ceil() as i32;
        let label_spacing = pango::AttrList::new();
        label_spacing.insert(pango::AttrInt::new_line_height_absolute(
            line_height * pango::SCALE,
        ));
        measure.set_text("Mg");
        let extra = (line_height - measure.pixel_size().1).max(0);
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
                let longest_word = text
                    .split_whitespace()
                    .max_by_key(|word| word.chars().count())
                    .unwrap_or("");
                measure.set_text(longest_word);
                let minimum = (measure.pixel_size().0 + 32).clamp(76, 210);
                columns[column].minimum = columns[column].minimum.max(minimum);
                columns[column].desired = columns[column]
                    .desired
                    .max(natural_width.clamp(minimum, 680));
                let has_links = runs
                    .iter()
                    .any(|run| run.kind != RunKind::Image && run.target.is_some());
                let elem: gtk::Widget = if has_links
                    || runs
                        .iter()
                        .any(|run| matches!(run.kind, RunKind::Math | RunKind::DisplayMath))
                {
                    let editor = crate::decorations::ReaderView::new();
                    editor.set_editable(false);
                    editor.set_cursor_visible(false);
                    editor.set_wrap_mode(gtk::WrapMode::WordChar);
                    editor.set_accepts_tab(false);
                    editor.set_pixels_inside_wrap(extra);
                    editor.set_pixels_above_lines(extra / 2);
                    editor.set_pixels_below_lines(extra - extra / 2);
                    editor.add_css_class("table-content");
                    populate_cell(&editor, &runs, &mut formulas);
                    if has_links {
                        crate::links::connect_reader(&editor);
                    }
                    editor.upcast()
                } else {
                    let line = gtk::Label::builder()
                        .selectable(true)
                        .wrap(true)
                        .wrap_mode(pango::WrapMode::WordChar)
                        .xalign(0.0)
                        .build();
                    line.set_attributes(Some(&label_spacing));
                    line.set_markup(&runs.iter().map(markup).collect::<String>());
                    line.upcast()
                };
                elem.set_valign(gtk::Align::Center);
                elem.set_vexpand(true);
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
        slide.set_margin_top(font_size.round() as i32);
        slide.set_margin_bottom((font_size * 0.43).round() as i32);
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
    minimum: i32,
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
        let minimum: i32 = self.columns.iter().map(|column| column.minimum).sum();
        let spacing = self.columns.len() as i32 + 1;
        let width = width.max(180).min(desired + spacing);
        if self.width.replace(width) == width {
            return;
        }
        self.widget.set_width_request(width);
        let extra = (width - spacing - minimum).max(0);
        let ratio = f64::from(extra) / f64::from((desired - minimum).max(1));
        for column in &self.columns {
            let width = column.minimum
                + (f64::from(column.desired - column.minimum) * ratio).floor() as i32;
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
        if run.kind != RunKind::Image {
            if let Some(href) = run.target.as_deref() {
                crate::links::tag_range(&buffer, &buffer.iter_at_offset(from), &end, href);
            }
        }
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
        let target = widget.downgrade();
        crate::formula_job::start(&engine, &self.sources, move |result| {
            let Some(widget) = target.upgrade() else {
                return;
            };
            let density = f64::from(widget.scale_factor().clamp(2, 4));
            let paintables = crate::graphics::formula_paintables(
                &result.unwrap_or_default(),
                &widget.color(),
                font_size / crate::fonts::DEFAULT_SIZE,
                density,
                &mut (4 * 1024 * 1024),
            );
            for (editor, start, end, index, original) in self.placements {
                let buffer = editor.buffer();
                if let Some(Some((paintable, rise))) = paintables.get(index) {
                    let mut from = buffer.iter_at_mark(&start);
                    let mut to = buffer.iter_at_mark(&end);
                    let links: Vec<_> = crate::links::tags(&from).collect();
                    buffer.delete(&mut from, &mut to);
                    buffer.insert_paintable(&mut from, paintable);
                    let tag = gtk::TextTag::builder().rise(*rise).build();
                    buffer.tag_table().add(&tag);
                    let offset = buffer.iter_at_offset(from.offset() - 1);
                    for link in links {
                        buffer.apply_tag(&link, &offset, &from);
                    }
                    buffer.apply_tag(&tag, &offset, &from);
                    if let Some(reader) = editor.downcast_ref::<crate::decorations::ReaderView>() {
                        reader.retain_formula_source(offset, original);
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
        });
    }
}
