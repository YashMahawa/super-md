//! Live's rendered blocks as Read draws them: one embedded Read surface
//! (`read_surface::embed`) per block, a child of the editor, laid over the
//! room `live::Projection` keeps for it.

use crate::live::Shown;
use crate::projection::StepPositions;
use crate::read_surface::{self, Colors};
use crate::reader::Preview;
use crate::session::Reading;
use std::collections::HashMap;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{InvalidateRect, RedrawWindow, RDW_UPDATENOW},
    UI::{
        Controls::EM_GETRECT,
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            DestroyWindow, GetClientRect, SendMessageW, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER,
            SW_HIDE, SW_SHOWNA,
        },
    },
};

/// Hidden surfaces kept for blocks the caret is in, to show again at once.
const SPARE: usize = 6;
const REMEMBERED: usize = 256;
const ID: i32 = 0x7300;

pub struct Embed {
    pub hwnd: HWND,
    pub markdown: String,
    /// The block it draws, while it draws one: (first line, note byte, dedent).
    pub block: Option<(i32, usize, usize)>,
    pub positions: StepPositions,
    shown: bool,
    placed: RECT,
}

#[derive(Default)]
pub struct Embeds {
    list: Vec<Embed>,
    colors: Option<Colors>,
    /// Heights Read gave blocks, so one scrolled back to keeps its room.
    heights: HashMap<String, i32>,
}

impl Embeds {
    /// The height Read last gave a block with this Markdown.
    pub fn height(&self, markdown: &str) -> Option<i32> {
        self.heights.get(markdown).copied().filter(|height| *height > 0)
    }

    pub fn is_empty(&self) -> bool {
        self.list.iter().all(|embed| !embed.shown)
    }

    pub fn get(&self, hwnd: HWND) -> Option<&Embed> {
        self.list.iter().find(|embed| embed.hwnd == hwnd)
    }

    pub fn get_mut(&mut self, hwnd: HWND) -> Option<&mut Embed> {
        self.list.iter_mut().find(|embed| embed.hwnd == hwnd)
    }

    /// Read laid a block out at `height` pixels; true when that is news.
    pub fn reported(&mut self, hwnd: HWND, height: i32) -> bool {
        let Some(embed) = self.list.iter().find(|embed| embed.hwnd == hwnd) else {
            return false;
        };
        if height <= 0 {
            return false;
        }
        if self.heights.len() > REMEMBERED {
            self.heights.clear();
        }
        self.heights.insert(embed.markdown.clone(), height) != Some(height)
    }

    /// One surface per rendered block: reuse those with the same Markdown,
    /// make the rest, hide what is left over.
    pub unsafe fn sync(
        &mut self,
        edit: HWND,
        blocks: &[&Shown],
        colors: Colors,
        reading: Reading,
        reduce_motion: bool,
        preview: &dyn Fn(&str, &StepPositions) -> Preview,
    ) {
        let recolor = self.colors != Some(colors);
        self.colors = Some(colors);
        let mut claimed = vec![false; self.list.len()];
        let mut assigned = Vec::with_capacity(blocks.len());
        for block in blocks {
            let found = (0..self.list.len())
                .filter(|index| !claimed[*index] && self.list[*index].markdown == block.markdown)
                // Prefer the one already drawing this very block.
                .max_by_key(|index| (self.list[*index].block.map(|b| b.0) == Some(block.lines[0]), self.list[*index].shown));
            let fresh = found.is_none();
            let index = match found {
                Some(index) => index,
                None => {
                    let hwnd = read_surface::create(edit, ID + self.list.len() as i32, colors);
                    if hwnd.is_null() {
                        assigned.push(None);
                        continue;
                    }
                    read_surface::embed(hwnd);
                    read_surface::reading(hwnd, reading, reduce_motion);
                    let positions = StepPositions::new();
                    read_surface::request(hwnd, preview(&block.markdown, &positions), Default::default());
                    self.list.push(Embed {
                        hwnd,
                        markdown: block.markdown.clone(),
                        block: None,
                        positions,
                        shown: false,
                        placed: RECT::default(),
                    });
                    claimed.push(false);
                    self.list.len() - 1
                }
            };
            claimed[index] = true;
            assigned.push(Some(index));
            let embed = &mut self.list[index];
            embed.block = Some((block.lines[0], block.note_byte, block.dedent));
            if recolor && !fresh {
                read_surface::theme(embed.hwnd, colors);
                // Formulas and diagrams are drawn in the old ink: draw them again.
                read_surface::request(embed.hwnd, preview(&embed.markdown, &embed.positions), Default::default());
            }
            read_surface::reading(embed.hwnd, reading, reduce_motion);
        }
        for (index, embed) in self.list.iter_mut().enumerate() {
            if !claimed[index] {
                embed.block = None;
                if embed.shown {
                    ShowWindow(embed.hwnd, SW_HIDE);
                    embed.shown = false;
                    // Rich Edit does not always repaint text it has not
                    // changed; make it draw what the surface covered.
                    InvalidateRect(edit, &embed.placed, 1);
                }
            }
        }
        // Keep a few spares; let the rest go.
        let mut spare = 0;
        self.list.retain(|embed| {
            if embed.block.is_some() {
                return true;
            }
            spare += 1;
            if spare > SPARE {
                DestroyWindow(embed.hwnd);
                return false;
            }
            true
        });
        if recolor {
            for embed in self.list.iter().filter(|embed| embed.block.is_none()) {
                read_surface::theme(embed.hwnd, colors);
                read_surface::request(embed.hwnd, preview(&embed.markdown, &embed.positions), Default::default());
            }
        }
    }

