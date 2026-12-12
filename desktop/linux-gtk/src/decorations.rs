use gtk::{gdk, glib, graphene, gsk, prelude::*};
use crate::i18n::tr;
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
    /// Live's list bullet, drawn as Read's marker before the item text at
    /// the band's start, by nesting depth.
    Bullet(u8),
    /// Read's task checkbox over its transparent `☐`/`☑`: checked or not.
    Task(bool),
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

/// A display formula in Read. One that fits the column is a bare picture;
/// only one wider than the column gets a sideways scroller (a scroller,
/// its scrollbars and key handling cost ~100 KB each).
struct DisplayFormula {
    holder: gtk::Box,
    paintable: gdk::Paintable,
    scroller: Option<gtk::ScrolledWindow>,
    /// TeX, ink and reading scale, to break the formula onto lines.
    wrap: Option<(String, gdk::RGBA, f64)>,
}

impl DisplayFormula {
    /// Fit the formula to a column `column` wide (0: not known yet).
    fn fit(&mut self, view: &ReaderView, column: i32) {
        let wide = column > 0 && self.paintable.intrinsic_width() > column;
        if wide != self.scroller.is_some() || self.holder.first_child().is_none() {
            while let Some(child) = self.holder.first_child() {
                self.holder.remove(&child);
            }
            let picture = display_picture(&self.paintable);
            self.scroller = wide.then(|| view.display_scroller(&picture));
            if let (Some(scroller), Some((tex, color, scale))) = (&self.scroller, &self.wrap) {
                crate::math_wrap::attach(scroller, crate::math_wrap::Source::new(tex.clone(), *color, *scale, self.paintable.clone()));
            }
            match &self.scroller {
                Some(scroller) => self.holder.append(scroller),
                None => self.holder.append(&picture),
            }
        }
        if let Some(scroller) = &self.scroller {
            fit_display_formula(scroller, column);
        }
    }
}

fn display_picture(paintable: &gdk::Paintable) -> gtk::Picture {
    gtk::Picture::builder()
        .paintable(paintable)
        .can_shrink(false)
        .content_fit(gtk::ContentFit::Fill)
        .halign(gtk::Align::Center)
        .build()
}

struct MountedTable {
    anchor: gtk::TextChildAnchor,
    text: Rc<str>,
    table: crate::table::Table,
}

/// `.callout-title::before` icons from the shared reader.
/// Read's list marker (a bullet scaled 1.4 then an en space) placed so the
/// item text starts where it would in Read, on the text's baseline.
fn draw_bullet(view: &gtk::TextView, snapshot: &gtk::Snapshot, at: &gtk::TextIter, depth: u8) {
    use gtk::pango;
    let glyph = crate::reader_layout::bullet(depth);
    let marker = format!("{glyph}\u{2002}");
    let layout = view.create_pango_layout(Some(&marker));
    let attributes = pango::AttrList::new();
    let mut scale = pango::AttrFloat::new_scale(crate::reader_layout::BULLET_SCALE);
    scale.set_start_index(0);
    scale.set_end_index(glyph.len_utf8() as u32);
    attributes.insert(scale);
    if glyph != '•' {
        let mut weight = pango::AttrInt::new_weight(pango::Weight::Ultralight);
        weight.set_start_index(0);
        weight.set_end_index(glyph.len_utf8() as u32);
        attributes.insert(weight);
    }
    layout.set_attributes(Some(&attributes));
    let width = layout.pixel_size().0;
    let text = view.create_pango_layout(Some("x"));
    let location = view.iter_location(at);
    let em = crate::fonts::ReadingFont::get().map_or(crate::fonts::DEFAULT_SIZE, |font| font.size());
    let baseline = f64::from(location.y()) + f64::from(text.baseline()) / f64::from(pango::SCALE);
    let top = baseline - f64::from(layout.baseline()) / f64::from(pango::SCALE) + 0.06 * em;
    snapshot.save();
    // GTK misplaces an iter that follows invisible text (the hidden `- `),
    // so the text's start comes from the line's margins instead.
    let margins: i32 = at
        .tags()
        .iter()
        .filter(|tag| tag.property::<bool>("left-margin-set"))
        .map(gtk::TextTag::left_margin)
        .sum();
    let mut end = at.clone();
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let x = if starts_right_to_left(&at.visible_text(&end)) {
        // An RTL item starts at the right edge; its marker hangs after it.
        let right: i32 = at
            .tags()
            .iter()
            .filter(|tag| tag.property::<bool>("right-margin-set"))
            .map(gtk::TextTag::right_margin)
            .sum();
        view.width() - view.right_margin() - right
    } else {
        view.left_margin() + margins - width
    };
    snapshot.translate(&graphene::Point::new(x as f32, top as f32));
    snapshot.append_layout(&layout, &view.color());
    snapshot.restore();
}

/// A task's checkbox (`task_box`) over the transparent glyph at `at`, whose
/// advance is the box's side: an outline in the muted ink, or the accent
/// filled with an on-accent check mark.
fn draw_task(view: &gtk::TextView, snapshot: &gtk::Snapshot, at: &gtk::TextIter, checked: bool) {
    use gtk::pango;
    let glyph = view.iter_location(at);
    let size = f64::from(glyph.width());
    if size < 2.0 {
        return;
    }
    let em = size / crate::task_box::SIZE;
    // The baseline of the text after the box (the glyph's own run is
    // scaled), measured as `draw_bullet` does.
    let mut text_at = at.clone();
    text_at.forward_char();
    let line = view.iter_location(&text_at);
    let baseline = f64::from(view.create_pango_layout(Some("x")).baseline()) / f64::from(pango::SCALE);
    let task = crate::task_box::TaskBox::new(em, f64::from(glyph.x()), f64::from(line.y()) + baseline);
    // Whole pixels at 100 %, so the outline's edges stay crisp.
    let (x, y, side) = (task.x.round() as f32, task.y.round() as f32, task.size.round() as f32);
    let rect = graphene::Rect::new(x, y, side, side);
    let shape = gsk::RoundedRect::from_rect(rect, task.radius as f32);
    if checked {
        snapshot.push_rounded_clip(&shape);
        snapshot.append_color(&crate::appearance::Skin::role("primary"), &rect);
        snapshot.pop();
        let box_at = crate::task_box::TaskBox { x: f64::from(x), y: f64::from(y), size: f64::from(side), ..task };
        let [first, corner, last] = box_at.check();
        let path = gsk::PathBuilder::new();
        path.move_to(first.0 as f32, first.1 as f32);
        path.line_to(corner.0 as f32, corner.1 as f32);
        path.line_to(last.0 as f32, last.1 as f32);
        let stroke = gsk::Stroke::new(box_at.check_stroke as f32);
        stroke.set_line_cap(gsk::LineCap::Round);
        stroke.set_line_join(gsk::LineJoin::Round);
        snapshot.append_stroke(&path.to_path(), &stroke, &crate::appearance::Skin::role("on-primary"));
    } else {
        let border = task.border as f32;
        snapshot.append_border(&shape, &[border; 4], &[crate::appearance::Skin::role("muted"); 4]);
    }
}

/// Whether text's first strong character is right-to-left (Hebrew, Arabic,
/// Syriac, Thaana, N'Ko and their presentation forms), as Pango decides a
/// paragraph's base direction.
pub(super) fn starts_right_to_left(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| {
            matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
        })
}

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

/// A note picture Find can match by its title or diagram text.
/// A diagram or image Find can reach. Registered while its source still
/// waits to load (pictures load lazily near the viewport), so diagrams far
/// below are found too; `visual` arrives once it is painted.
pub(super) struct SearchablePicture {
    mark: RefCell<gtk::TextMark>,
    title: String,
    source: Option<crate::assets::Image>,
    /// Words that are not in an SVG (a Mermaid diagram's own text).
    raw: String,
    text: RefCell<Option<Rc<str>>>,
    visual: RefCell<Option<crate::formula_texture::FormulaTexture>>,
}

