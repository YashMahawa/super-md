use smd_document::{live_layout, LiveDecoration, LiveStyle};
use std::ffi::c_void;
use std::ops::Range;
use std::ptr::null_mut;
use windows::core::{IUnknown, Interface};
use windows::Win32::{Foundation::COLORREF, UI::Controls::RichEdit::*};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::InvalidateRect,
    UI::{
        Controls::{EM_GETSEL, EM_SETSEL},
        WindowsAndMessaging::{SendMessageW, WM_SETREDRAW},
    },
};

pub struct Projection {
    markers: Vec<Range<i32>>,
    line: Range<i32>,
    line_starts: Vec<i32>,
    end: i32,
    styled: Range<i32>,
    em: u32,
    /// Source mode, as GTK's: Live's styling with every Markdown mark shown
    /// in a faint ink, one font size, nothing hidden.
    source: bool,
}

impl Projection {
    pub unsafe fn install(
        edit: HWND,
        text: &str,
        caret: i32,
        top: i32,
        accent: u32,
        ink: u32,
        em: u32,
        source: Option<u32>,
    ) -> Option<Self> {
        let faint = source;
        let source = faint.is_some();
        let mut markers = Vec::new();
        let (spans, decorations) = live_layout(text, true);
        let mut bullets = std::collections::HashSet::new();
        let mut callouts = Vec::new();
        for decoration in decorations {
            match decoration {
                // Rich Edit still displays the source's list markers.
                LiveDecoration::Bullet(range, _) => {
                    bullets.insert(range.start);
                }
                LiveDecoration::Callout(range, kind) => callouts.push((range, kind)),
                _ => {}
            }
        }
        let offsets = edited_offsets(text);
        let end = offsets[text.len()];
        let line_starts: Vec<i32> = [0]
            .into_iter()
            .chain(
                text.match_indices('\n')
                    .map(|(newline, _)| offsets[newline + 1]),
            )
            .collect();
        let line = caret_line(&line_starts, end, caret);
        // Rich Edit relayouts formatting ranges. Style a bounded band around
        // the viewport so entering Live remains responsive on long notes.
        let top = top.clamp(0, end);
        let start = caret_line(&line_starts, end, top.saturating_sub(900)).start;
        let limit = caret_line(&line_starts, end, top.saturating_add(2400))
            .end
            .min(end);
        let styled = start..limit;

        let skip: Vec<Range<usize>> = spans
            .iter()
            .filter(|span| matches!(span.style, LiveStyle::Code | LiveStyle::Math | LiveStyle::MathCommand | LiveStyle::Link | LiveStyle::Properties | LiveStyle::Marker))
            .map(|span| span.bytes.clone())
            .collect();
        batch(edit, || {
            apply(edit, &styled, if source { plain(ink) } else { normal(ink, em) });
            if GRAMMAR.load(std::sync::atomic::Ordering::Relaxed) {
                let mut wave = CHARFORMAT2W::default();
                wave.Base.dwMask = CFM_UNDERLINE | CFM_UNDERLINETYPE;
                wave.Base.dwEffects = CFE_UNDERLINE;
                wave.bUnderlineType = 8;
                wave.bUnderlineColor = 2;
                for bytes in grammar_ranges(text, &skip) {
                    let range = offsets[bytes.start]..offsets[bytes.end];
                    if overlaps(&range, &styled) {
                        apply(edit, &(range.start.max(styled.start)..range.end.min(styled.end)), wave);
                    }
                }
            }
            for span in spans {
                let start = offsets[span.bytes.start];
                let end = offsets[span.bytes.end];
                if start >= styled.end || end <= styled.start {
                    continue;
                }
                if span.style == LiveStyle::Marker {
                    if let Some(faint) = faint {
                        let mut style = CHARFORMAT2W::default();
                        style.Base.dwMask = CFM_COLOR;
                        style.Base.crTextColor = COLORREF(faint);
                        apply(edit, &(start.max(styled.start)..end.min(styled.end)), style);
                        continue;
                    }
                    if bullets.contains(&span.bytes.end) {
                        continue;
                    }
                    let mut offset = start;
                    for part in text[span.bytes].split_inclusive('\n') {
                        let visible = part.trim_end_matches('\n').encode_utf16().count() as i32;
                        let marker = offset..offset + visible;
                        if visible > 0 && overlaps(&marker, &styled) {
                            show_marker(edit, &marker, &line);
                            markers.push(marker);
                        }
                        offset += part.encode_utf16().count() as i32;
                    }
                    continue;
                }
                let accent = if span.style == LiveStyle::CalloutTitle {
                    callouts
                        .iter()
                        .find(|(range, _)| range.contains(&span.bytes.start))
                        .map_or(accent, |(_, kind)| callout_accent(kind, accent, ink))
                } else {
                    accent
                };
                let format = if source { source_span(span.style, accent) } else { format_span(span.style, accent, em) };
                if let Some(format) = format {
                    apply(
                        edit,
                        &(start.max(styled.start)..end.min(styled.end)),
                        format,
                    );
                }
            }
        })?;
        Some(Self {
            markers,
            line,
            line_starts,
            end,
            styled,
            em,
            source,
        })
    }