    /// Lay each surface over its block's room, measured up from the first
    /// ordinary line below it (see `live_blocks::plan`).
    pub unsafe fn place(&mut self, edit: HWND, blocks: &[&Shown]) {
        let dpi = GetDpiForWindow(edit).max(96) as i32;
        let mut page = RECT::default();
        SendMessageW(edit, EM_GETRECT, 0, (&mut page as *mut RECT) as isize);
        let mut client = RECT::default();
        GetClientRect(edit, &mut client);
        let margin = (read_surface::EMBED_MARGIN * dpi as f32 / 96.0).round() as i32;
        let left = (page.left - margin).max(client.left);
        let right = (page.right + margin).min(client.right);
        // Bottom-up: a block straight after another measures from its top.
        let mut below: Option<(i32, i32)> = None;
        let mut tops = Vec::with_capacity(blocks.len());
        for block in blocks.iter().rev() {
            let ends = block.line_ends();
            let lines = block.lines.len();
            let plan = crate::live_blocks::plan(lines, block.at_end);
            let hairlines = plan.iter().filter(|line| **line == crate::live_blocks::Line::Hairline).count();
            let pitch = if hairlines >= 2 {
                (crate::live::position(edit, ends[2]).y - crate::live::position(edit, ends[1]).y).clamp(0, 4)
            } else {
                1
            };
            let next = block.end + 1;
            let bottom = if block.at_end && lines > 1 {
                Some(crate::live::position(edit, block.lines[lines - 1]).y)
            } else if block.at_end {
                None
            } else if let Some((start, top)) = below.filter(|(start, _)| *start == next) {
                let _ = start;
                Some(top)
            } else {
                Some(crate::live::position(edit, next).y)
            };
            let top = match bottom {
                Some(bottom) => crate::live_blocks::top(bottom, block.height, hairlines, pitch),
                // The note's last line, alone: Rich Edit puts a tall line's
                // text at its foot.
                None => {
                    let em = (block.height.min(64)).max(16);
                    crate::live::position(edit, block.end).y + em - block.height
                }
            };
            below = Some((block.lines[0], top));
            tops.push((block.lines[0], top, block.height));
        }
        // Rich Edit scrolls and reflows by copying its own pixels, the
        // surfaces' included, so every place a surface was or now is must be
        // drawn again once they have moved, or stale copies stay on screen.
        let mut stale: Vec<RECT> = Vec::new();
        for (first, top, height) in tops {
            let Some(embed) = self.list.iter_mut().find(|embed| embed.block.map(|b| b.0) == Some(first)) else {
                continue;
            };
            let rect = RECT { left, top, right, bottom: top + height };
            if rect.left != embed.placed.left
                || rect.top != embed.placed.top
                || rect.right != embed.placed.right
                || rect.bottom != embed.placed.bottom
                || !embed.shown
            {
                if embed.shown {
                    stale.push(embed.placed);
                }
                stale.push(rect);
                SetWindowPos(
                    embed.hwnd,
                    std::ptr::null_mut(),
                    rect.left,
                    rect.top,
                    (rect.right - rect.left).max(1),
                    height.max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                embed.placed = rect;
            }
            if !embed.shown {
                ShowWindow(embed.hwnd, SW_SHOWNA);
                embed.shown = true;
            }
        }
        if !stale.is_empty() {
            for rect in &stale {
                InvalidateRect(edit, rect, 1);
            }
            for embed in self.list.iter().filter(|embed| embed.shown) {
                InvalidateRect(embed.hwnd, std::ptr::null(), 0);
            }
            RedrawWindow(edit, std::ptr::null(), std::ptr::null_mut(), RDW_UPDATENOW);
        }
    }

    /// Ask a block's surface again, with new step positions.
    pub unsafe fn refresh(&mut self, hwnd: HWND, preview: &dyn Fn(&str, &StepPositions) -> Preview) {
        if let Some(embed) = self.get(hwnd) {
            read_surface::request(hwnd, preview(&embed.markdown, &embed.positions), Default::default());
        }
    }

    pub unsafe fn clear(&mut self) {
        for embed in self.list.drain(..) {
            DestroyWindow(embed.hwnd);
        }
    }
}
