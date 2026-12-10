use gtk::{gio, glib, pango, prelude::*};
use smd_document::{Block, MathSnippet, Run, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub(super) struct Model {
    rows: Vec<Vec<Vec<Run>>>,
    /// Where the table's first row starts in the note (`Block::source_start`).
    source_start: Option<usize>,
    /// The table's Markdown as written, for Copy as Markdown.
    source: Option<String>,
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
        Self { rows, source_start: blocks.first().and_then(|block| block.source_start), source: None }
    }

    /// Copy gives the table's own Markdown from `note` (maths, code and
    /// marks exactly as written) rather than Markdown rebuilt from cells.
    pub(super) fn find_source(&mut self, note: &str) {
        self.source = self.source_start.and_then(|at| smd_document::table_source(note, at));
    }

    pub(super) fn set_source(&mut self, markdown: String) {
        self.source = Some(markdown);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn rows(&self) -> &[Vec<Vec<Run>>] {
        &self.rows
    }

    pub(super) fn logical_size(&self) -> (usize, usize) {
        (
            self.rows.len(),
            self.rows.iter().map(Vec::len).max().unwrap_or(0),
        )
    }

    pub(super) fn mount(self, view: &gtk::TextView, font_size: f64) -> Table {
        let markdown = self.source.clone().unwrap_or_else(|| crate::media_copy::table_markdown(&self.rows));
        let html = crate::media_copy::table_html(&self.rows);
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
        // Row-major, in `search_text` order, for Find.
        let mut found_cells = Vec::new();
        for (row, cells) in self.rows.into_iter().enumerate() {
            for (column, runs) in cells.into_iter().enumerate() {
                let label = gtk::Box::new(gtk::Orientation::Vertical, 0);
                label.add_css_class("table-cell");
                if row == 0 {
                    label.add_css_class("table-header");
                }
                let text: String = runs.iter().map(|run| run.text.as_str()).collect();
                // Headers render semibold (650): measure them so, or their
                // longest word gets hyphenated inside a too-narrow column.
                let weight = pango::AttrList::new();
                if row == 0 {
                    weight.insert(pango::AttrInt::new_weight(pango::Weight::__Unknown(650)));
                }
                measure.set_attributes(Some(&weight));
                measure.set_text(&text);
                let natural_width = measure.pixel_size().0.saturating_add(29);
                let longest_word = text
                    .split_whitespace()
                    .max_by_key(|word| word.chars().count())
                    .unwrap_or("");
                measure.set_text(longest_word);
                let minimum = (measure.pixel_size().0 + 32).clamp(76, 260);
                measure.set_attributes(None);
                let has_math = runs
                    .iter()
                    .any(|run| matches!(run.kind, RunKind::Math | RunKind::DisplayMath));
                // A formula cell's raw TeX is only an estimate until its
                // formulas render; prose cells are final now.
                let desired = natural_width.clamp(minimum, 680);
                if !has_math {
                    columns[column].base_minimum = columns[column].base_minimum.max(minimum);
                    columns[column].base_desired = columns[column].base_desired.max(desired);
                    columns[column].base_full = columns[column].base_full.max(natural_width);
                }
                columns[column].minimum = columns[column].minimum.max(minimum);
                columns[column].desired = columns[column].desired.max(desired);
                columns[column].full = columns[column].full.max(natural_width);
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
                    // Measured again once the formulas render: the text
                    // around them, and its longest word.
                    let prose: String = runs
                        .iter()
                        .filter(|run| !matches!(run.kind, RunKind::Math | RunKind::DisplayMath))
                        .map(|run| run.text.as_str())
                        .collect();
                    measure.set_text(&prose);
                    let prose_width = measure.pixel_size().0;
                    let prose_word = prose
                        .split_whitespace()
                        .max_by_key(|word| word.chars().count())
                        .unwrap_or("");
                    measure.set_text(prose_word);
                    let word_width = measure.pixel_size().0;
                    formulas.cells.push(CellMetrics {
                        column,
                        prose_width,
                        word_width,
                        pieces: Vec::new(),
                    });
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
                found_cells.push((label.clone(), text.chars().count()));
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
        crate::wide::make(&slide);
        let (frame, tools) = copy_frame(&slide, &grid, markdown, html);
        frame.set_margin_top(font_size.round() as i32);
        frame.set_margin_bottom((font_size * 0.43).round() as i32);
        let layout = Rc::new(Layout {
            grid: grid.clone(),
            columns: RefCell::new(columns),
            width: Cell::new(0),
            available: Cell::new(0),
        });
        if !formulas.sources.is_empty() {
            let formulas = RefCell::new(Some(formulas));
            let target = Rc::downgrade(&layout);
            slide.connect_map(move |slide| {
                if let Some(formulas) = formulas.take() {
                    formulas.render(slide, font_size, target.clone());
                }
            });
        }
        Table { widget: slide, frame, tools, gutter: std::cell::Cell::new(true), layout, cells: found_cells }
    }
}

/// Room beside a narrow table for its copy button.
const GUTTER: i32 = 48;

/// The table in an overlay with its tools (a copy button; Live adds an
/// edit button) at its top-right corner, beside a narrow table or over a
/// full-width one's corner, shown while the pointer is over the table.
/// Copy offers Markdown (the note's own) or an image; the right-click
/// menu offers the same through `copy_table_at`.
fn copy_frame(slide: &gtk::ScrolledWindow, grid: &gtk::Grid, markdown: String, html: String) -> (gtk::Overlay, gtk::Box) {
    let frame = gtk::Overlay::builder().child(slide).css_classes(["native-table-frame"]).build();
    let actions = gio::SimpleActionGroup::new();
    let content = Rc::new((markdown, html));
    for (name, as_image) in [("copy-markdown", false), ("copy-image", true)] {
        let action = gio::SimpleAction::new(name, None);
        let (target, table, content) = (frame.downgrade(), grid.downgrade(), content.clone());
        action.connect_activate(move |_, _| {
            if let (Some(frame), Some(grid)) = (target.upgrade(), table.upgrade()) {
                crate::media_copy::copy_table(frame.upcast_ref(), grid.upcast_ref(), &content.0, &content.1, as_image);
            }
        });
        actions.add_action(&action);
    }
    frame.insert_action_group("table", Some(&actions));
    let menu = gio::Menu::new();
    menu.append(Some(crate::i18n::tr("Copy as Markdown")), Some("table.copy-markdown"));
    menu.append(Some(crate::i18n::tr("Copy as image")), Some("table.copy-image"));
    let button = gtk::MenuButton::builder()
        .icon_name("smd-copy-symbolic")
        .menu_model(&menu)
        .css_classes(["media-copy"])
        .focus_on_click(false)
        .build();
    button.set_cursor_from_name(Some("pointer"));
    button.update_property(&[gtk::accessible::Property::Label(crate::i18n::tr("Copy table"))]);
    crate::glass::tip(&button, crate::i18n::tr("Copy table"));
    let tools = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["table-tools"])
        .visible(false)
        .build();
    tools.append(&button);
    let menu_button = button.downgrade();
    own_clicks(&button, move || {
        if let Some(button) = menu_button.upgrade() {
            button.popup();
        }
    });
    frame.add_overlay(&tools);
    // Kept while a tool's menu is open or the pointer is on a tool.
    let busy = |tools: &gtk::Box| {
        let mut child = tools.first_child();
        while let Some(widget) = child {
            if widget.downcast_ref::<gtk::MenuButton>().is_some_and(gtk::MenuButton::is_active)
                || widget.state_flags().intersects(gtk::StateFlags::PRELIGHT | gtk::StateFlags::ACTIVE)
            {
                return true;
            }
            child = widget.next_sibling();
        }
        false
    };
    let motion = gtk::EventControllerMotion::new();
    let shown = tools.downgrade();
    motion.connect_enter(move |_, _, _| {
        if let Some(tools) = shown.upgrade() {
            tools.set_visible(true);
        }
    });
    let shown = tools.downgrade();
    motion.connect_leave(move |_| {
        if let Some(tools) = shown.upgrade().filter(|tools| !busy(tools)) {
            tools.set_visible(false);
        }
    });
    frame.add_controller(motion);
    let (watched, shown) = (frame.downgrade(), tools.downgrade());
    button.connect_active_notify(move |button| {
        if !button.is_active() && !watched.upgrade().is_some_and(|frame| frame.state_flags().contains(gtk::StateFlags::PRELIGHT)) {
            if let Some(tools) = shown.upgrade() {
                tools.set_visible(false);
            }
        }
    });
    (frame, tools)
}

/// A tool button takes its press for itself and acts on release, so the
/// press never reaches the text view around a table in Live (which would
/// put the caret into the table and show its source).
pub(super) fn own_clicks(button: &impl IsA<gtk::Widget>, activate: impl Fn() + 'static) {
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_PRIMARY);
    click.connect_pressed(|gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    click.connect_released(move |gesture, _, x, y| {
        let widget = gesture.widget();
        if widget.is_some_and(|widget| widget.contains(x, y)) {
            activate();
        }
    });
    button.add_controller(click);
}

/// Copy the table under widget point (`x`, `y`) of `view`, if any.
pub(super) fn copy_table_at(view: &gtk::TextView, x: f64, y: f64) -> Option<gtk::Overlay> {
    let mut node = view.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(widget) = node {
        if widget.has_css_class("native-table-frame") {
            return widget.downcast::<gtk::Overlay>().ok();
        }
        if widget == *view.upcast_ref::<gtk::Widget>() {
            return None;
        }
        node = widget.parent();
    }
    None
}

#[derive(Default)]
struct Column {
    desired: i32,
    minimum: i32,
    /// The longest cell on one line, uncapped.
    full: i32,
    /// The widths prose cells alone ask for.
    base_desired: i32,
    base_minimum: i32,
    base_full: i32,
    cells: Vec<gtk::Box>,
}

/// Column widths, shared with the formula job so a column is measured
/// again from its rendered formulas, as the Qt reader's auto table layout.
struct Layout {
    grid: gtk::Grid,
    columns: RefCell<Vec<Column>>,
    width: Cell<i32>,
    available: Cell<i32>,
}

impl Layout {
    fn natural_width(&self) -> i32 {
        let columns = self.columns.borrow();
        columns.iter().map(|column| column.desired).sum::<i32>() + columns.len() as i32 + 1
    }

    /// Content-aware widths, as a browser's auto table layout: a column
    /// asks for its longest cell on one line (`desired`), may wrap down to
    /// about four lines (`floor`) but never below its longest word or
    /// widest formula (`minimum`: maths is never squeezed). The column's
    /// room goes to the floors first, then to each column in proportion to
    /// what it still wants; only floors that do not fit scroll sideways.
    fn apply(&self, available: i32, force: bool) {
        self.available.set(available);
        let columns = self.columns.borrow();
        let spacing = columns.len() as i32 + 1;
        let widths = balance(&columns, if available > 0 { available - spacing } else { i32::MAX / 4 });
        let width = widths.iter().sum::<i32>() + spacing;
        if self.width.replace(width) == width && !force {
            return;
        }
        // A gutter for the scrollbar of a table wider than the column, as
        // in the Qt reader, so the thumb never covers the last row.
        self.grid.set_margin_bottom(if available > 0 && width > available.max(180) { 14 } else { 0 });
        for (column, width) in columns.iter().zip(widths) {
            for cell in &column.cells {
                cell.set_width_request(width);
            }
        }
        // A text view reports the height of its last width; once the cells
        // have their new widths it is asked again, so wrapped lines are
        // never cut off at the bottom of a row.
        let cells: Vec<gtk::Widget> = columns
            .iter()
            .flat_map(|column| column.cells.iter())
            .filter_map(|cell| cell.first_child().filter(|child| child.is::<gtk::TextView>()))
            .collect();
        if !cells.is_empty() {
            self.grid.add_tick_callback(move |_, _| {
                for cell in &cells {
                    cell.queue_resize();
                }
                glib::ControlFlow::Break
            });
        }
    }
}

/// Column widths for `room` pixels of cells (see `Layout::apply`): the
/// one rule every Reze reader shares (`smd_document::table_layout`).
fn balance(columns: &[Column], room: i32) -> Vec<i32> {
    use smd_document::table_layout::{table_column_widths, ColumnMeasure};
    // A wide window keeps each column at its capped wish (680 px) instead of
    // stretching the table across it.
    let desired: Vec<i32> = columns.iter().map(|column| column.desired.max(column.minimum)).collect();
    if desired.iter().sum::<i32>() <= room {
        return desired;
    }
    let measures: Vec<ColumnMeasure> = columns
        .iter()
        .map(|column| ColumnMeasure {
            longest_word: column.minimum as f32,
            // A minimum above the 260 px word cap comes from a formula or
            // picture, which never shrinks.
            widest_object: if column.minimum > 260 { column.minimum as f32 } else { 0.0 },
            one_line: column.full.max(column.minimum) as f32,
        })
        .collect();
    // Cells are about 16 px text; the rule's em-based limits use it.
    let (shared, _) = table_column_widths(&measures, room as f32, 16.0);
    let mut widths: Vec<i32> = shared.iter().map(|width| width.floor() as i32).collect();
    if widths.iter().sum::<i32>() > room {
        return widths;
    }
    // Hand the pixels lost to rounding to the widest columns, so the grid
    // fills its scroller exactly (no strip, no 1 px overflow).
    let mut short = room - widths.iter().sum::<i32>();
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(widths[index]));
    while short > 0 && !order.is_empty() {
        for &index in &order {
            if short == 0 {
                break;
            }
            widths[index] += 1;
            short -= 1;
        }
    }
    widths
}

pub(super) struct Table {
    pub widget: gtk::ScrolledWindow,
    /// What is mounted in the note: the table with its hover copy button.
    pub frame: gtk::Overlay,
    /// The hover tools: Copy, and in Live Edit.
    pub tools: gtk::Box,
    /// Whether a narrow table's tools sit beside it, in a gutter.
    pub gutter: std::cell::Cell<bool>,
    layout: Rc<Layout>,
    /// Each cell and its text length in characters, in `search_text` order.
    cells: Vec<(gtk::Box, usize)>,
}

impl Table {
    /// Mark the cell holding characters `at..` of `search_text` (cells are
    /// joined by " | ") and slide it into view; `None` clears the mark.
    pub(super) fn highlight(&self, at: Option<usize>) {
        let mut start = 0;
        let mut target = None;
        for (cell, length) in &self.cells {
            let hit = at.is_some_and(|at| at >= start && at < start + length.max(&1));
            if hit {
                cell.add_css_class("cell-match");
                target = Some(cell.clone());
            } else {
                cell.remove_css_class("cell-match");
            }
            start += length + 3;
        }
        if let Some(cell) = target {
            let adjustment = self.widget.hadjustment();
            if let Some(bounds) = cell.compute_bounds(&self.layout.grid) {
                let (left, right) = (f64::from(bounds.x()), f64::from(bounds.x() + bounds.width()));
                let (value, page) = (adjustment.value(), adjustment.page_size());
                if left < value || right > value + page {
                    adjustment.set_value((left - 24.0).max(0.0));
                }
            }
        }
    }

    pub(super) fn resize(&self, width: i32) {
        let table = width.max(180).min(self.natural_width());
        self.widget.set_width_request(table);
        // A table narrower than the column keeps its copy button in a
        // gutter beside it, off its header; a full-width one overlays it.
        let gutter = self.gutter.get() && table + GUTTER <= width;
        self.widget.set_halign(if gutter { gtk::Align::Start } else { gtk::Align::Fill });
        self.frame.set_size_request(if gutter { table + GUTTER } else { -1 }, -1);
        // A column of tools in the gutter; a row over a wide table's corner.
        self.tools.set_orientation(if gutter { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        if gutter {
            self.tools.remove_css_class("over-table");
        } else {
            self.tools.add_css_class("over-table");
        }
        self.layout.apply(width, false);
    }

    fn natural_width(&self) -> i32 {
        self.layout.natural_width()
    }
}

struct CellMetrics {
    column: usize,
    prose_width: i32,
    word_width: i32,
    /// Formula pieces in this cell, as indices into `Formulas::sources`.
    pieces: Vec<usize>,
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
    placements: Vec<(gtk::TextView, gtk::TextMark, gtk::TextMark, Vec<usize>, String)>,
    cells: Vec<CellMetrics>,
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
            // Long formulas break after top-level relations and operators,
            // as KaTeX does in the Qt reader.
            let mut indices = Vec::new();
            for tex in crate::math_break::pieces(&run.text) {
                let formula = MathSnippet { tex, display: false };
                if let Some(index) = formulas.indices.get(&formula) {
                    indices.push(*index);
                    continue;
                }
                if formulas.sources.len() >= 160 {
                    break;
                }
                let index = formulas.sources.len();
                formulas.indices.insert(formula.clone(), index);
                formulas.sources.push(formula);
                indices.push(index);
            }
            if indices.is_empty() {
                continue;
            }
            if let Some(cell) = formulas.cells.last_mut() {
                cell.pieces.extend(&indices);
            }
            let start = buffer.create_mark(None, &buffer.iter_at_offset(from), false);
            let end = buffer.create_mark(None, &end, true);
            let original = run
                .source_syntax
                .clone()
                .unwrap_or_else(|| run.text.clone());
            formulas
                .placements
                .push((editor.clone(), start, end, indices, original));
        }
    }
}

impl Formulas {
    fn render(self, widget: &gtk::ScrolledWindow, font_size: f64, layout: std::rc::Weak<Layout>) {
        self.attempt(widget, font_size, layout, 0);
    }

    fn attempt(self, widget: &gtk::ScrolledWindow, font_size: f64, layout: std::rc::Weak<Layout>, failures: u32) {
        let Some(engine) = crate::engine_path() else {
            return;
        };
        let target = widget.downgrade();
        let sources = self.sources.clone();
        // The table lives as long as its widget; the job is never cancelled.
        let _job = crate::formula_job::start(&engine, &sources, widget, move |result| {
            let Some(widget) = target.upgrade() else {
                return;
            };
            let Some(images) = result else {
                // A failed job is retried, so the cells never keep TeX source
                // because the engine was busy.
                if failures < 6 {
                    let target = widget.downgrade();
                    glib::timeout_add_local_once(crate::formula_job::backoff(failures + 1), move || {
                        if let Some(widget) = target.upgrade() {
                            self.attempt(&widget, font_size, layout, failures + 1);
                        }
                    });
                }
                return;
            };
            let density = f64::from(widget.scale_factor().clamp(2, 4));
            let paintables = crate::graphics::formula_paintables(
                &images,
                &widget.color(),
                font_size / crate::fonts::DEFAULT_SIZE,
                density,
                &mut (4 * 1024 * 1024),
                false,
            );
            for (editor, start, end, indices, original) in self.placements {
                let buffer = editor.buffer();
                let pieces: Option<Vec<_>> = indices
                    .iter()
                    .map(|index| paintables.get(*index).and_then(Option::as_ref))
                    .collect();
                if let Some(pieces) = pieces {
                    let mut from = buffer.iter_at_mark(&start);
                    let mut to = buffer.iter_at_mark(&end);
                    let links: Vec<_> = crate::links::tags(&from).collect();
                    buffer.delete(&mut from, &mut to);
                    for (piece, (paintable, rise)) in pieces.into_iter().enumerate() {
                        buffer.insert_paintable(&mut from, paintable);
                        let tag = gtk::TextTag::builder().rise(*rise).build();
                        buffer.tag_table().add(&tag);
                        let offset = buffer.iter_at_offset(from.offset() - 1);
                        for link in &links {
                            buffer.apply_tag(link, &offset, &from);
                        }
                        buffer.apply_tag(&tag, &offset, &from);
                        if let Some(reader) = editor.downcast_ref::<crate::decorations::ReaderView>() {
                            // Copying gives the whole formula once.
                            let source = if piece == 0 { original.clone() } else { String::new() };
                            reader.retain_formula_source(offset, source);
                        }
                        editor.set_height_request(
                            editor
                                .height_request()
                                .max(paintable.intrinsic_height() + 2),
                        );
                    }
                }
                buffer.delete_mark(&start);
                buffer.delete_mark(&end);
            }
            let Some(layout) = layout.upgrade() else {
                return;
            };
            {
                let mut columns = layout.columns.borrow_mut();
                let mut measured = vec![None::<(i32, i32)>; columns.len()];
                for cell in &self.cells {
                    let widths: Vec<i32> = cell
                        .pieces
                        .iter()
                        .filter_map(|index| paintables.get(*index).and_then(Option::as_ref))
                        .map(|(paintable, _)| paintable.intrinsic_width())
                        .collect();
                    let Some(widest) = widths.iter().max() else {
                        continue;
                    };
                    // No cap: a formula is never clipped or broken.
                    let minimum = (cell.word_width.max(*widest) + 32).max(76);
                    let natural = (cell.prose_width + widths.iter().sum::<i32>() + 32).max(minimum);
                    let entry = measured[cell.column].get_or_insert((0, 0));
                    *entry = (entry.0.max(minimum), entry.1.max(natural));
                }
                for (column, measured) in columns.iter_mut().zip(measured) {
                    if let Some((minimum, natural)) = measured {
                        column.minimum = column.base_minimum.max(minimum);
                        column.full = column.base_full.max(natural);
                        column.desired = column.base_desired.max(natural.min(680)).max(column.minimum);
                    }
                }
            }
            // The rendered formulas replace the TeX estimate: the scroller
            // takes the table's real width, so a table that fits never shows
            // a scrollbar or a clipped edge, and a wide one scrolls fully.
            if let Some(widget) = target.upgrade() {
                let table = layout.available.get().max(180).min(layout.natural_width());
                widget.set_width_request(table);
                // A table with its tools in a gutter: the gutter follows it.
                if let Some(frame) = widget.parent().filter(|frame| frame.width_request() > 0) {
                    frame.set_width_request(table + GUTTER);
                }
            }
            layout.apply(layout.available.get(), true);
        });
    }
}

#[cfg(test)]
mod wide_tests {
    use super::{Column, Layout};
    use gtk::prelude::*;
    use std::cell::{Cell, RefCell};

    fn layout(columns: &[(i32, i32, i32)]) -> (Layout, Vec<gtk::Box>) {
        let cells: Vec<gtk::Box> = columns.iter().map(|_| gtk::Box::new(gtk::Orientation::Vertical, 0)).collect();
        let columns = columns
            .iter()
            .zip(&cells)
            .map(|(&(full, desired, minimum), cell)| Column { full, desired, minimum, cells: vec![cell.clone()], ..Column::default() })
            .collect();
        (Layout { grid: gtk::Grid::new(), columns: RefCell::new(columns), width: Cell::new(0), available: Cell::new(0) }, cells)
    }

    fn widths(cells: &[gtk::Box]) -> Vec<i32> {
        cells.iter().map(|cell| cell.width_request()).collect()
    }

    /// The Quantum Physics note's comparison table: three prose columns
    /// wrap to a few lines inside the column instead of scrolling.
    #[gtk::test]
    fn prose_columns_wrap_a_few_lines_before_the_table_scrolls() {
        // (one line, capped wish, longest word)
        let (layout, cells) = layout(&[(520, 520, 120), (1240, 680, 140), (1180, 680, 130)]);
        layout.apply(1100, true);
        let fitted = widths(&cells);
        assert_eq!(fitted.iter().sum::<i32>() + 4, 1100, "{fitted:?}");
        assert_eq!(layout.grid.margin_bottom(), 0);
        // Each column at or above its floor (about four lines).
        for (width, full) in fitted.iter().zip([520, 1240, 1180]) {
            assert!(*width >= full / 4 + 32, "{fitted:?}");
        }
        // Room to spare: every column on its wish, no gutter.
        layout.apply(2400, true);
        assert_eq!(widths(&cells), vec![520, 680, 680]);
    }

    /// Only when the floors do not fit does the table scroll sideways, and
    /// a formula column never goes below its widest formula.
    #[gtk::test]
    fn a_table_whose_floors_do_not_fit_scrolls_and_keeps_formulas_whole() {
        let (layout, cells) = layout(&[(300, 300, 120), (900, 680, 560), (260, 260, 90)]);
        layout.apply(400, true);
        assert_eq!(widths(&cells), vec![120, 560, 90]);
        assert_eq!(layout.grid.margin_bottom(), 14);
        assert!(layout.width.get() > 400);
    }
}
