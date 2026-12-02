use gtk::{gdk, glib, graphene, gsk, prelude::*};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Live-mode heading scale, weight and spacing; Read uses `reader_layout::HEADINGS`.
pub(super) const HEADINGS: [(f64, i32, f64, f64); 6] = [
    (2.0, 800, 17.0, 14.0),
    (1.5, 700, 32.0, 18.0),
    (1.17, 700, 28.0, 17.0),
    (1.0, 700, 21.0, 13.0),
    (0.83, 700, 17.0, 11.0),
    (0.67, 700, 15.0, 10.0),
];

pub(super) enum Kind {
    Rule,
    /// Distance below the heading's line box, or negative for Live's text-based rule.
    HeadingRule(f32),
    /// Accent, top inset from the first line box, bottom trim from the last,
    /// and the title icon.
    Callout(gdk::RGBA, f32, f32, Option<&'static str>),
    /// A fenced code block box with the same insets.
    Code(f32, f32),
}

pub(super) struct Decoration {
    pub start: i32,
    pub end: i32,
    pub kind: Kind,
}

struct Band {
    start: gtk::TextMark,
    end: gtk::TextMark,
    kind: Kind,
}

struct MountedTable {
    anchor: gtk::TextChildAnchor,
    text: Rc<str>,
    table: crate::table::Table,
}

/// `.callout-title::before` icons from the shared reader.
pub(super) fn callout_icon(kind: &str) -> &'static str {
    match kind {
        "tip" | "hint" => include_str!("../../../public/icons/CalloutTip.svg"),
        "warning" | "caution" => include_str!("../../../public/icons/CalloutWarning.svg"),
        "error" | "danger" => include_str!("../../../public/icons/CalloutError.svg"),
        "success" => include_str!("../../../public/icons/CalloutSuccess.svg"),
        "question" | "faq" => include_str!("../../../public/icons/CalloutQuestion.svg"),
        "answer" | "solution" => include_str!("../../../public/icons/CalloutAnswer.svg"),
        "example" => include_str!("../../../public/icons/CalloutExample.svg"),
        "quote" => include_str!("../../../public/icons/CalloutQuote.svg"),
        _ => include_str!("../../../public/icons/CalloutInfo.svg"),
    }
}

fn icon_texture(svg: &'static str, accent: &gdk::RGBA, size: f64) -> Option<gdk::Texture> {
    thread_local! {
        static ICONS: RefCell<HashMap<(usize, String, u32), Option<gdk::Texture>>> =
            RefCell::new(HashMap::new());
    }
    let ink = format!(
        "#{:02x}{:02x}{:02x}",
        (accent.red() * 255.0).round() as u8,
        (accent.green() * 255.0).round() as u8,
        (accent.blue() * 255.0).round() as u8
    );
    let key = (svg.as_ptr() as usize, ink.clone(), size.round() as u32);
    ICONS.with(|icons| {
        icons
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let tinted = regex::Regex::new(r##"fill="#[0-9a-fA-F]{3,6}""##)
                    .unwrap()
                    .replace_all(svg, format!("fill=\"{ink}\"").as_str())
                    .into_owned();
                crate::graphics::raster_texture(&tinted, size, size, false, u32::MAX)
            })
            .clone()
    })
}

