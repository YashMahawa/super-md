//! Split view: the reader follows the source as it scrolls, and the source
//! follows the reader while the pointer is over it. Positions map through
//! the rendered blocks' anchors (reader offset, source offset), linear
//! between the two blocks around the top of the leading pane, so a tall
//! picture or formula on one side never drags the other out of step. On by
//! default; Settings › Writing turns it off.
use crate::{DocumentWindow, Mode};
use gtk::{glib, prelude::*};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(super) struct State {
    /// Set while this module moves a pane, so that move is not echoed back.
    busy: Cell<bool>,
    /// The reader leads (the pointer is over it), else the source.
    reader_leads: Cell<bool>,
}

pub(super) fn attach(document: &Rc<DocumentWindow>) {
    if let Some(adjustment) = document.editor.vadjustment() {
        let weak = Rc::downgrade(document);
        adjustment.connect_value_changed(move |_| {
            if let Some(document) = weak.upgrade().filter(|document| !document.split_scroll.reader_leads.get()) {
                follow(&document, false);
            }
        });
    }
    let weak = Rc::downgrade(document);
    document.read_pane.vadjustment().connect_value_changed(move |_| {
        if let Some(document) = weak.upgrade().filter(|document| document.split_scroll.reader_leads.get()) {
            follow(&document, true);
        }
    });
    // Whichever side the pointer (or typing) is in leads.
    for (widget, reader) in [
        (document.source_column.clone().upcast::<gtk::Widget>(), false),
        (document.read_viewport.clone().upcast::<gtk::Widget>(), true),
    ] {
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(document);
        motion.connect_enter(move |_, _, _| {
            if let Some(document) = weak.upgrade() {
                document.split_scroll.reader_leads.set(reader);
            }
        });
        widget.add_controller(motion);
    }
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(document);
    keys.connect_key_pressed(move |_, _, _, _| {
        if let Some(document) = weak.upgrade() {
            document.split_scroll.reader_leads.set(false);
        }
        glib::Propagation::Proceed
    });
    document.editor.add_controller(keys);
}

/// Line the reader up with the source (after a render, which rebuilds it).
pub(super) fn align(document: &DocumentWindow) {
    if !document.split_scroll.reader_leads.get() {
        follow(document, false);
    }
}

fn follow(document: &DocumentWindow, from_reader: bool) {
    if document.mode.get() != Mode::Split || document.split_scroll.busy.get() || !crate::editing::split_scroll_sync() {
        return;
    }
    let anchors = document.anchors.borrow();
    if anchors.is_empty() {
        return;
    }
    let (lead, other) = if from_reader {
        (&document.preview, &document.editor)
    } else {
        (&document.editor, &document.preview)
    };
    let (Some(from), Some(to)) = (lead.vadjustment(), other.vadjustment()) else { return };
    let bottom = |adjustment: &gtk::Adjustment| (adjustment.upper() - adjustment.page_size()).max(0.0);
    let target = if from.value() <= 0.5 {
        0.0
    } else if from.value() >= bottom(&from) - 0.5 {
        bottom(&to)
    } else {
        let top = from.value();
        let (line, _) = lead.line_at_y(top as i32);
        let offset = line.offset();
        // Anchor positions as (reader offset, source offset).
        let key = |anchor: &(i32, i32)| if from_reader { anchor.0 } else { anchor.1 };
        let after = anchors.partition_point(|anchor| key(anchor) <= offset);
        let y = |view: &gtk::TextView, at: i32| f64::from(view.iter_location(&view.buffer().iter_at_offset(at)).y());
        let point = |anchor: &(i32, i32)| {
            let (lead_at, other_at) = if from_reader { (anchor.0, anchor.1) } else { (anchor.1, anchor.0) };
            (y(lead, lead_at), y(other, other_at))
        };
        let mut points = Vec::with_capacity(2);
        if after > 0 {
            points.push(point(&anchors[after - 1]));
        }
        if let Some(next) = anchors.get(after) {
            points.push(point(next));
        }
        smd_document::editing::interpolate(&points, top)
    };
    document.split_scroll.busy.set(true);
    to.set_value(target.clamp(0.0, bottom(&to)));
    document.split_scroll.busy.set(false);
}