/// A jump holds its place this long while the page lays out…
const JUMP_HOLD: Duration = Duration::from_millis(800);
/// …and at most this long while formulas above it are typeset.
const JUMP_HOLD_LIMIT: Duration = Duration::from_millis(2500);

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct ReaderView {
        pub(super) bands: RefCell<[Vec<Band>; 2]>,
        pub(super) tables: RefCell<Vec<MountedTable>>,
        /// Pictures whose title and diagram text Find searches.
        pub(super) pictures: RefCell<Vec<super::SearchablePicture>>,
        /// Mark of the picture holding the active Find match.
        pub(super) found_picture: RefCell<Option<gtk::TextMark>>,
        pub(super) jump_started: std::cell::Cell<Option<Instant>>,
        pub(super) jump_alignment: std::cell::Cell<f64>,
        /// Pixels the viewport's top sits below the jump target, when the
        /// jump keeps a reading position rather than aligning a line.
        pub(super) jump_offset: std::cell::Cell<Option<i32>>,
        /// How long the jump holds, and whether a frame callback re-applies it.
        pub(super) jump_hold: std::cell::Cell<Duration>,
        pub(super) jump_ticking: std::cell::Cell<bool>,
        pub(super) copied_math: RefCell<Vec<(gtk::TextMark, String)>>,
        /// Each code block's span (header to end) and source, for copying.
        pub(super) folds: RefCell<std::collections::HashMap<usize, bool>>,
        pub(super) summaries: RefCell<Vec<glib::WeakRef<gtk::Button>>>,
        pub(super) code_sources: RefCell<Vec<(gtk::TextMark, gtk::TextMark, String)>>,
        pub(super) projection: RefCell<std::rc::Weak<crate::live_projection::Projection>>,
        pub(super) properties: RefCell<Option<gtk::Widget>>,
        pub(super) code: RefCell<Vec<gtk::Widget>>,
        pub(super) steps: RefCell<Vec<std::rc::Rc<crate::step_cards::Deck>>>,
        /// Display formulas, each in its own horizontal scroller.
        pub(super) display_math: RefCell<Vec<super::DisplayFormula>>,
        pub(super) column_width: std::cell::Cell<i32>,
        /// Zoomed out: how wide a wide block may show, past the column into
        /// the page's margins (0 at 100 % and above). See `set_wide_room`.
        pub(super) wide_room: std::cell::Cell<i32>,
        /// Called with the new reading-column width when it changes.
        pub(super) column_watchers: RefCell<Vec<Box<dyn Fn(i32)>>>,
        /// Split: the block being edited in the source (start, end marks).
        pub(super) active_block: RefCell<Option<(gtk::TextMark, gtk::TextMark)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ReaderView {
        const NAME: &'static str = "SuperMdReaderView";
        type Type = super::ReaderView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for ReaderView {
        fn constructed(&self) {
            self.parent_constructed();
            // GTK paints the selection over each line's paragraph spacing
            // too; `draw_selection` paints it hugging the line box instead.
            self.obj().add_css_class("reader-selection");
            let view = self.obj().downgrade();
            self.obj().connect_buffer_notify(move |_| {
                if let Some(view) = view.upgrade() {
                    view.watch_selection();
                }
            });
            self.obj().watch_selection();
        }
    }
    impl WidgetImpl for ReaderView {
        /// The reading margins are not a minimum: they are fitted to the
        /// pane (`chrome::set_reading_margins`) once it is resized. Counted
        /// in, a pane that narrows (Split as the sidebar opens) can't shrink
        /// the page, which stays laid out at the old width, clipped.
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (minimum, natural, baseline, natural_baseline) = self.parent_measure(orientation, for_size);
            if orientation != gtk::Orientation::Horizontal {
                return (minimum, natural, baseline, natural_baseline);
            }
            let view = self.obj();
            let margins = (view.left_margin() + view.right_margin() - 16).max(0);
            let minimum = (minimum - margins).max(0);
            (minimum, natural.max(minimum), baseline, natural_baseline)
        }
    }
    impl TextViewImpl for ReaderView {
        /// Page Up/Down are done here: GTK's own page step maps the caret
        /// through a line's cached layout after moving it, and the reader
        /// changes that line as the caret lands (Live reveals its source;
        /// pictures and formulas load), so GTK aborted with "Byte index …
        /// is off the end of the line".
        fn move_cursor(&self, step: gtk::MovementStep, count: i32, extend: bool) {
            if step != gtk::MovementStep::Pages || count == 0 {
                self.parent_move_cursor(step, count, extend);
                return;
            }
            self.obj().page(count, extend);
        }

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
            let pad = buffer.tag_table().lookup("code-pad");
            // Text without inline code's padding spaces.
            let plain = |from: &gtk::TextIter, to: &gtk::TextIter| -> String {
                let Some(pad) = pad.as_ref() else {
                    return buffer.text(from, to, true).to_string();
                };
                let mut out = String::new();
                let mut at = *from;
                while at.offset() < to.offset() {
                    if !at.has_tag(pad) {
                        out.push(at.char());
                    }
                    if !at.forward_char() {
                        break;
                    }
                }
                out
            };
            if selected.is_empty() {
                let mut probe = from;
                let padded = pad.as_ref().is_some_and(|pad| {
                    probe.has_tag(pad) || (probe.forward_to_tag_toggle(Some(pad)) && probe.offset() < end.offset())
                });
                if !padded {
                    self.parent_copy_clipboard();
                    return;
                }
                view.clipboard().set_text(&plain(&from, &end));
                return;
            }
            selected.sort_by_key(|(offset, _)| *offset);
            let mut text = String::new();
            let mut cursor = from;
            for (offset, latex) in selected {
                let formula = buffer.iter_at_offset(offset);
                text.push_str(&plain(&cursor, &formula));
                text.push_str(latex);
                cursor = buffer.iter_at_offset(offset + 1);
            }
            text.push_str(&plain(&cursor, &end));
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
            self.draw_active_block(&snapshot);
            self.draw_decorations(&snapshot);
            // Over the callout and code wells, under the text.
            self.draw_selection(&snapshot);
        }
    }

    impl ReaderView {
        fn draw_decorations(&self, snapshot: &gtk::Snapshot) {
            let bands = self.bands.borrow();
            if bands.iter().all(Vec::is_empty) {
                self.draw_code_pills(snapshot);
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
                        Kind::Bullet(depth) => {
                            // The caret's line shows its `-`, so no disc.
                            if source_line.as_ref().is_some_and(|tag| from.has_tag(tag)) {
                                continue;
                            }
                            draw_bullet(view.upcast_ref(), snapshot, &from, depth);
                        }
                        Kind::Task(checked) => draw_task(view.upcast_ref(), snapshot, &from, checked),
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
                                    // The middle of the rule's own text box: the line's
                                    // range also holds the gaps above and below, which
                                    // differ (a heading after a rule has a large one)
                                    // and pushed the line off centre.
                                    let own = view.iter_location(&from);
                                    let mut y = f64::from(if own.height() > 0 { own.y() + own.height() / 2 } else { top + height / 2 });
                                    // Read's rule (a hairline box between collapsed margins)
                                    // splits the space as Chromium's `hr` does: about 40/60
                                    // between the text above and a heading below.
                                    if own.height() < 8 {
                                        let em = crate::fonts::ReadingFont::get().map_or(crate::fonts::DEFAULT_SIZE, |font| font.size());
                                        y += 0.4 * em;
                                    }
                                    (y as f32, 1.1)
                                }
                                Kind::HeadingRule(offset) if offset >= 0.0 => {
                                    color = crate::appearance::Skin::role("outline");
                                    let (bottom, line_height) = view.line_yrange(&to);
                                    ((bottom + line_height) as f32 + offset, 1.0)
                                }
                                _ => {
                                    color.set_alpha(0.25);
                                    // Live's heading: 4 px under its line box, which has
                                    // no space below (the next line carries it, see
                                    // `live::sync_after`). A character's box is empty
                                    // here, so GTK can't measure the glyphs.
                                    let (top, line_height) = view.line_yrange(&to);
                                    ((top + line_height + 4) as f32, 1.0)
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
                                // Oversampled 2x at the zoomed device density, so zoom stays sharp.
                                let density = (crate::formula_texture::device_density() * 2.0).max(2.0);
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
            self.draw_code_pills(snapshot);
        }

        /// The selection, one rounded band per display line, as tall as the
        /// line's text (inline maths included) and not its spacing.
        pub(super) fn selection_bands(&self) -> Vec<graphene::Rect> {
            let mut bands = Vec::new();
            let view = self.obj();
            let buffer = view.buffer();
            let Some((start, end)) = buffer.selection_bounds() else { return bands };
            let viewport = view.visible_rect();
            let (top, _) = view.line_at_y(viewport.y());
            let (bottom, _) = view.line_at_y(viewport.y() + viewport.height());
            let mut at = if start.offset() > top.offset() { start } else { top };
            let mut last = bottom;
            last.forward_to_line_end();
            let end = if end.offset() < last.offset() { end } else { last };
            // Walk the characters: a band grows while they stay on one
            // display line (either direction, for right-to-left text) and a
            // new one starts where they wrap below it. Hidden characters (Live's markers)
            // have no width and are skipped: GTK's display-line steps
            // count them, which made one band span a wrapped paragraph.
            let mut band: Option<(i32, i32, i32, i32)> = None;
            let close = |band: (i32, i32, i32, i32), more: bool, bands: &mut Vec<graphene::Rect>| {
                let (x0, y0, x1, y1) = band;
                let x1 = x1 + if more { 4 } else { 0 };
                if x1 > x0 && y1 > y0 {
                    bands.push(graphene::Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32));
                }
            };
            let mut probe = at;
            let mut steps = 0;
            while probe.offset() < end.offset() && steps < 20_000 {
                steps += 1;
                let rect = view.iter_location(&probe);
                let newline = probe.ends_line();
                if !newline && rect.width() > 0 {
                    band = Some(match band {
                        Some((x0, y0, x1, y1)) if rect.y() < y1 && rect.y() + rect.height() > y0 => {
                            (x0.min(rect.x()), y0.min(rect.y()), x1.max(rect.x() + rect.width()), y1.max(rect.y() + rect.height()))
                        }
                        Some(done) => {
                            close(done, true, &mut bands);
                            (rect.x(), rect.y(), rect.x() + rect.width(), rect.y() + rect.height())
                        }
                        None => (rect.x(), rect.y(), rect.x() + rect.width(), rect.y() + rect.height()),
                    });
                }
                probe.forward_char();
            }
            if let Some(done) = band {
                close(done, false, &mut bands);
            }
            bands
        }

        fn draw_selection(&self, snapshot: &gtk::Snapshot) {
            let bands = self.selection_bands();
            if bands.is_empty() {
                return;
            }
            let color = crate::appearance::Skin::selection();
            for rect in bands {
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, 4.0));
                snapshot.append_color(&color, &rect);
                snapshot.pop();
            }
        }

        /// Split's active block (Obsidian-like): a soft accent wash behind
        /// the block the source caret is in, with a slim bar at its left.
        fn draw_active_block(&self, snapshot: &gtk::Snapshot) {
            let Some((start, end)) = self.active_block.borrow().clone() else { return };
            if start.is_deleted() || end.is_deleted() {
                return;
            }
            let view = self.obj();
            let buffer = view.buffer();
            if start.buffer().as_ref() != Some(&buffer) {
                return;
            }
            let from = buffer.iter_at_mark(&start);
            let mut to = buffer.iter_at_mark(&end);
            if to.offset() > from.offset() {
                to.backward_char();
            }
            let (top, _) = view.line_yrange(&from);
            let (last, last_height) = view.line_yrange(&to);
            let viewport = view.visible_rect();
            let bottom = last + last_height;
            if bottom < viewport.y() || top > viewport.y() + viewport.height() {
                return;
            }
            let x = (view.left_margin() - 14) as f32;
            let width = (view.width() - view.left_margin() - view.right_margin() + 28).max(1) as f32;
            let area = graphene::Rect::new(x, top as f32 - 4.0, width, (bottom - top) as f32 + 8.0);
            let mut accent = crate::appearance::Skin::role("primary");
            let mut wash = accent;
            wash.set_alpha(0.07);
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, 10.0));
            snapshot.append_color(&wash, &area);
            accent.set_alpha(0.75);
            snapshot.append_color(&accent, &graphene::Rect::new(x, area.y(), 3.0, area.height()));
            snapshot.pop();
        }

        /// `.markdown-body :not(pre) > code`: a rounded 5 px well with a
        /// 1 px border behind inline code, padded by its no-break spaces.
        fn draw_code_pills(&self, snapshot: &gtk::Snapshot) {
            let view = self.obj();
            let buffer = view.buffer();
            let Some(tag) = buffer.tag_table().lookup("inline-code") else {
                return;
            };
            let viewport = view.visible_rect();
            let mut iter = view.line_at_y(viewport.y()).0;
            let mut stop = view.line_at_y(viewport.y() + viewport.height()).0;
            stop.forward_to_line_end();
            let font = crate::fonts::ReadingFont::get().map_or(crate::fonts::DEFAULT_SIZE, |font| font.size());
            let pill = (1.5 * font) as f32;
            let fill = crate::reader_layout::code_background();
            let mut edge = crate::appearance::Skin::role("outline");
            edge.set_alpha(0.6);
            loop {
                if !iter.has_tag(&tag) && !iter.forward_to_tag_toggle(Some(&tag)) {
                    break;
                }
                if iter.offset() > stop.offset() {
                    break;
                }
                let mut end = iter;
                end.forward_to_tag_toggle(Some(&tag));
                if end.offset() <= iter.offset() {
                    break;
                }
                let mut segment = iter;
                while segment.offset() < end.offset() {
                    let mut line_end = segment;
                    if !view.forward_display_line_end(&mut line_end) || line_end.offset() > end.offset() {
                        line_end = end;
                    }
                    if line_end.offset() <= segment.offset() {
                        break;
                    }
                    let first = view.iter_location(&segment);
                    let mut before = line_end;
                    before.backward_char();
                    let last = view.iter_location(&before);
                    let left = first.x() as f32;
                    let right = (last.x() + last.width()) as f32;
                    if right > left {
                        let top = first.y() as f32 + (first.height() as f32 - pill) / 2.0 + 0.04 * font as f32;
                        let area = graphene::Rect::new(left, top, right - left, pill);
                        let shape = gsk::RoundedRect::from_rect(area, 5.0);
                        snapshot.push_rounded_clip(&shape);
                        snapshot.append_color(&fill, &area);
                        snapshot.pop();
                        snapshot.append_border(&shape, &[1.0; 4], &[edge; 4]);
                    }
                    // A wrapped display line ends where the next one starts.
                    segment = line_end;
                }
                iter = end;
                if iter.offset() >= stop.offset() {
                    break;
                }
            }
        }
    }
}