pub(super) fn callout_color(kind: &str) -> gdk::RGBA {
    let (light_mode, primary) = crate::appearance::Skin::callout_appearance();
    let (dark, light) = match kind {
        "tip" | "success" | "check" => ("#39aa7a", "#1b6948"),
        "warning" | "caution" => ("#d49a3d", "#7d520d"),
        "error" | "danger" | "failure" => ("#df6f72", "#a52b30"),
        "info" | "question" => ("#65a7e6", "#245d92"),
        "example" | "abstract" | "summary" => ("#ad8be3", "#6b3998"),
        _ => return primary,
    };
    gdk::RGBA::parse(if light_mode { light } else { dark }).unwrap()
}

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct ReaderView {
        pub(super) bands: RefCell<[Vec<Band>; 2]>,
        pub(super) tables: RefCell<Vec<MountedTable>>,
        pub(super) jump_started: std::cell::Cell<Option<Instant>>,
        pub(super) jump_alignment: std::cell::Cell<f64>,
        pub(super) copied_math: RefCell<Vec<(gtk::TextMark, String)>>,
        pub(super) projection: RefCell<std::rc::Weak<crate::live_projection::Projection>>,
        pub(super) properties: RefCell<Option<gtk::Widget>>,
        pub(super) code: RefCell<Vec<gtk::Widget>>,
        pub(super) steps: RefCell<Vec<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ReaderView {
        const NAME: &'static str = "SuperMdReaderView";
        type Type = super::ReaderView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for ReaderView {}
    impl WidgetImpl for ReaderView {}
    impl TextViewImpl for ReaderView {
        fn copy_clipboard(&self) {
            let view = self.obj();
            let buffer = view.buffer();
            let Some((from, end)) = buffer.selection_bounds() else {
                return;
            };
            if let Some(text) = view.projected_text(&from, &end) {
                view.clipboard().set_text(&text);
                return;
            }
            let math = self.copied_math.borrow();
            let mut selected: Vec<_> = math
                .iter()
                .filter_map(|(mark, latex)| {
                    let offset = buffer.iter_at_mark(mark).offset();
                    (offset >= from.offset() && offset < end.offset()).then_some((offset, latex))
                })
                .collect();
            if selected.is_empty() {
                self.parent_copy_clipboard();
                return;
            }
            selected.sort_by_key(|(offset, _)| *offset);
            let mut text = String::new();
            let mut cursor = from;
            for (offset, latex) in selected {
                let formula = buffer.iter_at_offset(offset);
                text.push_str(&buffer.text(&cursor, &formula, true));
                text.push_str(latex);
                cursor = buffer.iter_at_offset(offset + 1);
            }
            text.push_str(&buffer.text(&cursor, &end, true));
            view.clipboard().set_text(&text);
        }

        fn cut_clipboard(&self) {
            let view = self.obj();
            let buffer = view.buffer();
            if let Some((start, end)) = buffer.selection_bounds() {
                if let Some(text) = view.projected_text(&start, &end) {
                    if view.is_editable() {
                        view.clipboard().set_text(&text);
                        buffer.delete_selection(true, true);
                    }
                    return;
                }
            }
            self.parent_cut_clipboard();
        }

        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            self.parent_snapshot_layer(layer, snapshot.clone());
            if layer != gtk::TextViewLayer::BelowText {
                return;
            }
            let bands = self.bands.borrow();
            if bands.iter().all(Vec::is_empty) {
                return;
            }
            let view = self.obj();
            let viewport = view.visible_rect();
            let buffer = view.buffer();
            let width = (view.width() - view.left_margin() - view.right_margin()).max(1) as f32;
            let x = view.left_margin() as f32;
            let first = view.line_at_y(viewport.y()).0.offset();
            let last = view.line_at_y(viewport.y() + viewport.height()).0.offset();
            let source_line = buffer.tag_table().lookup("live-source-line");
            for series in bands.iter().rev() {
                let visible =
                    series.partition_point(|band| buffer.iter_at_mark(&band.end).offset() < first);
                for band in &series[visible..] {
                    let from = buffer.iter_at_mark(&band.start);
                    if from.offset() > last {
                        break;
                    }
                    let to = buffer.iter_at_mark(&band.end);
                    let (top, height) = view.line_yrange(&from);
                    match band.kind {
                        Kind::Rule | Kind::HeadingRule(_) => {
                            if matches!(band.kind, Kind::Rule)
                                && source_line.as_ref().is_some_and(|tag| from.has_tag(tag))
                            {
                                continue;
                            }
                            let mut color = view.color();
                            let (y, thickness) = match band.kind {
                                Kind::Rule => {
                                    color.set_alpha(0.72);
                                    ((top + height / 2) as f32, 1.1)
                                }
                                Kind::HeadingRule(offset) if offset >= 0.0 => {
                                    color = crate::appearance::Skin::role("outline");
                                    let (bottom, line_height) = view.line_yrange(&to);
                                    ((bottom + line_height) as f32 + offset, 1.0)
                                }
                                _ => {
                                    color.set_alpha(0.25);
                                    let (bottom, line_height) = view.line_yrange(&to);
                                    let text = view.iter_location(&to);
                                    (
                                        (text.y() + text.height() + 4).min(bottom + line_height - 1)
                                            as f32,
                                        1.0,
                                    )
                                }
                            };
                            snapshot
                                .append_color(&color, &graphene::Rect::new(x, y, width, thickness));
                        }
                        Kind::Callout(accent, inset, trim, icon) => {
                            let (bottom, last_height) = view.line_yrange(&to);
                            let top = top as f32 + inset;
                            let height = ((bottom + last_height) as f32 - trim - top).max(1.0);
                            let area = graphene::Rect::new(x, top, width, height);
                            let shape = gsk::RoundedRect::from_rect(area, 14.0);
                            let mut fill = accent;
                            fill.set_alpha(0.08);
                            let mut edge = accent;
                            edge.set_alpha(0.36);
                            snapshot.push_rounded_clip(&shape);
                            snapshot.append_color(&crate::appearance::Skin::role("surface"), &area);
                            snapshot.append_color(&fill, &area);
                            snapshot.pop();
                            snapshot.append_border(&shape, &[1.0; 4], &[edge; 4]);
                            // `.callout::before`: 4 px, 12 px from each edge, rounded outside.
                            let bar = graphene::Rect::new(x, top + 12.0, 4.0, (height - 24.0).max(1.0));
                            let corner = graphene::Size::new(4.0, 4.0);
                            let none = graphene::Size::zero();
                            snapshot.push_rounded_clip(&gsk::RoundedRect::new(bar, none, corner, corner, none));
                            snapshot.append_color(&accent, &bar);
                            snapshot.pop();
                            if let Some(svg) = icon {
                                let title = view.iter_location(&from);
                                let font = crate::fonts::ReadingFont::get()
                                    .map_or(crate::fonts::DEFAULT_SIZE, |font| font.size());
                                let size = (1.15 * 0.89 * font) as f32;
                                let density = view.scale_factor().max(1) as f64 * 2.0;
                                if let Some(texture) = icon_texture(svg, &accent, f64::from(size) * density) {
                                    let left = (view.left_margin() + 23) as f32;
                                    let y = title.y() as f32 + (title.height() as f32 - size) / 2.0 + 0.5;
                                    snapshot.append_texture(&texture, &graphene::Rect::new(left, y, size, size));
                                }
                            }
                        }
                        Kind::Code(inset, trim) => {
                            let (bottom, last_height) = view.line_yrange(&to);
                            let top = top as f32 + inset;
                            let height = ((bottom + last_height) as f32 - trim - top).max(1.0);
                            let area = graphene::Rect::new(x, top, width, height);
                            let shape = gsk::RoundedRect::from_rect(area, 16.0);
                            let mut edge = crate::appearance::Skin::role("outline");
                            edge.set_alpha(0.6);
                            snapshot.push_rounded_clip(&shape);
                            snapshot.append_color(&crate::reader_layout::code_background(), &area);
                            snapshot.pop();
                            snapshot.append_border(&shape, &[1.0; 4], &[edge; 4]);
                        }
                    }
                }
            }
        }
    }
}

