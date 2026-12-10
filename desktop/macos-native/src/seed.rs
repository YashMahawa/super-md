//! A copy of the GTK app's `desktop/linux-gtk/src/seed.rs`, so a seed accent
//! gives the same Material colours on macOS. Keep the two in step.
#![allow(dead_code)]

//! Custom theme colour: HCT (CAM16 hue and chroma, L* tone) and the scheme a
//! seed gives, ported from the Android build's `SeedColor.kt` and
//! `StudyPalette.kt` (themselves ports of Google's Material Color Utilities
//! Cam16 and HctSolver), so a seed looks the same on every platform.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hct {
    pub(super) hue: f64,
    pub(super) chroma: f64,
    pub(super) tone: f64,
}

/// An sRGB colour as 0xRRGGBB.
pub(super) type Rgb = u32;

// Default viewing conditions (D65, 200/π·Y(50)/100 lux, L* 50 background, average surround).
const N: f64 = 0.18418651851244416;
const AW: f64 = 29.980997194447333;
const NBB: f64 = 1.0169191804458755;
const C: f64 = 0.69;
const NC: f64 = 1.0;
const FL: f64 = 0.3884814537800353;
const Z: f64 = 1.909169568483652;
const RGB_D: [f64; 3] = [1.02117770275752, 0.9863077294280124, 0.9339605082802299];
const SCALED_FROM_LINRGB: [[f64; 3]; 3] = [
    [0.001200833568784504, 0.002389694492170889, 0.0002795742885861124],
    [0.0005891086651375999, 0.0029785502573438758, 0.0003270666104008398],
    [0.00010146692491640572, 0.0005364214359186694, 0.0032979401770712076],
];
const LINRGB_FROM_SCALED: [[f64; 3]; 3] = [
    [1373.2198709594231, -1100.4251190754821, -7.278681089101213],
    [-271.815969077903, 559.6580465940733, -32.46047482791194],
    [1.9622899599665666, -57.173814538844006, 308.7233197812385],
];
const K: [f64; 3] = [0.2126, 0.7152, 0.0722];

