//! GTK's document properties card, drawn as one picture at the top of Read:
//! a bordered, rounded panel in the low surface with the title and
//! subtitle, a rule, then each field as a small-caps key and its value,
//! tags and aliases as pills.

use objc2::rc::Retained;
use objc2_app_kit::{
    NSAttributedStringNSExtendedStringDrawing, NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSKernAttributeName, NSStringDrawingOptions,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString};

use crate::chrome::manrope;
use crate::properties::Properties;
use crate::style::Ink;

/// GTK's card: 15.5-point text, 14 by 18 padding, a 16-point radius.
const SIZE: f64 = 15.5;
const PAD: (f64, f64) = (18.0, 14.0);
const RADIUS: f64 = 16.0;

struct Colors {
    fill: Retained<NSColor>,
    line: Retained<NSColor>,
    text: Retained<NSColor>,
    muted: Retained<NSColor>,
    badge: Retained<NSColor>,
    on_badge: Retained<NSColor>,
    subtle: Retained<NSColor>,
}

fn styled(text: &str, font: &NSFont, color: &NSColor, kern: f64) -> Retained<NSAttributedString> {
    let kern = NSNumber::new_f64(kern);
    let keys: [&NSString; 3] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSKernAttributeName] };
    let values: [&objc2::runtime::AnyObject; 3] = [font, color, &kern];
    let attributes = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) }
}

fn options() -> NSStringDrawingOptions {
    NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::UsesFontLeading
}

/// `text`'s height when wrapped to `width`.
fn height(text: &NSAttributedString, width: f64) -> f64 {
    text.boundingRectWithSize_options_context(NSSize::new(width, 1.0e6), options(), None).size.height.ceil()
}

/// One piece of the card, placed from its top-left.
enum Piece {
    Text { text: Retained<NSAttributedString>, at: NSRect },
    Rule(f64),
    Badge { text: Retained<NSAttributedString>, at: NSRect, subtle: bool },
}

/// Lay the card out `width` wide: its pieces and height.
fn layout(properties: &Properties, colors: &Colors, width: f64) -> (Vec<Piece>, f64) {
    let inner = width - 2.0 * PAD.0;
    let mut pieces = Vec::new();
    let mut y = PAD.1;
    let heading = properties.title.is_some() || properties.subtitle.is_some();
    if let Some(title) = &properties.title {
        let text = styled(title, &manrope(SIZE * 1.18, 750.0), &colors.text, 0.0);
        let h = height(&text, inner);
        pieces.push(Piece::Text { text, at: NSRect::new(NSPoint::new(PAD.0, y), NSSize::new(inner, h)) });
        y += h + 3.0;
    }
    if let Some(subtitle) = &properties.subtitle {
        let text = styled(subtitle, &manrope(SIZE * 0.95, 400.0), &colors.muted, 0.0);
        let h = height(&text, inner);
        pieces.push(Piece::Text { text, at: NSRect::new(NSPoint::new(PAD.0, y), NSSize::new(inner, h)) });
        y += h + 3.0;
    }
    if heading {
        y -= 3.0;
    }
    let value_font = manrope(SIZE, 400.0);
    let label_font = manrope(SIZE * 0.82, 650.0);
    let badge_font = manrope(SIZE * 0.86, 600.0);
    let subtle_font = manrope(SIZE * 0.86, 500.0);
    enum Value<'a> {
        Text(String),
        Badges(&'a [String], bool),
    }
    let rows: Vec<(&str, Value)> = [
        (!properties.authors.is_empty()).then(|| ("Author", Value::Text(properties.authors.join(", ")))),
        properties.date.clone().map(|date| ("Date", Value::Text(date))),
        properties.description.clone().map(|text| ("Description", Value::Text(text))),
        (!properties.tags.is_empty()).then(|| ("Tags", Value::Badges(&properties.tags, false))),
        (!properties.aliases.is_empty()).then(|| ("Aliases", Value::Badges(&properties.aliases, true))),
    ]
    .into_iter()
    .flatten()
    .collect();
    if rows.is_empty() {
        return (pieces, y + PAD.1);
    }
    if heading {
        // The heading's 10-point foot and its rule, then the card's gap.
        y += 10.0;
        pieces.push(Piece::Rule(y));
        y += 1.0 + 10.0;
    }
    let labels: Vec<Retained<NSAttributedString>> =
        rows.iter().map(|(name, _)| styled(&name.to_uppercase(), &label_font, &colors.muted, SIZE * 0.82 * 0.03)).collect();
    let column = labels.iter().map(|label| label.size().width.ceil()).fold(76.0, f64::max) + 10.0;
    let room = (inner - column).max(40.0);
    let line = value_font.ascender() - value_font.descender() + value_font.leading();
    for ((_, value), label) in rows.iter().zip(labels) {
        let label_height = label.size().height;
        let top = y;
        let used = match value {
            Value::Text(text) => {
                let text = styled(text, &value_font, &colors.text, 0.0);
                let h = height(&text, room);
                pieces.push(Piece::Text { text, at: NSRect::new(NSPoint::new(PAD.0 + column, y), NSSize::new(room, h)) });
                h
            }
            Value::Badges(items, subtle) => {
                let font = if *subtle { &subtle_font } else { &badge_font };
                let color = if *subtle { &colors.muted } else { &colors.on_badge };
                let (mut x, mut row_top) = (0.0, y);
                let mut tall: f64 = 0.0;
                for item in items.iter() {
                    let text = styled(item, font, color, 0.0);
                    let size = text.size();
                    let (w, h) = ((size.width + 20.0).ceil().min(room), (size.height + 4.0).ceil());
                    if x > 0.0 && x + w > room {
                        x = 0.0;
                        row_top += tall + 6.0;
                    }
                    pieces.push(Piece::Badge { text, at: NSRect::new(NSPoint::new(PAD.0 + column + x, row_top), NSSize::new(w, h)), subtle: *subtle });
                    x += w + 6.0;
                    tall = tall.max(h);
                }
                row_top + tall - y
            }
        };
        // The key sits on the value's first line.
        let first = match value {
            Value::Text(_) => line,
            Value::Badges(..) => used.min(line + 4.0),
        };
        let label_top = top + ((first - label_height) / 2.0).max(0.0);
        pieces.push(Piece::Text { text: label, at: NSRect::new(NSPoint::new(PAD.0, label_top), NSSize::new(column, label_height)) });
        y = top + used.max(label_height) + 8.0;
    }
    (pieces, y - 8.0 + PAD.1)
}