    pub fn viewport_changed(&self, top: i32) -> bool {
        top < self.styled.start || (self.styled.end < self.end && top + 800 >= self.styled.end)
    }

    pub unsafe fn follow(&mut self, edit: HWND, caret: i32) {
        if self.source {
            return;
        }
        let line = caret_line(&self.line_starts, self.end, caret);
        if line == self.line {
            return;
        }
        if batch(edit, || {
            for marker in self
                .markers
                .iter()
                .filter(|marker| overlaps(marker, &self.line) || overlaps(marker, &line))
            {
                show_marker(edit, marker, &line);
            }
        })
        .is_some()
        {
            self.line = line;
        }
    }

    pub unsafe fn clear(&self, edit: HWND, ink: u32) {
        let style = if self.source { plain(ink) } else { normal(ink, self.em) };
        batch(edit, || apply(edit, &self.styled, style));
    }
}

fn normal(ink: u32, em: u32) -> CHARFORMAT2W {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_HIDDEN | CFM_BOLD | CFM_ITALIC | CFM_STRIKEOUT | CFM_UNDERLINE | CFM_UNDERLINETYPE;
    style.Base.dwMask |= CFM_COLOR;
    style.Base.crTextColor = COLORREF(ink);
    size(&mut style, (em * 15) as i32);
    face(&mut style, crate::fonts::body());
    style
}

/// Source's reset: effects and colour only, keeping Source's own font and size.
fn plain(ink: u32) -> CHARFORMAT2W {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_HIDDEN | CFM_BOLD | CFM_ITALIC | CFM_STRIKEOUT | CFM_UNDERLINE | CFM_UNDERLINETYPE | CFM_COLOR;
    style.Base.crTextColor = COLORREF(ink);
    style
}