/// A code block's summary line, mounted at its U+FFFC placeholder.
pub(super) struct CodeHeader {
    pub number: usize,
    pub offset: i32,
    pub end: i32,
    pub language: String,
    pub source: String,
    /// A Python cell's output slot (a U+FFFC line inside the code box).
    pub output: Option<i32>,
}

fn code_header(language: &str, lines: usize, source: &str, cell: Option<(gtk::Box, Option<std::path::PathBuf>)>) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    // The disclosure caret sits in a small tonal circle, as M3 list items do.
    let chevron = gtk::Image::from_icon_name("smd-caret-down-symbolic");
    chevron.add_css_class("code-chevron");
    let well = gtk::Box::builder()
        .css_classes(["code-chevron-well"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    chevron.set_halign(gtk::Align::Center);
    chevron.set_valign(gtk::Align::Center);
    well.append(&chevron);
    row.append(&well);
    // Reze's own fences show by their Reze names (`smd-tree` → `reze-tree`).
    let name = if language.is_empty() {
        tr("code").to_owned()
    } else {
        let name = language.to_lowercase();
        name.strip_prefix("smd-").map_or(name.clone(), |rest| format!("reze-{rest}"))
    };
    row.append(&gtk::Label::builder().label(name).valign(gtk::Align::Center).css_classes(["code-language"]).build());
    let count = if lines == 1 { tr("1 line").to_owned() } else { trf!("{count} lines", count = lines) };
    row.append(&gtk::Label::builder().label(count.as_str()).valign(gtk::Align::Center).css_classes(["code-lines"]).build());
    // The whole row is the collapse target; its content starts at the
    // left, the caret leading the language chip.
    row.set_halign(gtk::Align::Start);
    let summary = gtk::Button::builder()
        .child(&row)
        .hexpand(true)
        .css_classes(["code-summary"])
        .build();
    summary.set_cursor_from_name(Some("pointer"));
    summary.update_property(&[gtk::accessible::Property::Label(&trf!(
        "{language} code, {lines}",
        language = if language.is_empty() { tr("Untitled") } else { language },
        lines = count
    ))]);
    // Copy: an icon button that turns into a check for a moment.
    let icon = gtk::Image::from_icon_name("smd-copy-symbolic");
    let copy = gtk::Button::builder()
        .child(&icon)
        .valign(gtk::Align::Center)
        .css_classes(["code-copy-icon"])
        .build();
    copy.set_cursor_from_name(Some("pointer"));
    copy.update_property(&[gtk::accessible::Property::Label(tr("Copy code"))]);
    crate::glass::tip(&copy, tr("Copy code"));
    let copied = source.to_owned();
    let reset: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&copied);
        icon.set_icon_name(Some("smd-check-symbolic"));
        button.add_css_class("copied");
        crate::glass::tip(button, tr("Copied"));
        if let Some(previous) = reset.borrow_mut().take() {
            previous.remove();
        }
        let weak = button.downgrade();
        let image = icon.downgrade();
        let slot = reset.clone();
        *reset.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(1600), move || {
            slot.borrow_mut().take();
            if let (Some(button), Some(image)) = (weak.upgrade(), image.upgrade()) {
                image.set_icon_name(Some("smd-copy-symbolic"));
                button.remove_css_class("copied");
                crate::glass::tip(&button, tr("Copy code"));
            }
        }));
    });
    let header = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["code-header"])
        .build();
    header.append(&summary);
    if let Some((area, folder)) = cell {
        header.append(&run_button(source, area, folder));
    }
    header.append(&copy);
    header.upcast()
}

