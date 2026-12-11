//! The rendered note as UI Automation and the keyboard see it: a document
//! whose blocks are headings (with their level), text and task checkboxes,
//! plus the controls drawn in it: links, `<details>` disclosures, foldable
//! callouts, code blocks' Copy and fold buttons, Python cells' Run and step
//! cards' buttons. Tab walks those controls in reading order with a focus
//! ring; Enter or Space acts as a click. Positions come from the surface's
//! own block offsets, column and zoom, as its hit tests use them.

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
const SUMMARY: u32 = 6;
const FOLD: u32 = 7;
const CODE_FOLD: u32 = 8;
const COPY: u32 = 9;
/// The block's links, in order, from here.
const LINK: u32 = 32;

fn key(block: usize, part: u32) -> u32 {
    ((block as u32) << 8) | part
}

/// What a control does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Act {
    Link(String),
    /// A `<details>` section by number, and whether it is open.
    Summary(usize, bool),
    /// A foldable callout's title row; whether it is folded.
    Fold(bool),
    CodeFold(bool),
    Copy,
    Run,
    /// A step card's previous (-1), next (1) or present (0).
    Step(isize),
}

/// A control drawn on a block: its part, boxes (page x, y from the block's
/// top, width, height), name and action.
pub(super) struct Control {
    pub part: u32,
    pub boxes: Vec<[f32; 4]>,
    pub name: String,
    pub act: Act,
    /// A step card's previous or next at either end is shown but disabled.
    pub enabled: bool,
}

impl Surface {
    /// Blocks that may hold controls, from the blocks alone (no layout).
    fn control_blocks(&self) -> Vec<usize> {
        (0..self.blocks.len())
            .filter(|index| self.heights.get(*index).is_some_and(|height| *height > 0.0))
            .filter(|index| {
                let block = &self.blocks[*index];
                block.kind == BlockKind::Code
                    || block.callout_fold.is_some() && block.callout_start.is_some()
                    || self.folding.summaries.get(*index).copied().flatten().is_some()
                    || self.step_controls.contains_key(index)
                    || block.runs.iter().any(|run| run.target.is_some() || run.link.is_some())
            })
            .collect()
    }

    /// The controls drawn on block `index`, in reading order; none until it
    /// is laid out.
    pub(super) unsafe fn controls(&self, index: usize) -> Vec<Control> {
        let tr = |text: &str| crate::i18n::tr(text).to_owned();
        let Some(tile) = self.tiles.get(&index) else { return Vec::new() };
        let Some(block) = self.blocks.get(index) else { return Vec::new() };
        let (left, width) = self.column();
        let mut out = Vec::new();
        let title = access::block_text(block);
        if let Some((number, open)) = self.folding.summaries.get(index).copied().flatten() {
            let top = tile.lines.first().map_or(0.0, |line| line.y);
            let bottom = tile.lines.iter().map(|line| line.y + line.height).fold(top, f32::max);
            out.push(Control { part: SUMMARY, boxes: vec![[left, top, width, bottom - top]], name: title.clone(), act: Act::Summary(number, open), enabled: true });
        }
        if let Some((top, height, folded)) = tile.fold {
            out.push(Control { part: FOLD, boxes: vec![[left, top, width, height]], name: title.clone(), act: Act::Fold(folded), enabled: true });
        }
        if let Some(header) = tile.code.as_ref() {
            let em = header.em;
            let copy = left + width - 12.0 - em * 1.05;
            let language = if block.language.is_empty() { tr("Code") } else { block.language.clone() };
            out.push(Control {
                part: CODE_FOLD,
                boxes: vec![[left, header.top, (copy - em * 1.3 - left).max(1.0), header.height]],
                name: language,
                act: Act::CodeFold(header.collapsed),
                enabled: true,
            });
            if header.runnable {
                let (w, _) = run_pill(em, em * 1.9);
                let right = left + width - em * 3.7;
                out.push(Control { part: RUN, boxes: vec![[right - w - em * 0.4, header.top, w + em * 0.6, header.height]], name: tr("Run Python cell"), act: Act::Run, enabled: true });
            }
            out.push(Control { part: COPY, boxes: vec![[copy - em * 1.3, header.top, em * 2.6, header.height]], name: tr("Copy code"), act: Act::Copy, enabled: true });
        }
        // Links: their boxes on each line, named by their text.
        let (_, overflow) = self.block_width(tile, left, width);
        let horizontal = self.horizontal.get(&self.group(index)).copied().unwrap_or(0.0).min(overflow);
        let top = self.offsets.get(index).copied().unwrap_or(0.0) - self.scroll;
        let mut ordinal = 0;
        for line in &tile.lines {
            for boxes in line.link_boxes() {
                let Some(first) = boxes.first() else { continue };
                let (x, y) = (left - horizontal + line.x + first[0] + first[2] * 0.5, top + line.y + first[1] + first[3] * 0.5);
                let Some(target) = self.link_at(x, y) else { continue };
                let name: String = block
                    .runs
                    .iter()
                    .filter(|run| run.target.as_deref() == Some(target.as_str()) || run.link.as_deref() == Some(target.as_str()))
                    .map(|run| run.text.as_str())
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let boxes = boxes.iter().map(|hit| [left - horizontal + line.x + hit[0], line.y + hit[1], hit[2], hit[3]]).collect();
                if ordinal < 200 {
                    out.push(Control { part: LINK + ordinal, boxes, name: if name.is_empty() { target.clone() } else { name }, act: Act::Link(target), enabled: true });
                }
                ordinal += 1;
            }
        }
        if let Some(step) = self.step_controls.get(&index) {
            let middle = left + width * 0.5;
            let center = tile.body_bottom * 0.5;
            let button = |part, name: &str, x: f32, step, enabled| Control {
                part,
                boxes: vec![[x - 25.0, center - 18.0, 50.0, 36.0]],
                name: tr(name),
                act: Act::Step(step),
                enabled,
            };
            out.push(button(STEP_PREVIOUS, "Previous step", middle - 72.0, -1, step.current > 0));
            out.push(button(STEP_NEXT, "Next step", middle + 72.0, 1, step.current + 1 < step.count));
            out.push(button(STEP_PRESENT, "Present steps", left + width - 20.0, 0, true));
        }
        out
    }