/// The card for `properties`, `width` wide, as a picture for the page.
pub fn card(properties: &Properties, ink: &Ink, width: f64) -> Retained<NSAttributedString> {
    let width = width.max(160.0).floor();
    let colors = Colors {
        fill: ink.frame.clone(),
        line: ink.line.clone(),
        text: ink.text.clone(),
        muted: ink.muted.clone(),
        badge: ink.container.clone(),
        on_badge: ink.on_container.clone(),
        subtle: ink.raised.clone(),
    };
    let (pieces, tall) = layout(properties, &colors, width);
    let tall = tall.ceil();
    crate::steps::picture(NSSize::new(width, tall), 0.0, move || {
        let frame = NSRect::new(NSPoint::new(0.5, 0.5), NSSize::new(width - 1.0, tall - 1.0));
        let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, RADIUS, RADIUS);
        colors.fill.setFill();
        path.fill();
        path.setLineWidth(1.0);
        colors.line.setStroke();
        path.stroke();
        for piece in &pieces {
            match piece {
                Piece::Text { text, at } => text.drawWithRect_options_context(*at, options(), None),
                Piece::Rule(y) => {
                    colors.line.colorWithAlphaComponent(0.65).setFill();
                    NSBezierPath::fillRect(NSRect::new(NSPoint::new(PAD.0, *y), NSSize::new(width - 2.0 * PAD.0, 1.0)));
                }
                Piece::Badge { text, at, subtle } => {
                    let radius = at.size.height / 2.0;
                    (if *subtle { &colors.subtle } else { &colors.badge }).setFill();
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(*at, radius, radius).fill();
                    let size = text.size();
                    let inside = NSRect::new(
                        NSPoint::new(at.origin.x + 10.0, at.origin.y + (at.size.height - size.height) / 2.0),
                        NSSize::new(at.size.width - 20.0, size.height),
                    );
                    text.drawWithRect_options_context(inside, options() | NSStringDrawingOptions::TruncatesLastVisibleLine, None);
                }
            }
        }
    })
}