/// The Python cell's Run button: a play icon beside Copy, a stop icon
/// while the cell runs.
fn run_button(source: &str, area: gtk::Box, folder: Option<std::path::PathBuf>) -> gtk::Button {
    let icon = gtk::Image::from_icon_name("smd-play-symbolic");
    let run = gtk::Button::builder()
        .child(&icon)
        .valign(gtk::Align::Center)
        .css_classes(["code-copy-icon", "code-run"])
        .build();
    run.set_cursor_from_name(Some("pointer"));
    run.update_property(&[gtk::accessible::Property::Label(tr("Run"))]);
    crate::glass::tip(&run, tr("Run this Python cell locally"));
    let source = source.to_owned();
    let running: Rc<RefCell<Option<crate::python_cell::Running>>> = Rc::default();
    let pending = running.clone();
    run.connect_unrealize(move |_| {
        if let Some(active) = pending.borrow().as_ref() { active.stop(); }
    });
    run.connect_clicked(move |button| {
        if let Some(active) = running.borrow().as_ref() {
            active.stop();
            return;
        }
        icon.set_icon_name(Some("smd-stop-symbolic"));
        button.update_property(&[gtk::accessible::Property::Label(tr("Stop"))]);
        crate::glass::tip(button, tr("Stop"));
        button.add_css_class("running");
        let weak = button.downgrade();
        let image = icon.downgrade();
        let output = area.downgrade();
        let slot = running.clone();
        let started = crate::python_cell::run(&source, folder.as_deref(), move |result| {
            slot.borrow_mut().take();
            if let (Some(button), Some(image)) = (weak.upgrade(), image.upgrade()) {
                image.set_icon_name(Some("smd-play-symbolic"));
                button.update_property(&[gtk::accessible::Property::Label(tr("Run"))]);
                crate::glass::tip(&button, tr("Run this Python cell locally"));
                button.remove_css_class("running");
            }
            if let Some(area) = output.upgrade() {
                let width = area.width().max(area.width_request());
                crate::python_cell::show(&area, result, width);
            }
        });
        *running.borrow_mut() = started;
    });
    run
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
        self.imp().display_math.borrow_mut().clear();
        self.imp().copied_math.borrow_mut().clear();
        self.imp().code_sources.borrow_mut().clear();
        self.imp().summaries.borrow_mut().clear();
        // Drop the edited block's marks while their buffer is still alive.
        self.set_active_block(None);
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
        self.add_child_at_anchor(&table.frame, anchor);
        self.imp().tables.borrow_mut().push(MountedTable { anchor: anchor.clone(), text, table });
    }

    /// Let Find search a picture's title and (for SVG diagrams) its text.
    pub(super) fn register_pending_picture(
        &self,
        mark: &gtk::TextMark,
        title: &str,
        source: Option<crate::assets::Image>,
        raw: String,
    ) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let mut pictures = self.imp().pictures.borrow_mut();
        pictures.retain(|picture| {
            let mark = picture.mark.borrow();
            !mark.is_deleted() && mark.buffer().as_ref() == Some(&buffer)
        });
        pictures.push(SearchablePicture {
            mark: RefCell::new(mark.clone()),
            title: title.to_owned(),
            source,
            raw,
            text: RefCell::new(None),
            visual: RefCell::new(None),
        });
    }

    /// The picture registered at `pending` is painted at `position`.
    pub(super) fn attach_picture(
        &self,
        pending: &gtk::TextMark,
        position: &gtk::TextMark,
        visual: &crate::formula_texture::FormulaTexture,
    ) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let pictures = imp.pictures.borrow();
        let Some(picture) = pictures.iter().find(|picture| &*picture.mark.borrow() == pending) else {
            return;
        };
        picture.mark.replace(position.clone());
        picture.visual.replace(Some(visual.clone()));
        let mut found = imp.found_picture.borrow_mut();
        if found.as_ref() == Some(pending) {
            *found = Some(position.clone());
            visual.set_found(true);
        }
    }

    /// (offset, searchable text) of every picture, in document order.
    pub(super) fn searchable_pictures(&self) -> Vec<(i32, Rc<str>)> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let pictures = self.imp().pictures.borrow();
        let mut found: Vec<_> = pictures
            .iter()
            .filter(|picture| {
                let mark = picture.mark.borrow();
                !mark.is_deleted() && mark.buffer().as_ref() == Some(&buffer)
            })
            .map(|picture| {
                let text = picture
                    .text
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        let inner = picture.source.as_ref().map(|source| source.search_text()).unwrap_or_default();
                        let parts: Vec<&str> = [picture.title.as_str(), picture.raw.as_str(), inner.as_str()]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect();
                        Rc::from(parts.join("\n"))
                    })
                    .clone();
                (buffer.iter_at_mark(&*picture.mark.borrow()).offset(), text)
            })
            .collect();
        found.sort_unstable_by_key(|(offset, _)| *offset);
        found
    }

    /// Outline the picture at `anchor` as the active Find match; `None`
    /// clears every outline. A picture not painted yet gets its outline
    /// when it loads.
    pub(super) fn highlight_picture_match(&self, anchor: Option<i32>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let buffer = self.buffer();
        let mut found = None;
        for picture in imp.pictures.borrow().iter() {
            let mark = picture.mark.borrow();
            let here = !mark.is_deleted()
                && mark.buffer().as_ref() == Some(&buffer)
                && Some(buffer.iter_at_mark(&*mark).offset()) == anchor;
            if here {
                found = Some(mark.clone());
            }
            if let Some(visual) = picture.visual.borrow().as_ref() {
                visual.set_found(here);
            }
        }
        imp.found_picture.replace(found);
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

    /// Mark the Find match inside the table at `anchor` (character `at` of
    /// its search text); `None` clears every table's mark.
    pub(super) fn highlight_table_match(&self, found: Option<(i32, usize)>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        for table in self.imp().tables.borrow().iter().filter(|table| !table.anchor.is_deleted()) {
            let offset = buffer.iter_at_child_anchor(&table.anchor).offset();
            let at = found.filter(|(anchor, _)| *anchor == offset).map(|(_, at)| at);
            table.table.highlight(at);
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

    /// Mount each `smd-steps` deck at its U+FFFC placeholder; the decks
    /// mounted (also kept by the view, for resizing).
    pub(super) fn mount_steps(
        &self,
        decks: Vec<CodeHeader>,
        context: &crate::step_cards::Context,
    ) -> Vec<std::rc::Rc<crate::step_cards::Deck>> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let width = (self.width() - self.left_margin() - self.right_margin()).max(1);
        let mut mounted = Vec::new();
        for deck in decks {
            let mut start = buffer.iter_at_offset(deck.offset);
            if start.char() != '\u{fffc}' || start.child_anchor().is_some() {
                continue;
            }
            let Some(widget) = crate::step_cards::Deck::new(&deck.source, context) else { continue };
            let tags = start.tags();
            let mut end = start;
            end.forward_char();
            buffer.delete(&mut start, &mut end);
            let anchor = buffer.create_child_anchor(&mut start);
            let placed = buffer.iter_at_offset(deck.offset);
            for tag in &tags {
                buffer.apply_tag(tag, &placed, &start);
            }
            widget.resize(width);
            self.add_child_at_anchor(&widget.widget(), &anchor);
            self.imp().steps.borrow_mut().push(widget.clone());
            mounted.push(widget);
        }
        mounted
    }

    /// Mount each code block's disclosure summary and copy button
    /// (`MarkdownPreview.tsx` `code-container`); long blocks start folded.
    pub(super) fn mount_code(&self, headers: Vec<CodeHeader>, folder: Option<std::path::PathBuf>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        crate::python_env::remember_folder(folder.as_deref());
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
            self.imp().code_sources.borrow_mut().push((header_line.clone(), body_end.clone(), header.source.clone()));
            let lines = header.source.split('\n').count();
            let cell = header.output.and_then(|at| {
                let mut start = buffer.iter_at_offset(at);
                if start.char() != '\u{fffc}' || start.child_anchor().is_some() {
                    return None;
                }
                let tags = start.tags();
                let mut end = start;
                end.forward_char();
                buffer.delete(&mut start, &mut end);
                let anchor = buffer.create_child_anchor(&mut start);
                let placed = buffer.iter_at_offset(at);
                for tag in &tags {
                    buffer.apply_tag(tag, &placed, &start);
                }
                let area = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(8)
                    .css_classes(["cell-output"])
                    .visible(false)
                    .build();
                area.set_size_request(width, -1);
                self.add_child_at_anchor(&area, &anchor);
                self.imp().code.borrow_mut().push(area.clone().upcast());
                Some((area, folder.clone()))
            });
            let widget = code_header(&header.language, lines, &header.source, cell);
            let chevron = widget.first_child().and_then(|summary| summary.first_child()).and_then(|row| row.first_child()).and_then(|well| well.first_child());
            // The header; the code itself is the page's text below it,
            // wrapped to the column (see the `code_block` tag).
            let block = gtk::Box::new(gtk::Orientation::Vertical, 0);
            block.add_css_class("code-block-widget");
            block.append(&widget);
            let number = header.number;
            let initial = self.imp().folds.borrow().get(&number).copied().unwrap_or(lines <= 12);
            let open = Rc::new(std::cell::Cell::new(initial));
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
                    buffer.remove_tag(&collapsed, &start, &end);
                    buffer.remove_tag(&folded_below, &header_start, &header_end);
                    if !open {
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
            let set_open = Rc::new(set_open);
            set_open(open.get());
            if let Some(summary) = widget.first_child().and_downcast::<gtk::Button>() {
                let view = self.downgrade();
                let open = open.clone();
                let set_open = set_open.clone();
                self.imp().summaries.borrow_mut().push(summary.downgrade());
                summary.connect_clicked(move |_| {
                    open.set(!open.get());
                    set_open(open.get());
                    if let Some(view) = view.upgrade() {
                        view.imp().folds.borrow_mut().insert(number, open.get());
                        view.queue_draw();
                    }
                });
            }
            block.set_size_request(width, -1);
            self.add_child_at_anchor(&block, &anchor);
            self.imp().code.borrow_mut().push(block.upcast());
        }
    }

    /// Scroll `count` pages (a page less a line of overlap) and keep the
    /// caret at the same height in the pane, all from fresh positions.
    pub(super) fn page(&self, count: i32, extend: bool) {
        let buffer = self.buffer();
        let Some(scroll) = self.vadjustment() else { return };
        let viewport = self.visible_rect();
        let caret = buffer.iter_at_mark(&buffer.get_insert());
        let place = self.iter_location(&caret);
        // Where the caret sits in the pane (its top if it is off screen).
        let offset = if place.y() >= viewport.y() && place.y() < viewport.y() + viewport.height() {
            place.y() - viewport.y()
        } else {
            0
        };
        let step = (scroll.page_size() * 0.9).max(1.0);
        let bottom = (scroll.upper() - scroll.page_size()).max(scroll.lower());
        let value = (scroll.value() + step * f64::from(count)).clamp(scroll.lower(), bottom);
        let moved = (value - scroll.value()).abs() > 0.5;
        let y = if moved {
            value as i32 + offset
        } else if count > 0 {
            scroll.upper() as i32
        } else {
            0
        };
        // The start of the display line there: `line_at_y` only walks line
        // heights, where `iter_at_location` maps through the line's cached
        // Pango layout, which GTK can hold stale for a Live line whose
        // source was just revealed or hidden (the same abort).
        let (mut target, _) = self.line_at_y(y);
        if !moved {
            target = if count > 0 { buffer.end_iter() } else { buffer.start_iter() };
        }
        if self.is_cursor_visible() || extend {
            if extend {
                buffer.move_mark(&buffer.get_insert(), &target);
            } else {
                buffer.place_cursor(&target);
            }
        }
        scroll.set_value(value);
    }

    /// Repaint the selection bands whenever the selection moves.
    fn watch_selection(&self) {
        let view = self.downgrade();
        self.buffer().connect_mark_set(move |_, _, mark| {
            if matches!(mark.name().as_deref(), Some("insert" | "selection_bound")) {
                if let Some(view) = view.upgrade() {
                    view.queue_draw();
                }
            }
        });
    }

    /// Mark `start..end` (reader offsets) as the block being edited in
    /// Split's source, or clear the mark.
    pub(super) fn set_active_block(&self, range: Option<(i32, i32)>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let current = self.imp().active_block.borrow().as_ref().filter(|(start, end)| !start.is_deleted() && !end.is_deleted() && start.buffer().as_ref() == Some(&buffer)).map(|(start, end)| (buffer.iter_at_mark(start).offset(), buffer.iter_at_mark(end).offset()));
        if current == range {
            return;
        }
        if let Some((start, end)) = self.imp().active_block.take() {
            if let Some(owner) = start.buffer() {
                owner.delete_mark(&start);
                owner.delete_mark(&end);
            }
        }
        if let Some((start, end)) = range {
            let start = buffer.create_mark(None, &buffer.iter_at_offset(start), true);
            let end = buffer.create_mark(None, &buffer.iter_at_offset(end), false);
            self.imp().active_block.replace(Some((start, end)));
        }
        self.queue_draw();
    }

    /// The reading column's width, once known (0 before).
    pub(super) fn column_width(&self) -> i32 {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().column_width.get()
    }

    /// Run `watcher` with the reading column's width whenever it changes
    /// (the window, the Split pane, the zoom or the reading width).
    pub(super) fn connect_column_changed(&self, watcher: impl Fn(i32) + 'static) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().column_watchers.borrow_mut().push(Box::new(watcher));
    }

    /// Zoomed out, a sideways-scrolled block keeps its size on screen and
    /// shows more of itself: it may spread to `room` (in page pixels),
    /// centred on the column, into the page's margins. Prose never moves.
    pub(super) fn set_wide_room(&self, room: i32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.imp().wide_room.replace(room) == room {
            return;
        }
        let column = self.imp().column_width.get();
        for formula in self.imp().display_math.borrow_mut().iter_mut() {
            formula.fit(self, column);
        }
        if let Some(projection) = self.imp().projection.borrow().upgrade() {
            projection.refit_math();
        }
    }

    pub(super) fn wide_room(&self) -> i32 {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().wide_room.get()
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
            deck.resize(width);
        }
        let changed = self.imp().column_width.replace(width) != width;
        if changed {
            for watcher in self.imp().column_watchers.borrow().iter() {
                watcher(width);
            }
        }
        for formula in self.imp().display_math.borrow_mut().iter_mut() {
            formula.fit(self, width);
        }
        for table in self.imp().tables.borrow().iter() {
            table.table.resize(width);
        }
        if let Some(projection) = self.imp().projection.borrow().upgrade() {
            projection.resize_tables(width);
        }
    }

    pub(super) fn reveal_code(&self, target: &gtk::TextIter) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let index = self.imp().code_sources.borrow().iter().position(|(start, end, _)| {
            buffer.iter_at_mark(start) <= *target && *target < buffer.iter_at_mark(end)
        });
        let button = index.and_then(|i| self.imp().summaries.borrow().get(i)?.upgrade());
        if let Some(button) = button.filter(|b| !b.has_css_class("open")) {
            button.emit_clicked();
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
        self.imp().jump_hold.set(JUMP_HOLD);
        self.imp().jump_alignment.set(alignment);
        self.imp().jump_offset.set(None);
        self.keep_jump_visible();
        // Re-apply every frame while the new layout settles (lines are
        // measured lazily, and a re-render starts with an empty scroll
        // range), so no frame shows another place.
        if !self.imp().jump_ticking.replace(true) {
            self.add_tick_callback(|view, _| {
                let view = view.downcast_ref::<ReaderView>().unwrap();
                if view.jump_active() {
                    view.keep_jump_visible();
                    glib::ControlFlow::Continue
                } else {
                    view.imp().jump_ticking.set(false);
                    glib::ControlFlow::Break
                }
            });
        }
    }

    /// A jump is holding a place on screen.
    pub(super) fn jump_held(&self) -> bool {
        self.jump_active()
    }

    /// The reader scrolled (or a new page was installed) since the last jump.
    pub(super) fn jump_cancelled(&self) -> bool {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().jump_started.get().is_none()
    }

    fn jump_active(&self) -> bool {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let hold = self.imp().jump_hold.get();
        self.imp().jump_started.get().is_some_and(|start| start.elapsed() < hold)
    }

    /// Hold an active jump while content above it is still arriving
    /// (formulas being typeset), so the place does not drift.
    pub(super) fn extend_jump(&self, by: Duration) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if let Some(start) = self.imp().jump_started.get().filter(|_| self.jump_active()) {
            let until = (start.elapsed() + by).min(JUMP_HOLD_LIMIT);
            self.imp().jump_hold.set(self.imp().jump_hold.get().max(until));
        }
    }

    /// Scroll so the viewport's top is `offset` pixels below `target`'s
    /// top: the reading position after the page is laid out again.
    pub(super) fn jump_keeping(&self, target: &gtk::TextIter, offset: i32) {
        self.jump(target, 0.0);
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().jump_offset.set(Some(offset));
        self.keep_jump_visible();
    }

    pub(super) fn keep_jump_visible(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.jump_active() {
            if let Some(anchor) = self.buffer().mark("reader-jump") {
                let alignment = self.imp().jump_alignment.get();
                let offset = self.imp().jump_offset.get();
                if let (Some(offset), Some(scroll)) = (offset, self.vadjustment()) {
                    let iter = self.buffer().iter_at_mark(&anchor);
                    let viewport = self.visible_rect();
                    let line = self.iter_location(&iter);
                    scroll.set_value(scroll.value() + f64::from(line.y() + offset - viewport.y()));
                } else if let Some(scroll) = self.vadjustment().filter(|_| self.is_editable()) {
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

    /// A display formula as the Qt reader's KaTeX block: centred, and wider
    /// than the column it scrolls sideways (auto-hiding scrollbar) instead
    /// of clipping. Returns the anchor's position.
    pub(super) fn mount_display_formula(
        &self,
        position: &mut gtk::TextIter,
        paintable: &gdk::Paintable,
        wrap: Option<(String, gdk::RGBA, f64)>,
    ) -> gtk::TextIter {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let anchor = buffer.create_child_anchor(position);
        let mut formula = DisplayFormula {
            holder: gtk::Box::new(gtk::Orientation::Vertical, 0),
            paintable: paintable.clone(),
            scroller: None,
            wrap,
        };
        formula.fit(self, self.imp().column_width.get());
        self.add_child_at_anchor(&formula.holder, &anchor);
        self.imp().display_math.borrow_mut().push(formula);
        buffer.iter_at_child_anchor(&anchor)
    }

    fn display_scroller(&self, picture: &gtk::Picture) -> gtk::ScrolledWindow {
        let scroller = gtk::ScrolledWindow::builder()
            .child(picture)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .overlay_scrolling(true)
            .css_classes(["display-math-scroll"])
            .build();
        crate::wide::make(&scroller);
        // A text-view child gets its minimum width, which for a scroller is
        // ~0: `fit_display_formula` sizes it to the formula, capped at the
        // reading column.
        scroller
    }

    #[cfg(test)]
    pub(super) fn imp_display_math(&self) -> Vec<gtk::ScrolledWindow> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().display_math.borrow().iter().filter_map(|formula| formula.scroller.clone()).collect()
    }

    /// The source of the code block at `iter`, header included.
    pub(super) fn code_source_at(&self, iter: &gtk::TextIter) -> Option<String> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let offset = iter.offset();
        self.imp().code_sources.borrow().iter().find_map(|(start, end, source)| {
            (buffer.iter_at_mark(start).offset() <= offset && offset <= buffer.iter_at_mark(end).offset())
                .then(|| source.clone())
        })
    }

    /// The formula at `iter` (or, for a display formula, on its line): its
    /// TeX without delimiters, and whether it is a display formula.
    pub(super) fn math_source_near(&self, iter: &gtk::TextIter) -> Option<(String, bool)> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let buffer = self.buffer();
        let math = self.imp().copied_math.borrow();
        let (offset, line) = (iter.offset(), iter.line());
        let found = math
            .iter()
            .map(|(mark, source)| (buffer.iter_at_mark(mark), source))
            .filter(|(at, _)| at.offset() == offset || at.offset() + 1 == offset || at.line() == line)
            .min_by_key(|(at, _)| (at.offset() - offset).abs())?;
        let display = found.1.trim_start().starts_with("$$") || found.1.trim_start().starts_with("\\[");
        // A neighbour on the same line counts only for a display formula.
        if !display && (found.0.offset() - offset).abs() > 1 {
            return None;
        }
        Some((strip_math_delimiters(found.1), display))
    }

    /// The display formula drawn under widget point (`x`, `y`).
    pub(super) fn formula_paintable_at(&self, x: f64, y: f64) -> Option<gdk::Paintable> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let mut node = self.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(widget) = node {
            if let Some(formula) = self.imp().display_math.borrow().iter().find(|formula| formula.holder.upcast_ref::<gtk::Widget>() == &widget) {
                return Some(formula.paintable.clone());
            }
            if widget == *self.upcast_ref::<gtk::Widget>() {
                return None;
            }
            node = widget.parent();
        }
        None
    }

    pub(super) fn retain_formula_source(&self, position: gtk::TextIter, source: String) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let mark = self.buffer().create_mark(None, &position, false);
        self.imp().copied_math.borrow_mut().push((mark, source));
    }
}

