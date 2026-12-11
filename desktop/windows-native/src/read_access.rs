//! The rendered note as UI Automation sees it: a document whose blocks are
//! headings (with their level) and text, plus the step-card and Python
//! cell buttons drawn in it. Positions come from the surface's own block
//! offsets, column and zoom, as its hit tests use them.

use super::*;
use crate::access::{self, Action, Element, Model, Rect, Role};
use crate::uia;
use std::time::Duration;

/// Parts of a block: the block itself, then the controls drawn on it.
const TEXT: u32 = 0;
const STEP_PREVIOUS: u32 = 1;
const STEP_NEXT: u32 = 2;
const STEP_PRESENT: u32 = 3;
const STEP_COUNT: u32 = 4;
const RUN: u32 = 5;

fn key(block: usize, part: u32) -> u32 {
    ((block as u32) << 4) | part
}

pub(super) unsafe fn attach(hwnd: HWND) {
    // The page repaints every frame while it glides; read it 4 times a second.
    uia::attach_throttled(hwnd, Duration::from_millis(250), |hwnd| describe(hwnd), |hwnd, key, action| act(hwnd, key, action));
}

unsafe fn describe(hwnd: HWND) -> Option<Model> {
    let surface = state(hwnd)?.try_borrow().ok()?;
    let tr = |text: &str| crate::i18n::tr(text).to_owned();
    let scale = surface.dpi / 96.0;
    let (left, width) = surface.column();
    let (x0, y0, zoom) = (surface.view_x_origin(), surface.view_y_origin(), surface.zoom);
    let view = surface.view_height();
    // A page rectangle (scroll already taken off) in client pixels, when
    // any of it is in view.
    let place = |x: f32, y: f32, w: f32, h: f32| -> Option<Rect> {
        if h <= 0.0 || y + h < 0.0 || y > view {
            return None;
        }
        let pixel = |value: f32| (value * scale).round() as i32;
        Some(Rect::new(
            pixel(x0 + x * zoom),
            pixel(y0 + y.max(0.0) * zoom),
            pixel(x0 + (x + w) * zoom),
            pixel(y0 + (y + h).min(view) * zoom),
        ))
    };
    let mut items = Vec::new();
    for (index, block) in surface.blocks.iter().enumerate() {
        let (Some(&top), Some(&height)) = (surface.offsets.get(index), surface.heights.get(index)) else {
            break;
        };
        if height <= 0.0 {
            continue;
        }
        let top = top - surface.scroll;
        if let Some(mut element) = access::block_element(key(index, TEXT), block) {
            if let Some(rect) = place(left, top, width, height) {
                element = element.at(rect);
            }
            items.push(element);
        }
        let tile = surface.tiles.get(&index);
        if let Some(step) = surface.step_controls.get(&index) {
            let middle = left + width * 0.5;
            let center = top + tile.map_or(height, |tile| tile.body_bottom) * 0.5;
            let button = |part, name: &str, x: f32, enabled: bool| {
                let element = Element::new(key(index, part), Role::Button, tr(name)).enabled(enabled);
                match place(x - 25.0, center - 18.0, 50.0, 36.0) {
                    Some(rect) => element.at(rect),
                    None => element,
                }
            };
            items.push(button(STEP_PREVIOUS, "Previous step", middle - 72.0, step.current > 0));
            items.push(Element::new(
                key(index, STEP_COUNT),
                Role::Text,
                format!("{} {} / {}", tr("Step"), step.current + 1, step.count),
            ));
            items.push(button(STEP_NEXT, "Next step", middle + 72.0, step.current + 1 < step.count));
            items.push(button(STEP_PRESENT, "Present steps", left + width - 20.0, true));
        }
        if let Some(header) = tile.and_then(|tile| tile.code.as_ref()).filter(|header| header.runnable) {
            let em = header.em;
            let (w, _) = run_pill(em, em * 1.9);
            let right = left + width - em * 3.7;
            let mut run = Element::new(key(index, RUN), Role::Button, tr("Run Python cell"));
            if let Some(rect) = place(right - w - em * 0.4, top + header.top, w + em * 0.6, header.height) {
                run = run.at(rect);
            }
            items.push(run);
        }
    }
    Some(Model { root: Element::new(0, Role::Document, ""), items })
}

unsafe fn act(hwnd: HWND, key: Option<u32>, action: Action) {
    let Some(key) = key else {
        if action == Action::Focus {
            SetFocus(hwnd);
        }
        return;
    };
    if action != Action::Invoke {
        return;
    }
    let (index, part) = ((key >> 4) as usize, key & 0xf);
    let parent = GetParent(hwnd);
    if part == RUN {
        PostMessageW(parent, crate::platform::READER_RUN, index, 0);
        return;
    }
    let Some(source) = state(hwnd).and_then(|surface| surface.try_borrow().ok()?.step_controls.get(&index).map(|step| step.source)) else {
        return;
    };
    let step = match part {
        STEP_PREVIOUS => -1,
        STEP_NEXT => 1,
        STEP_PRESENT => 0,
        _ => return,
    };
    PostMessageW(parent, crate::platform::READER_STEP, source, step);
}