/// A code block's summary line, mounted at its U+FFFC placeholder.
pub(super) struct CodeHeader {
    pub offset: i32,
    pub end: i32,
    pub language: String,
    pub source: String,
}

fn code_header(language: &str, lines: usize, source: &str) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let chevron = gtk::Image::from_icon_name("smd-caret-down-symbolic");
    chevron.add_css_class("code-chevron");
    row.append(&chevron);
    let name = if language.is_empty() { "code".to_owned() } else { language.to_lowercase() };
    row.append(&gtk::Label::builder().label(name).css_classes(["code-language"]).build());
    let count = if lines == 1 { "1 line".to_owned() } else { format!("{lines} lines") };
    row.append(&gtk::Label::builder().label(count).css_classes(["code-lines"]).build());
    let summary = gtk::Button::builder()
        .child(&row)
        .hexpand(true)
        .css_classes(["code-summary"])
        .build();
    summary.set_cursor_from_name(Some("pointer"));
    summary.update_property(&[gtk::accessible::Property::Label(&format!(
        "{} code, {}",
        if language.is_empty() { "Untitled" } else { language },
        if lines == 1 { "1 line".to_owned() } else { format!("{lines} lines") }
    ))]);
    let copy = gtk::Button::builder()
        .label("Copy code")
        .valign(gtk::Align::Center)
        .css_classes(["code-copy"])
        .build();
    copy.set_cursor_from_name(Some("pointer"));
    let source = source.to_owned();
    let reset: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&source);
        button.set_label("Copied");
        if let Some(previous) = reset.borrow_mut().take() {
            previous.remove();
        }
        let weak = button.downgrade();
        let slot = reset.clone();
        *reset.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(1600), move || {
            slot.borrow_mut().take();
            if let Some(button) = weak.upgrade() {
                button.set_label("Copy code");
            }
        }));
    });
    let header = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["code-header"])
        .build();
    header.append(&summary);
    header.append(&copy);
    header.upcast()
}