    /// Scroll so block `block` starts at the top, settling its estimates.
    pub(super) unsafe fn settle_on(&mut self, block: usize, offset: f32) {
        for _ in 0..8 {
            self.restore(Anchor { block, offset });
            let before = self.offsets.last().copied();
            self.prepare();
            if self.offsets.last().copied() == before {
                break;
            }
        }
        self.restore(Anchor { block, offset });
    }

    /// Tab: move the focus ring to the next (or previous) control, laying
    /// out and scrolling to blocks as needed. False past the last one: the
    /// focus leaves the page.
    pub(super) unsafe fn tab(&mut self, forward: bool) -> bool {
        let candidates = self.control_blocks();
        let view = self.view_height();
        // Without a focused control, start from the page in view.
        let (mut block, mut at) = match self.focus {
            Some((block, part)) if block < self.blocks.len() => (Some(block), Some(part)),
            _ => {
                let first = if forward { self.block_at(self.scroll) } else { self.block_at(self.scroll + view) };
                (Some(first), None)
            }
        };
        let mut tries = 0;
        while let Some(index) = block {
            tries += 1;
            if tries > candidates.len() + 2 {
                break;
            }
            if candidates.binary_search(&index).is_ok() {
                if !self.tiles.contains_key(&index) {
                    self.settle_on(index, 0.0);
                }
                let parts: Vec<u32> = self.controls(index).iter().filter(|control| control.enabled).map(|control| control.part).collect();
                // Coming from the page in view: begin inside this block.
                if let Some(part) = access::step_in_block(&parts, at, forward) {
                    self.focus = Some((index, part));
                    self.reveal_focus();
                    return true;
                }
            }
            at = None;
            block = access::next_block(&candidates, index, forward);
        }
        self.focus = None;
        false
    }

    /// Scroll the focused control into view.
    unsafe fn reveal_focus(&mut self) {
        let Some((index, part)) = self.focus else { return };
        let Some(control) = self.controls(index).into_iter().find(|control| control.part == part) else { return };
        let top = self.offsets[index] + control.boxes.iter().map(|b| b[1]).fold(f32::MAX, f32::min);
        let bottom = self.offsets[index] + control.boxes.iter().map(|b| b[1] + b[3]).fold(f32::MIN, f32::max);
        let view = self.view_height();
        let margin = 48.0_f32.min(view * 0.2);
        let to = if top < self.scroll + margin {
            top - margin
        } else if bottom > self.scroll + view - margin {
            bottom - view + margin
        } else {
            return;
        };
        self.glide = None;
        self.scroll = to.clamp(0.0, self.max_scroll());
    }

    /// The focused control's boxes on the page (y from the page's top).
    pub(super) unsafe fn focus_boxes(&self) -> Vec<[f32; 4]> {
        let Some((index, part)) = self.focus else { return Vec::new() };
        let top = self.offsets.get(index).copied().unwrap_or(0.0);
        self.controls(index)
            .into_iter()
            .find(|control| control.part == part)
            .map(|control| control.boxes.into_iter().map(|b| [b[0], top + b[1], b[2], b[3]]).collect())
            .unwrap_or_default()
    }
}

/// Act on the focused control (Enter or Space), as a click would.
pub(super) unsafe fn activate_focus(hwnd: HWND) -> bool {
    let Some((index, part)) = state(hwnd).and_then(|surface| surface.try_borrow().ok()?.focus) else {
        return false;
    };
    activate(hwnd, index, part);
    true
}

