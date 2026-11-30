use gtk::{gdk, glib, graphene, gsk, prelude::*};
use std::time::{Duration, Instant};

pub(super) const HEADINGS: [(f64, i32, f64, f64); 6] = [
    (1.88, 800, 17.0, 14.0),
    (1.41, 745, 32.0, 18.0),
    (1.14, 730, 28.0, 17.0),
    (1.01, 710, 21.0, 13.0),
    (0.98, 690, 17.0, 11.0),
    (0.96, 675, 15.0, 10.0),
];

pub(super) enum Kind {
    Rule,
    HeadingRule,
    Callout(gdk::RGBA),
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
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct ReaderView {
        pub(super) bands: RefCell<[Vec<Band>; 2]>,
        pub(super) tables: RefCell<Vec<crate::table::Table>>,
        pub(super) jump_started: std::cell::Cell<Option<Instant>>,
        pub(super) jump_alignment: std::cell::Cell<f64>,
        pub(super) copied_math: RefCell<Vec<(gtk::TextMark, String)>>,
        pub(super) projection: RefCell<std::rc::Weak<crate::live_projection::Projection>>,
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
                        Kind::Rule | Kind::HeadingRule => {
                            if matches!(band.kind, Kind::Rule)
                                && source_line.as_ref().is_some_and(|tag| from.has_tag(tag))
                            {
                                continue;
                            }
                            let mut color = view.color();
                            let (y, thickness) = if matches!(band.kind, Kind::Rule) {
                                color.set_alpha(0.72);
                                ((top + height / 2) as f32, 1.1)
                            } else {
                                color.set_alpha(0.25);
                                let (bottom, line_height) = view.line_yrange(&to);
                                let text = view.iter_location(&to);
                                (
                                    (text.y() + text.height() + 4).min(bottom + line_height - 1)
                                        as f32,
                                    1.0,
                                )
                            };
                            snapshot
                                .append_color(&color, &graphene::Rect::new(x, y, width, thickness));
                        }
                        Kind::Callout(accent) => {
                            let (bottom, last_height) = view.line_yrange(&to);
                            let top = (top + 2) as f32;
                            let height = ((bottom + last_height) as f32 - top - 4.0).max(1.0);
                            let area = graphene::Rect::new(x, top, width, height);
                            let shape = gsk::RoundedRect::from_rect(area, 15.0);
                            let mut fill = accent;
                            fill.set_alpha(0.073);
                            let mut edge = accent;
                            edge.set_alpha(0.42);
                            snapshot.push_rounded_clip(&shape);
                            snapshot.append_color(&fill, &area);
                            snapshot.append_color(
                                &accent,
                                &graphene::Rect::new(x, top + 9.0, 4.0, (height - 18.0).max(1.0)),
                            );
                            snapshot.pop();
                            snapshot.append_border(&shape, &[1.0; 4], &[edge; 4]);
                        }
                    }
                }
            }
        }
    }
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
        self.set_buffer(Some(buffer));
        self.imp().tables.borrow_mut().clear();
        self.imp().copied_math.borrow_mut().clear();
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
            let index = usize::from(matches!(item.kind, Kind::Callout(_)));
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
        let table = model.mount(self.upcast_ref(), font_size);
        table.resize(self.width() - self.left_margin() - self.right_margin());
        self.add_child_at_anchor(&table.widget, anchor);
        self.imp().tables.borrow_mut().push(table);
    }

    pub(super) fn resize_tables(&self, width: i32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        for table in self.imp().tables.borrow().iter() {
            table.resize(width);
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