/// Width of a display-formula scroller: the formula's own width, or the
/// reading column when the formula is wider (it then scrolls sideways).
pub(super) fn fit_display_formula(scroller: &gtk::ScrolledWindow, column: i32) {
    if column > 0 {
        // The column a formula breaks to (see `math_wrap`).
        scroller.set_max_content_width(column);
    }
    let picture = crate::wide::content(scroller).and_then(|picture| picture.downcast::<gtk::Picture>().ok());
    // Too wide for the column: broken onto lines when it reads well.
    if let (Some(picture), Some(drawing)) = (&picture, crate::math_wrap::choose(scroller, column)) {
        if picture.paintable().as_ref() != Some(&drawing) {
            picture.set_paintable(Some(&drawing));
        }
    }
    let natural = picture
        .as_ref()
        .and_then(|picture| picture.paintable())
        .map_or(0, |paintable| paintable.intrinsic_width());
    // Zoomed out, the page's margins give it more room (`set_wide_room`).
    let room = scroller
        .ancestor(ReaderView::static_type())
        .and_downcast::<ReaderView>()
        .map_or(0, |view| view.wide_room());
    let shown = column.max(room);
    let width = if column > 0 { natural.min(shown) } else { natural };
    // (Its scroll indicator brings its own room under it: `wide::Fade`.)
    scroller.set_size_request(width.max(1), -1);
    if column > 0 {
        scroller.set_max_content_width(shown);
    }
}