/// Source's colouring: weight, slant and the accent, never another face or size,
/// so the text stays on the editor's grid while typing.
fn source_span(kind: LiveStyle, accent: u32) -> Option<CHARFORMAT2W> {
    let mut style = CHARFORMAT2W::default();
    match kind {
        LiveStyle::Heading(_) | LiveStyle::CalloutTitle => {
            style.Base.dwMask = CFM_BOLD | CFM_COLOR;
            style.Base.dwEffects = CFE_BOLD;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Bold => {
            style.Base.dwMask = CFM_BOLD;
            style.Base.dwEffects = CFE_BOLD;
        }
        LiveStyle::Italic => {
            style.Base.dwMask = CFM_ITALIC;
            style.Base.dwEffects = CFE_ITALIC;
        }
        LiveStyle::Strike => {
            style.Base.dwMask = CFM_STRIKEOUT;
            style.Base.dwEffects = CFE_STRIKEOUT;
        }
        LiveStyle::Math | LiveStyle::MathCommand => {
            style.Base.dwMask = CFM_COLOR;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Link => {
            style.Base.dwMask = CFM_UNDERLINE | CFM_COLOR;
            style.Base.dwEffects = CFE_UNDERLINE;
            style.Base.crTextColor = COLORREF(accent);
        }
        _ => return None,
    }
    Some(style)
}

fn format_span(kind: LiveStyle, accent: u32, em: u32) -> Option<CHARFORMAT2W> {
    let mut style = CHARFORMAT2W::default();
    match kind {
        LiveStyle::Heading(level) => {
            let index = usize::from(level.saturating_sub(1).min(5));
            strong_face(
                &mut style,
                if index == 0 {
                    "Super MD Manrope 800"
                } else {
                    "Super MD Manrope 700"
                },
            );
            size(
                &mut style,
                ([2.0, 1.5, 1.17, 1.0, 0.83, 0.67][index] * em as f32 * 15.0).round() as i32,
            );
        }
        LiveStyle::Bold => strong_face(&mut style, "Super MD Manrope 700"),
        LiveStyle::CalloutTitle => {
            strong_face(&mut style, "Super MD Manrope 800");
            size(&mut style, (0.89 * em as f32 * 15.0).round() as i32);
            style.Base.dwMask |= CFM_COLOR;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Italic => {
            style.Base.dwMask = CFM_ITALIC;
            style.Base.dwEffects = CFE_ITALIC;
        }
        LiveStyle::Strike => {
            style.Base.dwMask = CFM_STRIKEOUT;
            style.Base.dwEffects = CFE_STRIKEOUT;
        }
        LiveStyle::Code | LiveStyle::Math | LiveStyle::MathCommand => {
            face(&mut style, "JetBrains Mono")
        }
        LiveStyle::Link => {
            style.Base.dwMask = CFM_UNDERLINE | CFM_COLOR;
            style.Base.dwEffects = CFE_UNDERLINE;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Blank => size(&mut style, 140),
        _ => return None,
    }
    Some(style)
}

fn callout_accent(kind: &str, fallback: u32, ink: u32) -> u32 {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
    let channels = |rgb: u32| (rgb & 255) + ((rgb >> 8) & 255) + ((rgb >> 16) & 255);
    let channel = |shift: u32| ((fallback >> shift) & 255_u32) as f32 / 255.0;
    let accent = crate::callout::accent(
        kind,
        channels(ink) < 382,
        D2D1_COLOR_F {
            r: channel(0),
            g: channel(8),
            b: channel(16),
            a: 1.0,
        },
    );
    let scaled = |value: f32| (value * 255.0).round() as u32;
    scaled(accent.r) | scaled(accent.g) << 8 | scaled(accent.b) << 16
}

fn size(style: &mut CHARFORMAT2W, twips: i32) {
    style.Base.dwMask |= CFM_SIZE;
    style.Base.yHeight = twips;
}

/// A bold Manrope cut, or the imported reading font in bold.
fn strong_face(style: &mut CHARFORMAT2W, manrope: &str) {
    match crate::fonts::custom() {
        Some((family, _, _)) => {
            face(style, family);
            style.Base.dwMask |= CFM_BOLD;
            style.Base.dwEffects |= CFE_BOLD;
        }
        None => face(style, manrope),
    }
}

fn face(style: &mut CHARFORMAT2W, name: &str) {
    style.Base.dwMask |= CFM_FACE;
    for (dest, src) in style.Base.szFaceName.iter_mut().zip(name.encode_utf16()) {
        *dest = src;
    }
}

unsafe fn apply(edit: HWND, range: &Range<i32>, mut style: CHARFORMAT2W) {
    if range.is_empty() {
        return;
    }
    style.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
    SendMessageW(edit, EM_SETSEL, range.start as usize, range.end as isize);
    SendMessageW(
        edit,
        EM_SETCHARFORMAT,
        SCF_SELECTION as usize,
        (&style as *const CHARFORMAT2W) as isize,
    );
}

unsafe fn document(edit: HWND) -> Option<ITextDocument> {
    let mut raw: *mut c_void = null_mut();
    SendMessageW(
        edit,
        EM_GETOLEINTERFACE,
        0,
        (&mut raw as *mut *mut c_void) as isize,
    );
    if raw.is_null() {
        return None;
    }
    IUnknown::from_raw(raw).cast().ok()
}

unsafe fn batch(edit: HWND, changes: impl FnOnce()) -> Option<()> {
    let doc = document(edit)?;
    doc.Undo(tomSuspend.0).ok()?;
    let mut start = 0u32;
    let mut end = 0u32;
    let mut scroll = POINT::default();
    SendMessageW(
        edit,
        EM_GETSEL,
        (&mut start as *mut u32) as usize,
        (&mut end as *mut u32) as isize,
    );
    SendMessageW(
        edit,
        EM_GETSCROLLPOS,
        0,
        (&mut scroll as *mut POINT) as isize,
    );
    SendMessageW(edit, WM_SETREDRAW, 0, 0);
    let frozen = doc.Freeze().is_ok();
    changes();
    SendMessageW(edit, EM_SETSEL, start as usize, end as isize);
    if frozen {
        let _ = doc.Unfreeze();
    }
    SendMessageW(edit, EM_SETSCROLLPOS, 0, (&scroll as *const POINT) as isize);
    SendMessageW(edit, WM_SETREDRAW, 1, 0);
    let _ = doc.Undo(tomResume.0);
    InvalidateRect(edit, std::ptr::null(), 0);
    Some(())
}

unsafe fn show_marker(edit: HWND, marker: &Range<i32>, active: &Range<i32>) {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_HIDDEN;
    if !overlaps(marker, active) {
        style.Base.dwEffects = CFE_HIDDEN;
    }
    apply(edit, marker, style);
}

fn overlaps(a: &Range<i32>, b: &Range<i32>) -> bool {
    a.start < b.end && b.start < a.end
}

fn edited_offsets(text: &str) -> Vec<i32> {
    let mut offsets = vec![0; text.len() + 1];
    let mut offset = 0;
    for (byte, ch) in text.char_indices() {
        offsets[byte] = offset;
        offset += ch.len_utf16() as i32;
    }
    offsets[text.len()] = offset;
    offsets
}

fn caret_line(starts: &[i32], end: i32, caret: i32) -> Range<i32> {
    let line = starts
        .partition_point(|start| *start <= caret)
        .saturating_sub(1);
    starts[line]
        ..starts
            .get(line + 1)
            .copied()
            .unwrap_or_else(|| end.saturating_add(1))
}

/// Settings › Writing › Grammar check: GTK's English checks, repeated words
/// and a/an by sound, marked with a wavy underline.
pub static GRAMMAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn grammar_ranges(text: &str, skip: &[Range<usize>]) -> Vec<Range<usize>> {
    static WORD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let word = WORD.get_or_init(|| regex::Regex::new(r"[\p{L}][\p{L}\p{M}'’]*").unwrap());
    let mut found = Vec::new();
    let mut previous: Option<(String, usize)> = None;
    let mut zone = 0;
    for hit in word.find_iter(text) {
        let range = hit.range();
        while zone < skip.len() && skip[zone].end <= range.start {
            zone += 1;
        }
        if skip.get(zone).is_some_and(|area| area.start <= range.start) {
            previous = None;
            continue;
        }
        let token = text[range.clone()].trim_end_matches(['\'', '’']);
        if let Some((last, end)) = &previous {
            let gap = &text[*end..range.start];
            if gap.chars().all(|c| c == ' ' || c == '\t') {
                if last.eq_ignore_ascii_case(token) && token.chars().count() > 1 {
                    found.push(range.start..range.start + token.len());
                }
                if last.eq_ignore_ascii_case("a") || last.eq_ignore_ascii_case("an") {
                    let lower = token.to_ascii_lowercase();
                    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| lower.starts_with(prefix));
                    let vowel_sound = if lower.starts_with(['a', 'e', 'i', 'o', 'u']) {
                        !starts(&["one", "once", "uni", "use", "usu", "uti", "eu", "ewe", "ubiq", "uran", "uro"])
                    } else {
                        starts(&["hour", "honest", "honor", "honour", "heir"])
                    };
                    let wrong = if last.eq_ignore_ascii_case("a") { vowel_sound } else { !vowel_sound };
                    if wrong && token.chars().count() > 1 {
                        found.push(*end - last.len()..*end);
                    }
                }
            }
        }
        previous = Some((token.to_owned(), range.start + token.len()));
    }
    found.sort_by_key(|range| range.start);
    found
}