/// Tab from the window's message loop: true when the page kept the focus.
pub(super) unsafe fn tab(hwnd: HWND, forward: bool) -> bool {
    let Some(state) = state(hwnd) else { return false };
    let Ok(mut surface) = state.try_borrow_mut() else { return false };
    let kept = surface.tab(forward);
    surface.reveal_scrollbar(hwnd);
    drop(surface);
    InvalidateRect(hwnd, null(), 0);
    kept
}

/// Do what clicking control `part` of block `index` does.
unsafe fn activate(hwnd: HWND, index: usize, part: u32) {
    let Some(state) = state(hwnd) else { return };
    let Ok(mut surface) = state.try_borrow_mut() else { return };
    let Some(control) = surface.controls(index).into_iter().find(|control| control.part == part && control.enabled) else { return };
    let parent = GetParent(hwnd);
    match control.act {
        Act::Link(target) => {
            if let Some(fragment) = target.strip_prefix('#') {
                if surface.embedded {
                    return;
                }
                if let Some(block) = anchor_block(&surface.blocks, fragment) {
                    surface.settle_on(block, 0.0);
                    surface.focus = None;
                }
            } else {
                if let Ok(mut slot) = CLICKED_LINK.lock() {
                    *slot = Some(target);
                }
                PostMessageW(parent, READER_LINK, 0, 0);
            }
        }
        Act::Summary(number, _) => surface.toggle_details(number),
        Act::Fold(_) | Act::CodeFold(_) => {
            if !surface.collapsed.remove(&index) {
                surface.collapsed.insert(index);
            }
            surface.tiles.remove(&index);
            if let Some(group) = surface.decorations.get(index).copied().flatten().map(|slot| surface.callouts[slot].clone()) {
                for block in group {
                    surface.tiles.remove(&block);
                }
            }
        }
        Act::Copy => {
            if let Some(header) = surface.tiles.get(&index).and_then(|tile| tile.code.as_ref()) {
                crate::clipboard::write_text(hwnd, &header.source);
            }
            surface.copied = Some(index);
            SetTimer(hwnd, COPIED_TIMER, COPIED_MS, None);
        }
        Act::Run if !surface.embedded => {
            PostMessageW(parent, crate::platform::READER_RUN, index, 0);
        }
        Act::Run => {}
        Act::Step(step) => {
            let Some(source) = surface.step_controls.get(&index).map(|step| step.source) else { return };
            if surface.embedded {
                PostMessageW(parent, EMBED_STEP, hwnd as usize, source as isize * 4 + step + 1);
            } else {
                PostMessageW(parent, crate::platform::READER_STEP, source, step);
            }
        }
    }
    drop(surface);
    InvalidateRect(hwnd, null(), 0);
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
    let focused_page = GetFocus() == hwnd;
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
        let tile = surface.tiles.get(&index);
        // A task item is a checkbox named by its text, ticked or not.
        let task = access::task_state(block);
        if let Some(mut element) = access::block_element(key(index, TEXT), block) {
            if let Some(checked) = task {
                element.role = Role::CheckBox;
                element = element.toggled(checked);
            }
            if let Some(rect) = place(left, top, width, height) {
                element = element.at(rect);
            }
            items.push(element);
        }
        for control in surface.controls(index) {
            let role = match control.act {
                Act::Link(_) => Role::Hyperlink,
                _ => Role::Button,
            };
            let name = match control.act {
                Act::CodeFold(collapsed) => format!("{} · {}", control.name, tr(if collapsed { "Expand code" } else { "Collapse code" })),
                _ => control.name.clone(),
            };
            let mut element = Element::new(key(index, control.part), role, name)
                .enabled(control.enabled)
                .focus(control.enabled, focused_page && surface.focus == Some((index, control.part)));
            element = match control.act {
                Act::Summary(_, open) => element.expanded(open),
                Act::Fold(folded) | Act::CodeFold(folded) => element.expanded(!folded),
                Act::Link(ref target) => element.help(target.clone()),
                _ => element,
            };
            if let Some(first) = control.boxes.first() {
                if let Some(rect) = place(first[0], top + first[1], first[2], first[3]) {
                    element = element.at(rect);
                }
            }
            items.push(element);
        }
        if let (Some(step), Some(_)) = (surface.step_controls.get(&index), tile) {
            items.push(Element::new(
                key(index, STEP_COUNT),
                Role::Text,
                format!("{} {} / {}", tr("Step"), step.current + 1, step.count),
            ));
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
    let (index, part) = ((key >> 8) as usize, key & 0xff);
    match action {
        Action::Focus if part != TEXT && part != STEP_COUNT => {
            SetFocus(hwnd);
            if let Some(state) = state(hwnd) {
                if let Ok(mut surface) = state.try_borrow_mut() {
                    surface.focus = Some((index, part));
                    surface.reveal_focus();
                }
            }
            InvalidateRect(hwnd, null(), 0);
        }
        Action::Invoke | Action::Expand | Action::Collapse => activate(hwnd, index, part),
        _ => {}
    }
}
