//! Step decks in Read, one step at a time: what a click or key on a deck
//! means, and where its controls sit (as the GTK app's step cards).

/// Up to this many steps show dots; longer decks show a slider (GTK).
pub const MAX_DOTS: usize = 15;

/// The controls row: a rule, then the buttons (GTK `.step-cards-controls`).
pub const RULE_GAP: f64 = 12.0;
pub const BUTTON_HEIGHT: f64 = 38.0;
/// A dot's hit box and its mark (GTK `.step-cards-dot`).
pub const DOT_WIDTH: f64 = 18.0;
pub const CURRENT_DOT_WIDTH: f64 = 26.0;
pub const DOT_GAP: f64 = 4.0;
/// Between the buttons and the dots or slider.
pub const CONTROL_GAP: f64 = 12.0;

/// What a deck control asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Previous,
    Next,
    Go(usize),
    First,
    Last,
    Present,
    Exit,
}

/// The step `action` leads to from `current` in a deck of `count`, or
/// `None` when it stays put (Previous on the first step, Next on the last).
pub fn target(current: usize, count: usize, action: Action) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let current = current.min(count - 1);
    let next = match action {
        Action::Previous => current.checked_sub(1)?,
        Action::Next => current + 1,
        Action::Go(index) => index,
        Action::First => 0,
        Action::Last => count - 1,
        Action::Present | Action::Exit => return None,
    };
    (next < count && next != current).then_some(next)
}

/// The keys a deck answers, by macOS key code. `focused` is a deck the
/// reader clicked (or the presenter); a deck under the pointer takes only
/// the arrows, as GTK's hover keys. Modified keys stay with the page.
pub fn key(code: u16, focused: bool, presenting: bool) -> Option<Action> {
    match code {
        123 => Some(Action::Previous),
        124 => Some(Action::Next),
        116 if focused => Some(Action::Previous),
        121 | 49 if focused => Some(Action::Next),
        115 if focused => Some(Action::First),
        119 if focused => Some(Action::Last),
        53 if presenting => Some(Action::Exit),
        // F5 or F.
        96 | 3 if focused && !presenting => Some(Action::Present),
        _ => None,
    }
}

/// A deck's place in the attributed text: `deck:part`, where the part is
/// `card` (any of it), `controls` or `heading`.
pub fn tag(deck: u64, part: &str) -> String {
    format!("{deck:016x}:{part}")
}

pub fn untag(tag: &str) -> Option<(u64, &str)> {
    let (deck, part) = tag.split_once(':')?;
    Some((u64::from_str_radix(deck, 16).ok()?, part))
}

/// A deck's identity: its source (decks keep their step across repaints,
/// and a different note's decks start at their first step).
pub fn identity(source: &str) -> u64 {
    // FNV-1a: stable across runs, unlike the std hasher.
    source.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }
}

/// Where a controls row of `width` puts its parts (top-left origin): the
/// buttons at either end, and between them a dot per step, centred, or
/// a slider when there are too many to show (or too little room).
#[derive(Debug)]
pub struct Controls {
    pub previous: Rect,
    pub next: Rect,
    pub dots: Vec<Rect>,
    pub track: Option<Rect>,
}

pub fn controls(width: f64, previous: f64, next: f64, count: usize, current: usize) -> Controls {
    let top = RULE_GAP;
    let previous = Rect { x: 0.0, y: top, width: previous, height: BUTTON_HEIGHT };
    let next = Rect { x: (width - next).max(previous.width), y: top, width: next, height: BUTTON_HEIGHT };
    let left = previous.x + previous.width + CONTROL_GAP;
    let right = next.x - CONTROL_GAP;
    let room = (right - left).max(0.0);
    let span = if count == 0 { 0.0 } else { (count - 1) as f64 * (DOT_WIDTH + DOT_GAP) + CURRENT_DOT_WIDTH };
    let mut dots = Vec::new();
    let mut track = None;
    if count <= MAX_DOTS && span <= room {
        let mut x = left + (room - span) / 2.0;
        for index in 0..count {
            let width = if index == current { CURRENT_DOT_WIDTH } else { DOT_WIDTH };
            dots.push(Rect { x, y: top + (BUTTON_HEIGHT - 26.0) / 2.0, width, height: 26.0 });
            x += width + DOT_GAP;
        }
    } else if room > 24.0 {
        track = Some(Rect { x: left + 8.0, y: top, width: room - 16.0, height: BUTTON_HEIGHT });
    }
    Controls { previous, next, dots, track }
}

