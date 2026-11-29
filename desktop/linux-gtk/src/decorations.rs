use gtk::{gdk, glib, graphene, gsk, prelude::*};

pub(super) enum Kind {
    Rule,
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
    let rgb = match kind {
        "tip" | "hint" | "success" | "check" => (0.47, 0.78, 0.63),
        "warning" | "caution" => (0.91, 0.66, 0.33),
        "error" | "danger" | "failure" => (0.95, 0.52, 0.55),
        "example" | "abstract" | "summary" => (0.78, 0.66, 0.93),
        _ => (0.95, 0.70, 0.43),
    };
    gdk::RGBA::new(rgb.0, rgb.1, rgb.2, 1.0)
}

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct ReaderView {
        pub(super) bands: RefCell<[Vec<Band>; 2]>,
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
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            self.parent_snapshot_layer(layer, snapshot.clone());
            if layer != gtk::TextViewLayer::BelowText {
                return;
            }
            let view = self.obj();
            let viewport = view.visible_rect();
            let buffer = view.buffer();
            let bands = self.bands.borrow();
            let width = (view.width() - view.left_margin() - view.right_margin()).max(1) as f32;
            let x = view.left_margin() as f32;
            let first = view.line_at_y(viewport.y()).0.offset();
            let last = view.line_at_y(viewport.y() + viewport.height()).0.offset();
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
                        Kind::Rule => snapshot.append_color(
                            &gdk::RGBA::new(0.61, 0.52, 0.43, 0.44),
                            &graphene::Rect::new(x, (top + height / 2) as f32, width, 1.0),
                        ),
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

    pub(super) fn install(&self, buffer: &gtk::TextBuffer, decorations: Vec<Decoration>) {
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
        self.imp().bands.replace(bands);
        self.set_buffer(Some(buffer));
    }
}