glib::wrapper! {
    pub struct ReaderView(ObjectSubclass<imp::ReaderView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl ReaderView {
    pub(super) fn new() -> gtk::TextView {
        glib::Object::new::<Self>().upcast()
    }

    pub(super) fn attach_projection(
        &self,
        projection: &std::rc::Rc<crate::live_projection::Projection>,
    ) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp()
            .projection
            .replace(std::rc::Rc::downgrade(projection));
    }

    fn projected_text(&self, first: &gtk::TextIter, last: &gtk::TextIter) -> Option<glib::GString> {
        self.active_projection()?
            .text_at(first.offset(), last.offset())
    }

    pub(super) fn active_projection(
        &self,
    ) -> Option<std::rc::Rc<crate::live_projection::Projection>> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let projection = self.imp().projection.borrow().upgrade()?;
        projection.is_active().then_some(projection)
    }

    pub(super) fn install(&self, buffer: &gtk::TextBuffer, decorations: Vec<Decoration>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.update_decorations(buffer, decorations);
        self.imp().tables.borrow_mut().clear();
        self.imp().properties.replace(None);
        self.imp().code.borrow_mut().clear();
        self.imp().steps.borrow_mut().clear();
        self.imp().copied_math.borrow_mut().clear();
        self.set_buffer(Some(buffer));
        self.cancel_jump();
    }

    pub(super) fn update_decorations(
        &self,
        buffer: &gtk::TextBuffer,
        decorations: Vec<Decoration>,
    ) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let mut bands = [Vec::new(), Vec::new()];
        for item in decorations {
            let index = usize::from(matches!(item.kind, Kind::Callout(..) | Kind::Code(..)));
            bands[index].push(Band {
                start: buffer.create_mark(None, &buffer.iter_at_offset(item.start), true),
                end: buffer.create_mark(None, &buffer.iter_at_offset(item.end), false),
                kind: item.kind,
            });
        }
        for series in &mut bands {
            series.sort_by_key(|band| buffer.iter_at_mark(&band.start).offset());
        }
        for band in self.imp().bands.replace(bands).into_iter().flatten() {
            if let Some(buffer) = band.start.buffer() {
                buffer.delete_mark(&band.start);
                buffer.delete_mark(&band.end);
            }
        }
        self.queue_draw();
    }

    pub(super) fn add_table(
        &self,
        anchor: &gtk::TextChildAnchor,
        model: crate::table::Model,
        font_size: f64,
    ) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let text = model.search_text().into();
        let table = model.mount(self.upcast_ref(), font_size);
        table.resize(self.width() - self.left_margin() - self.right_margin());
        self.add_child_at_anchor(&table.widget, anchor);
        self.imp().tables.borrow_mut().push(MountedTable { anchor: anchor.clone(), text, table });
    }

    pub(super) fn searchable_tables(&self) -> Vec<(i32, Rc<str>)> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let mut tables: Vec<_> = self.imp().tables.borrow().iter()
            .filter(|table| !table.anchor.is_deleted())
            .map(|table| (buffer.iter_at_child_anchor(&table.anchor).offset(), table.text.clone()))
            .collect();
        tables.sort_unstable_by_key(|(offset, _)| *offset);
        tables
    }

    pub(super) fn highlight_table_match(&self, range: Option<std::ops::Range<i32>>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        for table in self.imp().tables.borrow().iter().filter(|table| !table.anchor.is_deleted()) {
            let offset = buffer.iter_at_child_anchor(&table.anchor).offset();
            if range.as_ref().is_some_and(|range| range.contains(&offset)) {
                table.table.widget.add_css_class("table-match");
            } else {
                table.table.widget.remove_css_class("table-match");
            }
        }
    }

    /// Replace the placeholder at the start of the reading buffer with the
    /// document properties card.
    pub(super) fn mount_properties(&self, card: gtk::Widget) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let mut start = buffer.start_iter();
        if start.char() != '\u{fffc}' || start.child_anchor().is_some() {
            return;
        }
        let tags = start.tags();
        let mut end = start;
        end.forward_char();
        buffer.delete(&mut start, &mut end);
        let anchor = buffer.create_child_anchor(&mut start);
        let placed = buffer.start_iter();
        for tag in tags {
            buffer.apply_tag(&tag, &placed, &start);
        }
        card.set_size_request((self.width() - self.left_margin() - self.right_margin()).max(1), -1);
        self.add_child_at_anchor(&card, &anchor);
        self.imp().properties.replace(Some(card));
    }

    /// Mount each `smd-steps` deck at its U+FFFC placeholder.
    pub(super) fn mount_steps(&self, decks: Vec<CodeHeader>, resolve: &dyn Fn(&str) -> Option<crate::assets::Image>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let width = (self.width() - self.left_margin() - self.right_margin()).max(1);
        for deck in decks {
            let mut start = buffer.iter_at_offset(deck.offset);
            if start.char() != '\u{fffc}' || start.child_anchor().is_some() {
                continue;
            }
            let Some(widget) = crate::step_cards::widget(&deck.source, resolve) else { continue };
            let tags = start.tags();
            let mut end = start;
            end.forward_char();
            buffer.delete(&mut start, &mut end);
            let anchor = buffer.create_child_anchor(&mut start);
            let placed = buffer.iter_at_offset(deck.offset);
            for tag in &tags {
                buffer.apply_tag(tag, &placed, &start);
            }
            crate::step_cards::resize(&widget, width);
            self.add_child_at_anchor(&widget, &anchor);
            self.imp().steps.borrow_mut().push(widget);
        }
    }

    /// Mount each code block's disclosure summary and copy button
    /// (`MarkdownPreview.tsx` `code-container`); long blocks start folded.
    pub(super) fn mount_code(&self, headers: Vec<CodeHeader>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let table = buffer.tag_table();
        let collapsed = table.lookup("code-collapsed").unwrap_or_else(|| {
            let tag = gtk::TextTag::builder().name("code-collapsed").invisible(true).build();
            table.add(&tag);
            tag
        });
        let width = (self.width() - self.left_margin() - self.right_margin() - 16).max(1);
        for header in headers {
            let mut start = buffer.iter_at_offset(header.offset);
            if start.char() != '\u{fffc}' || start.child_anchor().is_some() {
                continue;
            }
            let tags = start.tags();
            let mut end = start;
            end.forward_char();
            buffer.delete(&mut start, &mut end);
            let anchor = buffer.create_child_anchor(&mut start);
            let placed = buffer.iter_at_offset(header.offset);
            for tag in &tags {
                buffer.apply_tag(tag, &placed, &start);
            }
            // While folded, the header line carries the box's bottom padding.
            let mut last = buffer.iter_at_offset(header.end - 1);
            last.set_line_offset(0);
            let below = last
                .tags()
                .iter()
                .filter(|tag| tag.is_pixels_below_lines_set())
                .map(|tag| tag.pixels_below_lines())
                .max()
                .unwrap_or(0);
            // `pre`'s 16 px padding goes with the folded body.
            let below = (below - 16).max(0);
            let folded_below = format!("code-folded-below-{below}");
            let folded_below = table.lookup(&folded_below).unwrap_or_else(|| {
                let tag = gtk::TextTag::builder()
                    .name(folded_below.as_str())
                    .pixels_below_lines(below)
                    .build();
                table.add(&tag);
                tag
            });
            let body_start = buffer.create_mark(None, &buffer.iter_at_offset(header.offset + 2), true);
            let body_end = buffer.create_mark(None, &buffer.iter_at_offset(header.end), false);
            let header_line = buffer.create_mark(None, &buffer.iter_at_offset(header.offset), true);
            let lines = header.source.split('\n').count();
            let widget = code_header(&header.language, lines, &header.source);
            let chevron = widget.first_child().and_then(|summary| summary.first_child()).and_then(|row| row.first_child());
            let set_open = {
                let buffer = buffer.clone();
                let collapsed = collapsed.clone();
                let summary = widget.first_child();
                move |open: bool| {
                    let start = buffer.iter_at_mark(&body_start);
                    let end = buffer.iter_at_mark(&body_end);
                    let mut header_start = buffer.iter_at_mark(&header_line);
                    header_start.set_line_offset(0);
                    let mut header_end = header_start;
                    header_end.forward_line();
                    if open {
                        buffer.remove_tag(&collapsed, &start, &end);
                        buffer.remove_tag(&folded_below, &header_start, &header_end);
                    } else {
                        buffer.apply_tag(&collapsed, &start, &end);
                        buffer.apply_tag(&folded_below, &header_start, &header_end);
                    }
                    if let Some(summary) = &summary {
                        summary.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
                        if open {
                            summary.add_css_class("open");
                        } else {
                            summary.remove_css_class("open");
                        }
                    }
                    // `.open` on the summary turns the caret via CSS.
                    let _ = &chevron;
                }
            };
            let open = std::rc::Rc::new(std::cell::Cell::new(lines <= 12));
            set_open(open.get());
            if let Some(summary) = widget.first_child().and_downcast::<gtk::Button>() {
                let view = self.downgrade();
                summary.connect_clicked(move |_| {
                    open.set(!open.get());
                    set_open(open.get());
                    if let Some(view) = view.upgrade() {
                        view.queue_draw();
                    }
                });
            }
            widget.set_size_request(width, -1);
            self.add_child_at_anchor(&widget, &anchor);
            self.imp().code.borrow_mut().push(widget);
        }
    }

    pub(super) fn resize_tables(&self, width: i32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if let Some(card) = self.imp().properties.borrow().as_ref() {
            card.set_size_request(width.max(1), -1);
        }
        for header in self.imp().code.borrow().iter() {
            header.set_size_request((width - 16).max(1), -1);
        }
        for deck in self.imp().steps.borrow().iter() {
            crate::step_cards::resize(deck, width);
        }
        for table in self.imp().tables.borrow().iter() {
            table.table.resize(width);
        }
        if let Some(projection) = self.imp().projection.borrow().upgrade() {
            projection.resize_tables(width);
        }
    }

    pub(super) fn jump(&self, target: &gtk::TextIter, alignment: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        if let Some(anchor) = buffer.mark("reader-jump") {
            buffer.move_mark(&anchor, target);
        } else {
            buffer.create_mark(Some("reader-jump"), target, true);
        }
        self.imp().jump_started.set(Some(Instant::now()));
        self.imp().jump_alignment.set(alignment);
        self.keep_jump_visible();
    }

    pub(super) fn keep_jump_visible(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self
            .imp()
            .jump_started
            .get()
            .is_some_and(|start| start.elapsed() < Duration::from_millis(800))
        {
            if let Some(anchor) = self.buffer().mark("reader-jump") {
                let alignment = self.imp().jump_alignment.get();
                if let Some(scroll) = self.vadjustment().filter(|_| self.is_editable()) {
                    // GtkTextView's mark scrolling can stop at estimated line heights
                    // while Live is adding or removing rendered content.
                    let iter = self.buffer().iter_at_mark(&anchor);
                    let viewport = self.visible_rect();
                    let line = self.iter_location(&iter);
                    let delta = f64::from(line.y() - viewport.y())
                        - f64::from((viewport.height() - line.height()).max(0)) * alignment;
                    scroll.set_value(scroll.value() + delta);
                } else {
                    self.scroll_to_mark(&anchor, 0.0, true, 0.0, alignment);
                }
            }
        }
    }

    pub(super) fn cancel_jump(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().jump_started.set(None);
    }

    pub(super) fn retain_formula_source(&self, position: gtk::TextIter, source: String) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let mark = self.buffer().create_mark(None, &position, false);
        self.imp().copied_math.borrow_mut().push((mark, source));
    }
}