fn sign(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn linear(c: f64) -> f64 {
    let n = c / 255.0;
    (if n <= 0.040449936 { n / 12.92 } else { ((n + 0.055) / 1.055).powf(2.4) }) * 100.0
}

fn delinear(c: f64) -> f64 {
    let n = c / 100.0;
    (if n <= 0.0031308 { n * 12.92 } else { 1.055 * n.powf(1.0 / 2.4) - 0.055 }) * 255.0
}

fn channel(c: f64) -> u32 {
    delinear(c).round().clamp(0.0, 255.0) as u32
}

fn rgb_of(lin: [f64; 3]) -> Rgb {
    (channel(lin[0]) << 16) | (channel(lin[1]) << 8) | channel(lin[2])
}

fn gray(tone: f64) -> Rgb {
    let c = channel(y_from_lstar(tone));
    (c << 16) | (c << 8) | c
}

fn mul(v: [f64; 3], m: &[[f64; 3]; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn adapt(component: f64) -> f64 {
    let f = (FL * component.abs() / 100.0).powf(0.42);
    sign(component) * 400.0 * f / (f + 27.13)
}

fn adapt_scaled(c: f64) -> f64 {
    let f = c.abs().powf(0.42);
    sign(c) * 400.0 * f / (f + 27.13)
}

pub(super) fn y_from_lstar(l: f64) -> f64 {
    let ft = (l + 16.0) / 116.0;
    let ft3 = ft * ft * ft;
    100.0 * if ft3 > 216.0 / 24389.0 { ft3 } else { (116.0 * ft - 16.0) / (24389.0 / 27.0) }
}

pub(super) fn lstar_from_y(y: f64) -> f64 {
    let t = y / 100.0;
    116.0 * if t > 216.0 / 24389.0 { t.cbrt() } else { (24389.0 / 27.0 * t + 16.0) / 116.0 } - 16.0
}

/// WCAG contrast between two tones.
pub(super) fn tone_contrast(a: f64, b: f64) -> f64 {
    let (ya, yb) = (y_from_lstar(a), y_from_lstar(b));
    (ya.max(yb) + 5.0) / (ya.min(yb) + 5.0)
}

impl Hct {
    pub(super) fn of(rgb: Rgb) -> Self {
        let (r, g, b) = (
            linear(f64::from((rgb >> 16) & 255)),
            linear(f64::from((rgb >> 8) & 255)),
            linear(f64::from(rgb & 255)),
        );
        let x = 0.41233895 * r + 0.35762064 * g + 0.18051042 * b;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let z = 0.01932141 * r + 0.11916382 * g + 0.95034478 * b;
        let r_a = adapt(RGB_D[0] * (0.401288 * x + 0.650173 * y - 0.051461 * z));
        let g_a = adapt(RGB_D[1] * (-0.250268 * x + 1.204414 * y + 0.045854 * z));
        let b_a = adapt(RGB_D[2] * (-0.002079 * x + 0.048952 * y + 0.953127 * z));
        let a = (11.0 * r_a - 12.0 * g_a + b_a) / 11.0;
        let bb = (r_a + g_a - 2.0 * b_a) / 9.0;
        let u = (20.0 * r_a + 20.0 * g_a + 21.0 * b_a) / 20.0;
        let p2 = (40.0 * r_a + 20.0 * g_a + b_a) / 20.0;
        let hue = (bb.atan2(a).to_degrees() + 360.0) % 360.0;
        let j = 100.0 * (p2 * NBB / AW).powf(C * Z);
        let e_hue = 0.25 * (((if hue < 20.14 { hue + 360.0 } else { hue }).to_radians() + 2.0).cos() + 3.8);
        let t = 50000.0 / 13.0 * e_hue * NC * NBB * a.hypot(bb) / (u + 0.305);
        let chroma = t.powf(0.9) * (1.64 - 0.29f64.powf(N)).powf(0.73) * (j / 100.0).sqrt();
        Self { hue, chroma, tone: lstar_from_y(y) }
    }

    pub(super) fn rgb(&self) -> Rgb {
        solve(self.hue, self.chroma, self.tone)
    }
}

/// Material's HctSolver.solveToInt: the exact colour, or the most chromatic in sRGB.
pub(super) fn solve(hue_degrees: f64, chroma: f64, tone: f64) -> Rgb {
    if chroma < 0.0001 || tone < 0.0001 || tone > 99.9999 {
        return gray(tone);
    }
    let hue = (((hue_degrees % 360.0) + 360.0) % 360.0).to_radians();
    let y = y_from_lstar(tone);
    by_j(hue, chroma, y).unwrap_or_else(|| rgb_of(bisect_to_limit(y, hue)))
}

fn by_j(hue: f64, chroma: f64, y: f64) -> Option<Rgb> {
    let mut j = y.sqrt() * 11.0;
    let t_inner = 1.0 / (1.64 - 0.29f64.powf(N)).powf(0.73);
    let p1 = 0.25 * ((hue + 2.0).cos() + 3.8) * (50000.0 / 13.0) * NC * NBB;
    let (h_sin, h_cos) = hue.sin_cos();
    for round in 0..5 {
        let jn = j / 100.0;
        let alpha = if chroma == 0.0 || j == 0.0 { 0.0 } else { chroma / jn.sqrt() };
        let t = (alpha * t_inner).powf(1.0 / 0.9);
        let p2 = AW * jn.powf(1.0 / C / Z) / NBB;
        let gamma = 23.0 * (p2 + 0.305) * t / (23.0 * p1 + 11.0 * t * h_cos + 108.0 * t * h_sin);
        let (a, b) = (gamma * h_cos, gamma * h_sin);
        let scaled = [
            (460.0 * p2 + 451.0 * a + 288.0 * b) / 1403.0,
            (460.0 * p2 - 891.0 * a - 261.0 * b) / 1403.0,
            (460.0 * p2 - 220.0 * a - 6300.0 * b) / 1403.0,
        ]
        .map(|it| {
            let v = it.abs();
            sign(it) * (27.13 * v / (400.0 - v)).max(0.0).powf(1.0 / 0.42)
        });
        let lin = mul(scaled, &LINRGB_FROM_SCALED);
        if lin.iter().any(|&c| c < 0.0) {
            return None;
        }
        let fnj = K[0] * lin[0] + K[1] * lin[1] + K[2] * lin[2];
        if fnj <= 0.0 {
            return None;
        }
        if round == 4 || (fnj - y).abs() < 0.002 {
            return if lin.iter().any(|&c| c > 100.01) { None } else { Some(rgb_of(lin)) };
        }
        j -= (fnj - y) * j / (2.0 * fnj);
    }
    None
}

fn hue_of(lin: [f64; 3]) -> f64 {
    let s = mul(lin, &SCALED_FROM_LINRGB);
    let (r, g, b) = (adapt_scaled(s[0]), adapt_scaled(s[1]), adapt_scaled(s[2]));
    ((r + g - 2.0 * b) / 9.0).atan2((11.0 * r - 12.0 * g + b) / 11.0)
}

fn radians(a: f64) -> f64 {
    (a + PI * 8.0) % (PI * 2.0)
}

fn cyclic(a: f64, b: f64, c: f64) -> bool {
    radians(b - a) < radians(c - a)
}

fn vertex(y: f64, n: usize) -> Option<[f64; 3]> {
    let p = if n % 4 <= 1 { 0.0 } else { 100.0 };
    let q = if n % 2 == 0 { 0.0 } else { 100.0 };
    let v = if n < 4 {
        [(y - p * K[1] - q * K[2]) / K[0], p, q]
    } else if n < 8 {
        [q, (y - q * K[0] - p * K[2]) / K[1], p]
    } else {
        [p, q, (y - p * K[0] - q * K[1]) / K[2]]
    };
    v.iter().all(|c| (0.0..=100.0).contains(c)).then_some(v)
}

fn lerp3(a: [f64; 3], t: f64, b: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn bisect_to_limit(y: f64, target: f64) -> [f64; 3] {
    let mut left: Option<[f64; 3]> = None;
    let mut right: Option<[f64; 3]> = None;
    let (mut left_hue, mut right_hue, mut uncut) = (0.0, 0.0, true);
    for n in 0..12 {
        let Some(mid) = vertex(y, n) else { continue };
        let mid_hue = hue_of(mid);
        if left.is_none() {
            left = Some(mid);
            right = Some(mid);
            left_hue = mid_hue;
            right_hue = mid_hue;
            continue;
        }
        if uncut || cyclic(left_hue, mid_hue, right_hue) {
            uncut = false;
            if cyclic(left_hue, target, mid_hue) {
                right = Some(mid);
                right_hue = mid_hue;
            } else {
                left = Some(mid);
                left_hue = mid_hue;
            }
        }
    }
    let (Some(mut l), Some(mut r)) = (left, right) else {
        return [y; 3];
    };
    let planes = |i: i32| linear(f64::from(i) + 0.5);
    for axis in 0..3 {
        if l[axis] == r[axis] {
            continue;
        }
        let (mut l_plane, mut r_plane) = if l[axis] < r[axis] {
            ((delinear(l[axis]) - 0.5).floor() as i32, (delinear(r[axis]) - 0.5).ceil() as i32)
        } else {
            ((delinear(l[axis]) - 0.5).ceil() as i32, (delinear(r[axis]) - 0.5).floor() as i32)
        };
        for _ in 0..8 {
            if (r_plane - l_plane).abs() <= 1 {
                break;
            }
            let m_plane = (f64::from(l_plane + r_plane) / 2.0).floor() as i32;
            let mid = lerp3(l, (planes(m_plane) - l[axis]) / (r[axis] - l[axis]), r);
            let mid_hue = hue_of(mid);
            if cyclic(left_hue, target, mid_hue) {
                r = mid;
                r_plane = m_plane;
            } else {
                l = mid;
                left_hue = mid_hue;
                l_plane = m_plane;
            }
        }
    }
    [0, 1, 2].map(|i| (l[i] + r[i]) / 2.0)
}

/// "#rrggbb" seed accent, or `None` for the named accents.
pub(super) fn seed_of(accent: &str) -> Option<Rgb> {
    let hex = accent.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

pub(super) fn hex(rgb: Rgb) -> String {
    format!("#{:06x}", rgb & 0xff_ffff)
}

/// Seed tone moved toward legibility: light primaries against tone 90
/// surfaces, dark against tone 22.
pub(super) fn primary_tone(tone: f64, dark: bool) -> f64 {
    if !dark {
        let mut t = tone.clamp(10.0, 60.0);
        while tone_contrast(t, 90.0) < 4.5 {
            t -= 0.5;
        }
        return t;
    }
    let mut t = (tone + 40.0).clamp(60.0, 95.0);
    while tone_contrast(t, 22.0) < 4.5 || tone_contrast(t, 20.0) < 4.5 {
        t += 0.5;
    }
    t
}

/// The Material roles the app paints with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scheme {
    pub(super) primary: Rgb,
    pub(super) on_primary: Rgb,
    pub(super) primary_container: Rgb,
    pub(super) on_primary_container: Rgb,
    pub(super) secondary_container: Rgb,
    pub(super) on_secondary_container: Rgb,
    pub(super) tertiary: Rgb,
    pub(super) on_tertiary: Rgb,
    pub(super) tertiary_container: Rgb,
    pub(super) on_tertiary_container: Rgb,
    pub(super) surface: Rgb,
    pub(super) on_surface: Rgb,
    pub(super) on_surface_variant: Rgb,
    pub(super) outline: Rgb,
    pub(super) outline_variant: Rgb,
    pub(super) surface_low: Rgb,
    pub(super) surface_high: Rgb,
}

/// Material's Vibrant secondary hue rotation (`SchemeVibrant`): degrees to
/// turn for a seed hue in each band.
fn secondary_turn(hue: f64) -> f64 {
    const HUES: [f64; 9] = [0.0, 41.0, 61.0, 101.0, 131.0, 181.0, 251.0, 301.0, 360.0];
    const TURNS: [f64; 9] = [18.0, 15.0, 10.0, 12.0, 15.0, 18.0, 15.0, 12.0, 12.0];
    let hue = sanitize(hue);
    HUES.windows(2).position(|band| hue >= band[0] && hue < band[1]).map_or(TURNS[8], |index| TURNS[index])
}

fn sanitize(hue: f64) -> f64 {
    hue.rem_euclid(360.0)
}

/// Light and dark schemes from a seed, as Material's TonalSpot (2021 spec)
/// does when the seed has chroma 36 and tone 40. The seed's chroma scales
/// every palette (light primary containers stay at TonalSpot's 36 at most)
/// and its tone sets the primary, which moves only as far as 4.5:1 allows.
pub(super) fn tonal_spot(seed: Hct, dark: bool) -> Scheme {
    let (h, c) = (seed.hue, seed.chroma);
    let k = c / 36.0;
    let palette = |letter: u8| match letter {
        b'P' => (h, c),
        // Secondary turns a little off the seed, as Material's Vibrant
        // scheme does, so it reads as a partner colour, not a paler copy.
        b'S' => (sanitize(h + secondary_turn(h)), (20.0 * k).min(32.0)),
        b'T' => (sanitize(h + 60.0), (28.0 * k).min(40.0)),
        b'N' => (h, (c / 6.0).min(6.0)),
        b'V' => (h, (c * 2.0 / 9.0).min(8.0)),
        _ => (25.0, 84.0),
    };
    let light = primary_tone(seed.tone, false);
    let night = primary_tone(seed.tone, true);
    let primary = if dark { night } else { light };
    let table = if dark { DARK_ROLES } else { LIGHT_ROLES };
    let role = |index: usize| -> Rgb {
        let spec = table.split(' ').nth(index).unwrap_or("N50");
        let letter = spec.as_bytes()[0];
        let tone = match index {
            0 | 19 => primary,
            4 => if dark { light } else { night },
            _ => spec[1..].parse().unwrap_or(50.0),
        };
        let (hue, chroma) = palette(letter);
        // Light primary containers stay as soft as TonalSpot's.
        let chroma = if letter == b'P' && tone >= 70.0 && ![0, 4, 19].contains(&index) { chroma.min(36.0) } else { chroma };
        // Material's 2025 spec lifts the chroma of surface containers a little
        // (TonalSpot: low x1.25, container x1.4, high x1.5), so panels read as
        // the same hue as the accent without tinting the reading page.
        let chroma = if letter == b'N' {
            chroma * match index { 34 => 1.25, 31 => 1.4, 32 => 1.5, _ => 1.0 }
        } else {
            chroma
        };
        solve(hue, chroma, tone)
    };
    Scheme {
        primary: role(0),
        on_primary: role(1),
        primary_container: role(2),
        on_primary_container: role(3),
        secondary_container: role(7),
        on_secondary_container: role(8),
        tertiary: role(9),
        on_tertiary: role(10),
        tertiary_container: role(11),
        on_tertiary_container: role(12),
        surface: role(15),
        on_surface: role(16),
        on_surface_variant: role(18),
        outline: role(26),
        outline_variant: role(27),
        surface_low: role(34),
        surface_high: role(32),
    }
}

// Role order of Compose's ColorScheme; palette letter and tone per role (TonalSpot, contrast 0).
const LIGHT_ROLES: &str = "P40 P100 P90 P30 P80 S40 S100 S90 S30 T40 T100 T90 T30 N98 N10 N98 N10 V90 V30 P40 N20 N95 E40 E100 E90 E30 V50 V80 N0 N98 N87 N94 N92 N90 N96 N100 P90 P80 P10 P30 S90 S80 S10 S30 T90 T80 T10 T30";
const DARK_ROLES: &str = "P80 P20 P30 P90 P40 S80 S20 S30 S90 T80 T20 T30 T90 N6 N90 N6 N90 V30 V80 P80 N90 N20 E80 E20 E30 E90 V60 V30 N0 N24 N6 N12 N17 N22 N10 N4 P90 P80 P10 P30 S90 S80 S10 S30 T90 T80 T10 T30";

// ── Compose colour helpers: Oklab lerp and WCAG luminance ──────────────────

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn unit(rgb: Rgb) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from((rgb >> shift) & 255) / 255.0)
}

fn pack(c: [f64; 3]) -> Rgb {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (byte(c[0]) << 16) | (byte(c[1]) << 8) | byte(c[2])
}

fn oklab(rgb: Rgb) -> [f64; 3] {
    let [r, g, b] = unit(rgb).map(srgb_to_linear);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

fn from_oklab([l, a, b]: [f64; 3]) -> Rgb {
    let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m_ = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s_ = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    pack([
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    ]
    .map(linear_to_srgb))
}

/// Compose's `lerp(Color, Color, t)`, which mixes in Oklab.
pub(super) fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let (x, y) = (oklab(a), oklab(b));
    from_oklab([0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * t))
}

pub(super) fn luminance(rgb: Rgb) -> f64 {
    let [r, g, b] = unit(rgb).map(srgb_to_linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub(super) fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

const WHITE: Rgb = 0xffffff;
const BLACK: Rgb = 0x000000;

/// Android's `keepSeedReadable`: primary and on-primary at 4.5:1 after the
/// paper tint.
fn keep_readable(scheme: Scheme, dark: bool) -> Scheme {
    let surfaces = [scheme.surface, scheme.surface_low, scheme.surface_high];
    let mut primary = scheme.primary;
    let hct = Hct::of(primary);
    let mut tone = hct.tone;
    while surfaces.iter().any(|&s| contrast(primary, s) < 4.5) && (1.0..=99.0).contains(&tone) {
        tone += if dark { 1.0 } else { -1.0 };
        primary = solve(hct.hue, hct.chroma, tone);
    }
    let on_primary = if contrast(scheme.on_primary, primary) >= 4.5 {
        scheme.on_primary
    } else if contrast(WHITE, primary) >= contrast(0x111111, primary) {
        WHITE
    } else {
        0x111111
    };
    Scheme { primary, on_primary, ..scheme }
}

/// The colours a seed gives on screen.
pub(super) fn colors(seed: Rgb, dark: bool) -> Scheme {
    // Material 3 TonalSpot as specified: near-neutral surfaces (chroma 6 at
    // tones 98/96/92 in light, 6/10/17 in dark) and the colour in the
    // primary roles, so pages stay calm and the accent carries the hue.
    keep_readable(tonal_spot(Hct::of(seed), dark), dark)
}

/// A palette role (the names `appearance.rs` uses) as "#rrggbb".
pub(super) fn role(seed: Rgb, dark: bool, role: &str) -> Option<String> {
    thread_local! {
        static LAST: std::cell::Cell<Option<(Rgb, bool, Scheme)>> = const { std::cell::Cell::new(None) };
    }
    let s = LAST.with(|last| match last.get() {
        Some((known, mode, scheme)) if known == seed && mode == dark => scheme,
        _ => {
            let scheme = colors(seed, dark);
            last.set(Some((seed, dark, scheme)));
            scheme
        }
    });
    Some(hex(match role {
        "surface" => s.surface,
        "surface-low" => s.surface_low,
        "surface-high" => s.surface_high,
        "outline" => s.outline_variant,
        "text" => s.on_surface,
        "muted" => s.on_surface_variant,
        "primary" => s.primary,
        "on-primary" => s.on_primary,
        "primary-container" => s.primary_container,
        "on-primary-container" => s.on_primary_container,
        "secondary-container" => s.secondary_container,
        "on-secondary-container" => s.on_secondary_container,
        "tertiary" => s.tertiary,
        "on-tertiary" => s.on_tertiary,
        "tertiary-container" => s.tertiary_container,
        "on-tertiary-container" => s.on_tertiary_container,
        _ => return None,
    }))
}

/// Seeds offered as one-tap starting points, as Android: the built-in
/// accents, then a few more hues.
pub(super) const SUGGESTED: [&str; 9] =
    ["#386aaf", "#7255a5", "#a34569", "#996300", "#386a57", "#00696e", "#b3261e", "#6750a4", "#5b6300"];

/// A seed near a colour, at the tone Material uses for light primaries.
pub(super) fn near(rgb: Rgb) -> Rgb {
    let hct = Hct::of(rgb);
    solve(hct.hue, hct.chroma.max(16.0), 40.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn hct_round_trips_srgb() {
        for rgb in [0x6750a4, 0x386aaf, 0xb3261e, 0x00696e, 0xffffff, 0x000000, 0x808080, 0xff0000, 0x00ff00, 0x0000ff] {
            let hct = Hct::of(rgb);
            let back = solve(hct.hue, hct.chroma, hct.tone);
            let diff = [16, 8, 0].map(|s| ((rgb >> s) & 255) as i32 - ((back >> s) & 255) as i32);
            assert!(diff.iter().all(|d| d.abs() <= 1), "{rgb:06x} -> {back:06x} ({hct:?})");
        }
    }

    #[test]
    fn hct_matches_material_reference_values() {
        // Values from Material Color Utilities (materialyoucolor).
        let hct = Hct::of(0x6750a4);
        assert!(close(hct.hue, 298.981, 0.01) && close(hct.chroma, 47.857, 0.01) && close(hct.tone, 40.083, 0.01), "{hct:?}");
        let red = Hct::of(0xff0000);
        assert!(close(red.hue, 27.408, 0.01) && close(red.chroma, 113.358, 0.01) && close(red.tone, 53.233, 0.01), "{red:?}");
        for (hue, chroma, tone, expected) in [
            (282.8, 200.0, 50.0, 0x5a64ff),
            (30.0, 100.0, 90.0, 0xffdad3),
            (250.0, 36.0, 40.0, 0x31628d),
            (120.0, 3.0, 98.0, 0xfcf9f3),
            (90.0, 40.0, 40.0, 0x755b00),
            (200.0, 120.0, 70.0, 0x00bec3),
        ] {
            assert_eq!(solve(hue, chroma, tone), expected, "{hue} {chroma} {tone}");
        }
    }

    #[test]
    fn tonal_spot_palettes_follow_android_rules() {
        // A seed with chroma 36: TonalSpot surfaces, a Vibrant-turned secondary (20 at +18°) and tertiary 28 at +60°.
        let seed = Hct { hue: 250.0, chroma: 36.0, tone: 40.0 };
        let light = tonal_spot(seed, false);
        assert_eq!(light.surface, solve(250.0, 6.0, 98.0));
        assert_eq!(light.surface_low, solve(250.0, 7.5, 96.0));
        assert_eq!(light.surface_high, solve(250.0, 9.0, 92.0));
        assert_eq!(light.primary_container, solve(250.0, 36.0, 90.0));
        assert_eq!(light.secondary_container, solve(268.0, 20.0, 90.0));
        assert_eq!(light.tertiary, solve(310.0, 28.0, 40.0));
        assert_eq!(light.outline_variant, solve(250.0, 8.0, 80.0));
        let dark = tonal_spot(seed, true);
        assert_eq!(dark.surface, solve(250.0, 6.0, 6.0));
        assert_eq!(dark.surface_high, solve(250.0, 9.0, 17.0));
        assert_eq!(dark.on_surface_variant, solve(250.0, 8.0, 80.0));
        // High chroma: secondary at most 32, tertiary 40, neutral 6, variant 8, light containers 36.
        let vivid = tonal_spot(Hct { hue: 30.0, chroma: 100.0, tone: 50.0 }, false);
        assert_eq!(vivid.secondary_container, solve(48.0, 32.0, 90.0));
        assert_eq!(vivid.tertiary, solve(90.0, 40.0, 40.0));
        assert_eq!(vivid.surface, solve(30.0, 6.0, 98.0));
        assert_eq!(vivid.outline_variant, solve(30.0, 8.0, 80.0));
        assert_eq!(vivid.primary_container, solve(30.0, 36.0, 90.0));
        // Low chroma scales: C/6 neutral, 2C/9 neutral variant, 20C/36 secondary.
        let soft = tonal_spot(Hct { hue: 120.0, chroma: 18.0, tone: 40.0 }, false);
        assert_eq!(soft.surface, solve(120.0, 3.0, 98.0));
        assert_eq!(soft.outline_variant, solve(120.0, 4.0, 80.0));
        assert_eq!(soft.secondary_container, solve(132.0, 10.0, 90.0));
        assert_eq!(soft.tertiary, solve(180.0, 14.0, 40.0));
    }

    #[test]
    fn primary_tone_reaches_four_point_five_to_one() {
        for tone in [0.0, 10.0, 25.0, 40.0, 50.0, 60.0, 75.0, 90.0, 100.0] {
            let light = primary_tone(tone, false);
            assert!(tone_contrast(light, 90.0) >= 4.5, "light {tone} -> {light}");
            assert!(light <= 60.0 && light <= tone.max(10.0));
            let dark = primary_tone(tone, true);
            assert!(tone_contrast(dark, 22.0) >= 4.5 && tone_contrast(dark, 20.0) >= 4.5, "dark {tone} -> {dark}");
            assert!(dark >= 60.0);
        }
        // A seed that is already legible keeps its tone.
        assert_eq!(primary_tone(40.0, false), 40.0);
        assert_eq!(primary_tone(40.0, true), 80.0);
    }

    #[test]
    fn every_suggested_seed_is_readable_in_both_themes() {
        for seed in SUGGESTED.iter().map(|hex| seed_of(hex).unwrap()).chain([0xffff00, 0x00ffff, 0xffffff, 0x101010, 0x7fff00]) {
            for dark in [false, true] {
                let s = colors(seed, dark);
                for surface in [s.surface, s.surface_low, s.surface_high] {
                    assert!(contrast(s.primary, surface) >= 4.5, "{seed:06x} dark={dark} primary");
                    assert!(contrast(s.on_surface, surface) >= 4.5, "{seed:06x} dark={dark} text");
                    assert!(contrast(s.on_surface_variant, surface) >= 4.5, "{seed:06x} dark={dark} muted");
                }
                assert!(contrast(s.on_primary, s.primary) >= 4.5, "{seed:06x} dark={dark} on-primary");
                assert!(contrast(s.on_primary_container, s.primary_container) >= 4.5, "{seed:06x} dark={dark} container");
            }
        }
    }

    #[test]
    fn oklab_mix_matches_compose() {
        assert_eq!(mix(0xff0000, 0x0000ff, 0.0), 0xff0000);
        assert_eq!(mix(0xff0000, 0x0000ff, 1.0), 0x0000ff);
        // Oklab mid-grey of black and white is lighter than the sRGB midpoint.
        let grey = mix(0x000000, 0xffffff, 0.5);
        assert!((grey >> 16) & 255 > 0x60 && (grey >> 16) & 255 < 0x66, "{grey:06x}");
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(seed_of("#386aaf"), Some(0x386aaf));
        assert_eq!(seed_of("#38AAFF"), Some(0x38aaff));
        assert_eq!(seed_of("blue"), None);
        assert_eq!(seed_of("#12345"), None);
        assert_eq!(seed_of("#12345g"), None);
        assert_eq!(hex(0x0a0b0c), "#0a0b0c");
    }
}