#[cfg(test)]
mod direction_tests {
    #[test]
    fn first_strong_character_sets_direction() {
        use super::starts_right_to_left as rtl;
        assert!(rtl("عنصر قائمة"));
        assert!(rtl("2026 זוהי פסקה"));
        assert!(rtl("یہ اردو"));
        assert!(!rtl("English then عربي"));
        assert!(!rtl("हिन्दी"));
        assert!(!rtl("日本語"));
        assert!(!rtl("123 ..."));
    }
}

#[cfg(test)]
mod wide_block_tests {
    use super::ReaderView;
    use gtk::{gdk, glib, prelude::*};

    fn settle(until: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !until() && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[gtk::test]
    fn a_display_formula_wider_than_the_column_scrolls_instead_of_clipping() {
        let view = ReaderView::new().downcast::<ReaderView>().unwrap();
        view.buffer().set_text("Before\n\nAfter\n");
        let window = gtk::Window::builder().default_width(420).default_height(300).build();
        window.set_child(Some(&gtk::ScrolledWindow::builder().child(&view).build()));
        window.present();
        view.resize_tables(320);
        // A 1200 px formula: never shrunk below its own width.
        let bytes = glib::Bytes::from_owned(vec![0u8; 1200 * 40 * 4]);
        let texture = gdk::MemoryTexture::new(1200, 40, gdk::MemoryFormat::R8g8b8a8, &bytes, 1200 * 4);
        let mut at = view.buffer().iter_at_line(1).unwrap();
        view.mount_display_formula(&mut at, texture.upcast_ref(), None);
        let scroller = view.imp_display_math().pop().expect("a scroller");
        settle(|| scroller.hadjustment().upper() >= 1200.0);
        assert!(scroller.width() <= 320, "capped at the column: {}", scroller.width());
        assert!(scroller.hadjustment().upper() >= 1200.0, "full width: {}", scroller.hadjustment().upper());
        assert!(scroller.has_css_class("wide-block"));
        // Its own End key reaches the formula's right edge.
        assert!(crate::wide::pan(&scroller, gdk::Key::End, gdk::ModifierType::empty()));
        let adjustment = scroller.hadjustment();
        assert_eq!(adjustment.value(), adjustment.upper() - adjustment.page_size());
        window.destroy();
    }

    /// Pictures follow the reading column (Split pane, window, zoom) from
    /// the column's own width, reported once per change.
    #[gtk::test]
    fn column_watchers_hear_each_new_column_width_once() {
        let view = ReaderView::new().downcast::<ReaderView>().unwrap();
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = heard.clone();
        view.connect_column_changed(move |width| log.borrow_mut().push(width));
        for width in [900, 900, 640, 640, 1200] {
            view.resize_tables(width);
        }
        assert_eq!(*heard.borrow(), vec![900, 640, 1200]);
        assert_eq!(view.column_width(), 1200);
    }

    /// Split marks the block being edited in the source; the mark follows
    /// the page's text, moves with the caret and clears outside Split.
    #[gtk::test]
    fn the_active_block_follows_the_caret_and_clears() {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let view = ReaderView::new().downcast::<ReaderView>().unwrap();
        view.buffer().set_text("First block\nSecond block\nThird");
        let range = |view: &ReaderView| {
            view.imp().active_block.borrow().as_ref().map(|(start, end)| {
                let buffer = view.buffer();
                (buffer.iter_at_mark(start).offset(), buffer.iter_at_mark(end).offset())
            })
        };
        view.set_active_block(Some((12, 25)));
        assert_eq!(range(&view), Some((12, 25)));
        // Text typed before the block carries it along.
        view.buffer().insert(&mut view.buffer().start_iter(), "ab");
        assert_eq!(range(&view), Some((14, 27)));
        view.set_active_block(Some((0, 13)));
        assert_eq!(range(&view), Some((0, 13)));
        view.set_active_block(None);
        assert_eq!(range(&view), None);
        // A rebuilt page (new buffer) drops the old block's marks.
        view.set_active_block(Some((0, 5)));
        view.install(&gtk::TextBuffer::new(None), Vec::new());
        assert_eq!(range(&view), None);
        view.set_active_block(Some((0, 0)));
        assert_eq!(range(&view), Some((0, 0)));
    }

    /// The selection hugs each line box: none of the paragraph spacing
    /// above or below the line, one band per display line.
    #[gtk::test]
    fn the_selection_band_hugs_the_line_box() {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let view = ReaderView::new().downcast::<ReaderView>().unwrap();
        view.set_pixels_above_lines(30);
        view.set_pixels_below_lines(30);
        view.set_wrap_mode(gtk::WrapMode::Word);
        view.buffer().set_text("First paragraph of text\nSecond paragraph of text");
        let window = gtk::Window::builder().default_width(600).default_height(400).child(&view).build();
        window.present();
        let context = glib::MainContext::default();
        for _ in 0..50 {
            while context.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let buffer = view.buffer();
        buffer.select_range(&buffer.iter_at_offset(6), &buffer.iter_at_offset(40));
        let bands = view.imp().selection_bands();
        assert_eq!(bands.len(), 2, "{bands:?}");
        for (band, line) in bands.iter().zip([0, 1]) {
            let (top, height) = view.line_yrange(&buffer.iter_at_line(line).unwrap());
            // The line's range holds 30 px above and below the text.
            assert!(band.y() as i32 >= top + 30 && (band.y() + band.height()) as i32 <= top + height - 30, "{band:?} in {top}+{height}");
            assert!(band.height() > 10.0);
        }
        window.destroy();
    }

    /// Live hides its markers: a wrapped paragraph with hidden text still
    /// gets one band per display line (GTK's display-line steps ran across
    /// the wrap, so one band covered the paragraph's bounding box).
    #[gtk::test]
    fn a_wrapped_line_with_hidden_markers_gets_a_band_per_display_line() {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let view = ReaderView::new().downcast::<ReaderView>().unwrap();
        view.set_wrap_mode(gtk::WrapMode::Word);
        let buffer = view.buffer();
        let words = "word ".repeat(60);
        buffer.set_text(&format!("A **bold** {words}\nNext line"));
        let hidden = buffer.create_tag(None, &[("invisible", &true)]).unwrap();
        buffer.apply_tag(&hidden, &buffer.iter_at_offset(2), &buffer.iter_at_offset(4));
        buffer.apply_tag(&hidden, &buffer.iter_at_offset(8), &buffer.iter_at_offset(10));
        let window = gtk::Window::builder().default_width(400).default_height(600).child(&view).build();
        window.present();
        let context = glib::MainContext::default();
        for _ in 0..50 {
            while context.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        buffer.select_range(&buffer.iter_at_offset(0), &buffer.end_iter());
        let bands = view.imp().selection_bands();
        assert!(bands.len() >= 3, "{bands:?}");
        for pair in bands.windows(2) {
            // Bands never overlap: each is one display line.
            assert!(pair[0].y() + pair[0].height() <= pair[1].y() + 0.5, "{bands:?}");
        }
        window.destroy();
    }
}

#[cfg(test)]
mod paging_tests {
    use super::ReaderView;
    use gtk::{gdk, glib, prelude::*};

    fn settle() {
        let context = glib::MainContext::default();
        for _ in 0..20 {
            while context.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }

    /// Page Down through a long note, as Live sees it: hidden markers, inline
    /// pictures, and a caret line whose markers show as the caret lands
    /// (GTK aborted here with "Byte index … is off the end of the line").
    #[gtk::test]
    fn paging_through_a_long_live_note_reaches_both_ends() {
        let view = ReaderView::new().downcast::<ReaderView>().unwrap();
        view.set_editable(true);
        view.set_cursor_visible(true);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        let buffer = view.buffer();
        let hidden = buffer.create_tag(Some("hidden"), &[("invisible", &true)]).unwrap();
        let picture = gdk::MemoryTexture::new(
            40,
            18,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(vec![90u8; 40 * 18 * 4]),
            40 * 4,
        );
        for line in 0..600 {
            let mut end = buffer.end_iter();
            let start = end.offset();
            buffer.insert(&mut end, &format!("- **Point {line}:** the effective load is "));
            buffer.insert_paintable(&mut end, &picture);
            buffer.insert(&mut end, " or just ");
            buffer.insert_paintable(&mut end, &picture);
            buffer.insert(&mut end, " when it is unloaded, which wraps onto a second display line here.\n");
            buffer.apply_tag(&hidden, &buffer.iter_at_offset(start), &buffer.iter_at_offset(start + 4));
        }
        // Live shows the caret line's markers with a higher-priority tag
        // that overrides their invisibility (as `live::LiveEditor`).
        let reveal = buffer.create_tag(Some("reveal"), &[("invisible", &false)]).unwrap();
        reveal.set_priority(buffer.tag_table().size() - 1);
        buffer.connect_mark_set(move |buffer, at, mark| {
            if *mark != buffer.get_insert() {
                return;
            }
            buffer.remove_tag(&reveal, &buffer.start_iter(), &buffer.end_iter());
            let mut start = *at;
            start.set_line_offset(0);
            let mut end = start;
            end.forward_line();
            buffer.apply_tag(&reveal, &start, &end);
        });
        let pane = gtk::ScrolledWindow::builder().child(&view).build();
        let window = gtk::Window::builder().default_width(700).default_height(500).child(&pane).build();
        window.present();
        settle();
        let scroll = view.vadjustment().unwrap();
        for _ in 0..2000 {
            let before = (buffer.iter_at_mark(&buffer.get_insert()).offset(), scroll.value());
            view.emit_move_cursor(gtk::MovementStep::Pages, 1, false);
            settle();
            if (buffer.iter_at_mark(&buffer.get_insert()).offset(), scroll.value()) == before {
                break;
            }
        }
        assert_eq!(buffer.iter_at_mark(&buffer.get_insert()).offset(), buffer.end_iter().offset());
        assert!(scroll.value() + scroll.page_size() >= scroll.upper() - 1.0);
        for _ in 0..2000 {
            let before = (buffer.iter_at_mark(&buffer.get_insert()).offset(), scroll.value());
            view.emit_move_cursor(gtk::MovementStep::Pages, -1, true);
            settle();
            if (buffer.iter_at_mark(&buffer.get_insert()).offset(), scroll.value()) == before {
                break;
            }
        }
        assert_eq!(buffer.iter_at_mark(&buffer.get_insert()).offset(), 0);
        // Shift+Page Up kept the selection's other end.
        assert_eq!(buffer.selection_bounds().map(|(_, end)| end.offset()), Some(buffer.end_iter().offset()));
        window.destroy();
    }
}

/// A formula's TeX without `$…$`, `$$…$$`, `\(…\)` or `\[…\]`.
pub(super) fn strip_math_delimiters(source: &str) -> String {
    let text = source.trim();
    for (open, close) in [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")] {
        if let Some(inner) = text.strip_prefix(open).and_then(|rest| rest.strip_suffix(close)) {
            return inner.trim().to_owned();
        }
    }
    text.to_owned()
}

#[cfg(test)]
mod code_fold_tests {
    use super::*;
    use gtk::subclass::prelude::ObjectSubclassIsExt;

    #[gtk::test]
    fn fold_choice_survives_a_fresh_reader_buffer() {
        let view = ReaderView::new();
        let reader = view.downcast_ref::<ReaderView>().unwrap();
        let note = format!("```rust\n{}```\n", "let n = 3;\n".repeat(16));
        let blocks = smd_document::rich_presentation_html(&note);
        let mount = || {
            let (buffer, _, decorations, _, headers, _) = crate::preview_buffer(&blocks, 18.0, false, false);
            reader.install(&buffer, decorations);
            reader.mount_code(headers, None);
            let widget = reader.imp().code.borrow()[0].clone();
            widget.first_child().unwrap().first_child().and_downcast::<gtk::Button>().unwrap()
        };
        let first = mount();
        assert!(!first.has_css_class("open"));
        first.emit_clicked();
        assert!(first.has_css_class("open"));
        let second = mount();
        assert!(second.has_css_class("open"));
        second.emit_clicked();
        reader.reveal_code(&reader.buffer().iter_at_offset(2));
        assert!(second.has_css_class("open"));
    }
}