impl Controls {
    /// The image's height.
    pub fn height(&self) -> f64 {
        RULE_GAP + BUTTON_HEIGHT
    }

    /// What a click at `(x, y)` in the row asks for.
    pub fn hit(&self, x: f64, y: f64, count: usize) -> Option<Action> {
        if self.previous.holds(x, y) {
            return Some(Action::Previous);
        }
        if self.next.holds(x, y) {
            return Some(Action::Next);
        }
        if let Some(index) = self.dots.iter().position(|dot| dot.holds(x, y)) {
            return Some(Action::Go(index));
        }
        let track = self.track.filter(|track| Rect { x: track.x - 8.0, width: track.width + 16.0, ..*track }.holds(x, y))?;
        let fraction = ((x - track.x) / track.width.max(1.0)).clamp(0.0, 1.0);
        Some(Action::Go((fraction * count.saturating_sub(1) as f64).round() as usize))
    }

    /// Where the slider's knob sits for step `current` of `count`.
    pub fn knob(&self, current: usize, count: usize) -> Option<f64> {
        let track = self.track?;
        let fraction = if count > 1 { current as f64 / (count - 1) as f64 } else { 0.0 };
        Some(track.x + fraction * track.width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_at_either_end() {
        assert_eq!(target(0, 3, Action::Previous), None);
        assert_eq!(target(0, 3, Action::Next), Some(1));
        assert_eq!(target(2, 3, Action::Next), None);
        assert_eq!(target(2, 3, Action::First), Some(0));
        assert_eq!(target(0, 3, Action::Last), Some(2));
        assert_eq!(target(1, 3, Action::Go(1)), None);
        assert_eq!(target(1, 3, Action::Go(7)), None);
        // A deck that lost steps since: from its last one.
        assert_eq!(target(9, 3, Action::Previous), Some(1));
        assert_eq!(target(0, 0, Action::Next), None);
    }

    #[test]
    fn keys_follow_gtk() {
        assert_eq!(key(124, false, false), Some(Action::Next));
        assert_eq!(key(123, false, false), Some(Action::Previous));
        assert_eq!(key(49, false, false), None);
        assert_eq!(key(49, true, false), Some(Action::Next));
        assert_eq!(key(115, true, true), Some(Action::First));
        assert_eq!(key(53, true, false), None);
        assert_eq!(key(53, true, true), Some(Action::Exit));
        assert_eq!(key(96, true, false), Some(Action::Present));
        assert_eq!(key(3, true, true), None);
    }

    #[test]
    fn tags_round_trip() {
        let deck = identity("```smd-steps\n# A\n```");
        assert_eq!(untag(&tag(deck, "controls")), Some((deck, "controls")));
        assert_eq!(identity("a"), identity("a"));
        assert_ne!(identity("a"), identity("b"));
        assert_eq!(untag("nonsense"), None);
    }

    #[test]
    fn dots_sit_centred_between_the_buttons() {
        let row = controls(600.0, 110.0, 90.0, 3, 1);
        assert_eq!(row.dots.len(), 3);
        assert!(row.track.is_none());
        assert_eq!(row.next.x, 510.0);
        let span = row.dots[2].x + row.dots[2].width - row.dots[0].x;
        let middle = row.dots[0].x + span / 2.0;
        let between = (110.0 + 12.0 + 510.0 - 12.0) / 2.0;
        assert!((middle - between).abs() < 0.01);
        assert_eq!(row.dots[1].width, CURRENT_DOT_WIDTH);
        let dot = row.dots[2];
        assert_eq!(row.hit(dot.x + 2.0, dot.y + 5.0, 3), Some(Action::Go(2)));
        assert_eq!(row.hit(5.0, 30.0, 3), Some(Action::Previous));
        assert_eq!(row.hit(595.0, 30.0, 3), Some(Action::Next));
        assert_eq!(row.hit(300.0, 2.0, 3), None);
    }

    #[test]
    fn long_decks_and_narrow_rows_take_a_slider() {
        let row = controls(600.0, 110.0, 90.0, 40, 0);
        assert!(row.dots.is_empty());
        let track = row.track.expect("slider");
        assert_eq!(row.hit(track.x, 30.0, 40), Some(Action::Go(0)));
        assert_eq!(row.hit(track.x + track.width, 30.0, 40), Some(Action::Go(39)));
        assert_eq!(row.knob(39, 40), Some(track.x + track.width));
        let narrow = controls(300.0, 110.0, 90.0, 12, 0);
        assert!(narrow.dots.is_empty() && narrow.track.is_some());
    }
}
