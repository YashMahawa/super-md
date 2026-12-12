//! Attributed text for the three modes, built from the shared document model.

use std::path::Path;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringAttachmentConveniences, NSBackgroundColorAttributeName, NSColor, NSFont,
    NSFontAttributeName, NSFontWeightBold, NSFontWeightSemibold,
    NSForegroundColorAttributeName, NSImage, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSStrikethroughStyleAttributeName, NSTextAlignment, NSTextAttachment, NSTextBlock, NSTextBlockDimension, NSTextBlockLayer,
    NSTextBlockValueType, NSTextTab, NSTextTable, NSTextTableBlock, NSTextTableLayoutAlgorithm,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSDictionary, NSMutableAttributedString, NSNumber, NSPoint, NSRect,
    NSRectEdge, NSSize, NSString,
};
use serde_json::Value;
use smd_document::{Block, BlockKind, FormulaImage, Run, RunKind, BOLD, ITALIC, KBD, STRIKE, SUB, SUP};

thread_local! {
    static READING: std::cell::Cell<f64> = const { std::cell::Cell::new(80.0 / 3.0) };
}

/// The reading size in points: GTK's, 80/3 at a 900-point-tall screen and
/// following the screen's height from 0.85 to 2 times that.
pub fn body() -> f64 {
    READING.with(std::cell::Cell::get)
}

/// Size the reading text for a screen `height` points tall.
pub fn fit_screen(height: f64) {
    READING.with(|body| body.set(crate::chrome_layout::reading_size(height)));
}

/// GTK's line height for running text, in ems.
const LEADING: f64 = 1.65;

/// Table cells and code blocks, as the GTK app pads them.
const CELL_PAD: (f64, f64) = (12.0, 8.0);
const CODE_PAD: (f64, f64) = (18.0, 14.0);

fn heading_size(level: u8) -> f64 {
    body() * crate::chrome_layout::heading(level).0
}

/// The colours a page is painted in: the chosen palette's, or macOS's own
/// (which follow the system's light and dark) for the System accent.
pub struct Ink {
    pub dark: bool,
    pub paper: Retained<NSColor>,
    /// The window around the page.
    pub frame: Retained<NSColor>,
    pub text: Retained<NSColor>,
    /// The text colour as RGB, for formulas drawn as pictures.
    pub text_rgb: [u8; 3],
    pub muted: Retained<NSColor>,
    pub faint: Retained<NSColor>,
    pub accent: Retained<NSColor>,
    /// Text on the accent (a deck's Next button).
    pub on_accent: Retained<NSColor>,
    /// The secondary container (the chosen tab, the zoom percentage) and
    /// its text.
    pub tonal: Retained<NSColor>,
    pub on_tonal: Retained<NSColor>,
    /// The primary container (a properties card's tags) and its text.
    pub container: Retained<NSColor>,
    pub on_container: Retained<NSColor>,
    pub line: Retained<NSColor>,
    /// Table headers: the raised surface.
    pub raised: Retained<NSColor>,
    /// Code blocks and inline code.
    pub code: Retained<NSColor>,
    /// The page figures are recoloured for.
    pub media: crate::visual::Look,
}

fn color(rgb: u32) -> Retained<NSColor> {
    let [r, g, b] = crate::theme::rgb(rgb).map(|c| f64::from(c) / 255.0);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
}

impl Ink {
    pub fn new(value: &Value, scheme: &str) -> Self {
        let role = |name: &str| crate::theme::role(value, scheme, name);
        let dark = scheme != "light";
        let text_rgb = role("text").map(crate::theme::rgb).unwrap_or(if dark { [236, 236, 236] } else { [28, 28, 30] });
        let pick = |name: &str, system: fn() -> Retained<NSColor>| role(name).map(color).unwrap_or_else(system);
        Self {
            dark,
            paper: pick("surface", NSColor::textBackgroundColor),
            frame: pick("surface-low", NSColor::windowBackgroundColor),
            text: pick("text", NSColor::textColor),
            text_rgb,
            muted: pick("muted", NSColor::secondaryLabelColor),
            faint: role("muted").map(|rgb| color(rgb).colorWithAlphaComponent(0.55)).unwrap_or_else(NSColor::tertiaryLabelColor),
            accent: pick("primary", NSColor::controlAccentColor),
            on_accent: pick("on-primary", NSColor::whiteColor),
            tonal: role("secondary-container")
                .map(color)
                .unwrap_or_else(|| NSColor::controlAccentColor().colorWithAlphaComponent(0.22)),
            on_tonal: pick("on-secondary-container", NSColor::textColor),
            container: role("primary-container")
                .map(color)
                .unwrap_or_else(|| NSColor::controlAccentColor().colorWithAlphaComponent(0.3)),
            on_container: pick("on-primary-container", NSColor::textColor),
            line: pick("outline", NSColor::separatorColor),
            raised: role("surface-high").map(color).unwrap_or_else(|| NSColor::textColor().colorWithAlphaComponent(0.07)),
            code: crate::theme::code_background(value, scheme)
                .map(color)
                .unwrap_or_else(|| NSColor::textColor().colorWithAlphaComponent(0.055)),
            // macOS's own page and accent for the System accent.
            media: crate::visual::Look::new(
                role("surface").map(crate::theme::rgb).unwrap_or(if dark { [30, 30, 30] } else { [255, 255, 255] }),
                role("primary").map(crate::theme::rgb).unwrap_or(if dark { [10, 132, 255] } else { [0, 122, 255] }),
                dark,
            ),
        }
    }
}

/// What Read needs besides the note: the screen, colours, the note's folder
/// (for pictures) and the width text can take.
pub struct Page<'a> {
    pub scale: f64,
    pub ink: &'a Ink,
    pub folder: Option<&'a Path>,
    pub width: f64,
    /// Where step decks keep their place; without it a deck lists every
    /// step (a nested reader, an export).
    pub steps: Option<&'a crate::steps::Steps>,
}

struct Look {
    font: Retained<NSFont>,
    color: Retained<NSColor>,
    paragraph: Retained<NSMutableParagraphStyle>,
    strike: bool,
    shade: Option<Retained<NSColor>>,
}

/// The line height multiple that makes a line of text at `size` take
/// `ems` of it (CSS's line-height), from Manrope's natural line.
fn line_multiple(size: f64, ems: f64) -> f64 {
    let face = crate::reading::face(size, 400.0);
    let natural = face.ascender() - face.descender() + face.leading();
    if natural <= 0.0 { ems } else { ems * size / natural }
}

fn paragraph(before: f64, after: f64, indent: f64, line: f64) -> Retained<NSMutableParagraphStyle> {
    let style = NSMutableParagraphStyle::new();
    style.setParagraphSpacingBefore(before);
    style.setParagraphSpacing(after);
    style.setFirstLineHeadIndent(indent);
    style.setHeadIndent(indent);
    style.setLineHeightMultiple(line);
    style
}

/// Manrope for text and JetBrains Mono for code, as GTK reads; bold is
/// 700, and 800 at a first heading's size.
fn font(size: f64, bold: bool, italic: bool, mono: bool) -> Retained<NSFont> {
    let weight = match bold {
        true if size >= body() * 1.9 => 800.0,
        true => 700.0,
        false => 400.0,
    };
    let base = if mono { crate::chrome::mono(size * 0.9, weight) } else { crate::reading::face(size, weight) };
    if italic && !mono {
        let manager = objc2_app_kit::NSFontManager::sharedFontManager(objc2::MainThreadMarker::new().expect("main thread"));
        manager.convertFont_toHaveTrait(&base, objc2_app_kit::NSFontTraitMask::ItalicFontMask)
    } else {
        base
    }
}

fn append(target: &NSMutableAttributedString, text: &str, look: &Look) {
    if text.is_empty() {
        return;
    }
    let mut keys: Vec<&NSString> = unsafe { vec![NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
    let mut values: Vec<&AnyObject> = vec![&look.font, &look.color, &look.paragraph];
    let strike = NSNumber::new_i32(1);
    if look.strike {
        keys.push(unsafe { NSStrikethroughStyleAttributeName });
        values.push(&strike);
    }
    if let Some(shade) = &look.shade {
        keys.push(unsafe { NSBackgroundColorAttributeName });
        values.push(shade);
    }
    let attributes = NSDictionary::from_slices(&keys, &values);
    let piece = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
    target.appendAttributedString(&piece);
}

/// A deck's introduction in the secondary colour (GTK `.step-cards-intro`).
fn quiet(text: &NSMutableAttributedString, color: &NSColor) {
    let length = text.length();
    if length > 0 {
        unsafe {
            text.addAttribute_value_range(NSForegroundColorAttributeName, color, objc2_foundation::NSRange::new(0, length));
        }
    }
}

/// An attachment (a picture or formula) carrying the paragraph's style, so
/// it stays inside its table cell or code block.
fn append_attachment(target: &NSMutableAttributedString, attachment: &NSAttributedString, paragraph: &NSMutableParagraphStyle) {
    let piece = NSMutableAttributedString::new();
    piece.appendAttributedString(attachment);
    let length = piece.length();
    unsafe {
        piece.addAttribute_value_range(
            NSParagraphStyleAttributeName,
            paragraph as &AnyObject,
            objc2_foundation::NSRange::new(0, length),
        );
    }
    target.appendAttributedString(&piece);
}

/// Pad every side of a text block: `x` left and right, `y` top and bottom.
fn pad(block: &NSTextBlock, x: f64, y: f64) {
    let absolute = NSTextBlockValueType::AbsoluteValueType;
    for (edge, width) in [(NSRectEdge::MinX, x), (NSRectEdge::MaxX, x), (NSRectEdge::MinY, y), (NSRectEdge::MaxY, y)] {
        block.setWidth_type_forLayer_edge(width, absolute, NSTextBlockLayer::Padding, edge);
    }
}

/// Margins sit outside a block's border and fill. AppKit ignores a table's
/// own margins, so tables carry them on their cells.
fn margin(block: &NSTextBlock, left: f64, top: f64, bottom: f64) {
    let absolute = NSTextBlockValueType::AbsoluteValueType;
    block.setWidth_type_forLayer_edge(left, absolute, NSTextBlockLayer::Margin, NSRectEdge::MinX);
    block.setWidth_type_forLayer_edge(top, absolute, NSTextBlockLayer::Margin, NSRectEdge::MinY);
    block.setWidth_type_forLayer_edge(bottom, absolute, NSTextBlockLayer::Margin, NSRectEdge::MaxY);
}

fn in_block(style: &NSMutableParagraphStyle, block: Retained<NSTextBlock>) {
    style.setTextBlocks(&NSArray::from_retained_slice(&[block]));
}

/// Formulas typeset ahead, found by their TeX and display style, so a
/// block Read skips (a folded callout, a closed `<details>`, a callout's
/// title) never shifts the formulas after it onto the wrong runs.
struct Formulas(std::collections::HashMap<(String, bool), FormulaImage>);

impl Formulas {
    fn new(snippets: &[smd_document::MathSnippet], images: Vec<Option<FormulaImage>>) -> Self {
        let pairs = snippets.iter().zip(images).filter_map(|(snippet, image)| Some(((snippet.tex.clone(), snippet.display), image?)));
        Self(pairs.collect())
    }

    fn get(&self, run: &Run) -> Option<&FormulaImage> {
        self.0.get(&(run.text.clone(), run.kind == RunKind::DisplayMath))
    }
}

struct Writer<'a> {
    out: Retained<NSMutableAttributedString>,
    page: &'a Page<'a>,
    formulas: Formulas,
    /// Tallest a figure may be (step cards keep theirs shorter, as GTK).
    max_height: f64,
    /// The presenter: one deck, full screen.
    presenting: bool,
    /// The callout the blocks being written sit in: its panel and accent.
    callout: Option<(Retained<NSTextBlock>, Retained<NSColor>)>,
    /// The open callout's fold: its number and whether it is open.
    fold: Option<(usize, bool)>,
    /// `<img width height>` of the paragraph being written.
    sizes: Vec<smd_document::html::ImageSize>,
    /// Text put before the next paragraph's runs (a summary's chevron).
    prefix: Option<&'static str>,
}

/// GTK's tallest picture in the page and in a step card.
const PAGE_FIGURE: f64 = 950.0;
const CARD_FIGURE: f64 = 360.0;
/// A step card's padding (GTK `.step-cards`) and border.
const CARD_PAD: (f64, f64) = (26.0, 16.0);

impl Writer<'_> {
    /// One paragraph's runs. `bold` makes every run bold (headings, table
    /// headers); `room` is the width a picture may take.
    fn runs(&mut self, runs: &[Run], size: f64, para: &Retained<NSMutableParagraphStyle>, bold: bool, quiet: bool, room: f64) {
        let ink = self.page.ink;
        let sizes = std::mem::take(&mut self.sizes);
        for (number, run) in runs.iter().enumerate() {
            let code = run.kind == RunKind::Code;
            // <sub>/<sup>: three quarters the size, lowered or raised.
            let script = run.marks & (SUB | SUP) != 0;
            let size_here = if script { size * 0.75 } else { size };
            let size = size_here;
            let math = matches!(run.kind, RunKind::Math | RunKind::DisplayMath);
            let look = Look {
                font: font(size, bold || run.marks & BOLD != 0, run.marks & ITALIC != 0, code || math),
                color: if run.target.is_some() && run.kind != RunKind::Image {
                    ink.accent.clone()
                } else if quiet {
                    ink.muted.clone()
                } else {
                    ink.text.clone()
                },
                paragraph: para.clone(),
                strike: run.marks & STRIKE != 0,
                shade: code.then(|| ink.code.clone()),
            };
            if math {
                let image = self.formulas.get(run);
                if let Some(picture) = image.and_then(|image| crate::math::attachment(image, size, self.page.scale, ink.text_rgb)).map(|picture| labelled(&picture, run.text.trim())) {
                    if let (RunKind::DisplayMath, Some(tag)) = (run.kind, run.tag.as_deref()) {
                        // GTK's numbered equation: the formula centred on the
                        // line, its number ("(3)") at the right margin.
                        append(&self.out, "\n", &look);
                        let line = objc2_foundation::NSMutableCopying::mutableCopy(&**para);
                        let tabs = [
                            unsafe { NSTextTab::initWithTextAlignment_location_options(NSTextTab::alloc(), NSTextAlignment::Center, room / 2.0, &NSDictionary::new()) },
                            unsafe { NSTextTab::initWithTextAlignment_location_options(NSTextTab::alloc(), NSTextAlignment::Right, room - 16.0, &NSDictionary::new()) },
                        ];
                        line.setTabStops(Some(&NSArray::from_retained_slice(&tabs)));
                        // Tabs place the formula and its number: no centring, no indent.
                        line.setAlignment(NSTextAlignment::Left);
                        line.setFirstLineHeadIndent(0.0);
                        line.setHeadIndent(0.0);
                        let tabbed = Look { paragraph: line.clone(), ..look };
                        append(&self.out, "\t", &tabbed);
                        append_attachment(&self.out, &picture, &line);
                        append(&self.out, &format!("\t{tag}\n"), &Look { color: ink.muted.clone(), font: font(size, false, false, false), ..tabbed });
                        continue;
                    }
                    if run.kind == RunKind::DisplayMath {
                        // Centred on its own line, as GTK sets a display formula.
                        append(&self.out, "\n", &look);
                        let centred = objc2_foundation::NSMutableCopying::mutableCopy(&**para);
                        centred.setAlignment(NSTextAlignment::Center);
                        append_attachment(&self.out, &picture, &centred);
                        append(&self.out, "\n", &Look { paragraph: centred, ..look });
                        continue;
                    }
                    append_attachment(&self.out, &picture, para);
                    continue;
                }
            }
            if run.kind == RunKind::Image {
                // A YouTube thumbnail is GTK's card (title, play button).
                let card = run
                    .target
                    .as_deref()
                    .and_then(smd_document::editing::youtube_thumbnail_id)
                    .and_then(|id| crate::youtube::card(id, &run.text, room));
                // <img width>: at most that wide, times the reading scale.
                let html = sizes.iter().find(|found| found.run == number).and_then(|found| found.width);
                let room = html.map_or(room, |width| room.min(f64::from(width) * body() / (80.0 / 3.0)));
                if let Some(picture) = card.or_else(|| run.target.as_deref().and_then(|target| self.picture(target, room))) {
                    // VoiceOver reads the alt text.
                    let alt = if run.text.trim().is_empty() { "Picture" } else { run.text.trim() };
                    append_attachment(&self.out, &labelled(&picture, alt), para);
                    continue;
                }
                let alt = if run.text.is_empty() { "picture" } else { run.text.as_str() };
                append(&self.out, &format!("[{alt}]"), &Look { color: ink.muted.clone(), ..look });
                continue;
            }
            let start = self.out.length();
            append(&self.out, &run.text, &look);
            if let Some(target) = run.target.as_deref().filter(|_| run.kind != RunKind::Image) {
                link(&self.out, start, target);
            }
            if script {
                let rise = if run.marks & SUP != 0 { 0.4 * size } else { -0.2 * size };
                let range = objc2_foundation::NSRange::new(start, self.out.length() - start);
                unsafe { self.out.addAttribute_value_range(objc2_app_kit::NSBaselineOffsetAttributeName, &NSNumber::new_f64(rise), range) };
            }
            let _ = KBD;
        }
    }

    /// A local picture as an attachment, shrunk to fit `room`.
    fn picture(&self, target: &str, room: f64) -> Option<Retained<NSAttributedString>> {
        let path = crate::layout::picture_path(target, self.page.folder)?;
        if !path.is_file() {
            return None;
        }
        let vector = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
        let (image, size) = if vector {
            // Recoloured for the page, as GTK draws an SVG picture.
            let svg = std::fs::read_to_string(&path).ok()?;
            let svg = crate::visual::themed(&svg, &self.page.ink.media);
            crate::figures::svg_image(&svg, self.page.scale, |natural| crate::layout::fit(natural, room))?
        } else {
            let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&path.to_string_lossy()))?;
            // Pixels, as a browser and the GTK app size a picture: a photo's
            // DPI (577 in some scans) would otherwise shrink it to a stamp.
            let pixels = image
                .representations()
                .firstObject()
                .map(|rep| (rep.pixelsWide() as f64, rep.pixelsHigh() as f64))
                .filter(|(w, h)| *w > 0.0 && *h > 0.0);
            let size = pixels.unwrap_or_else(|| {
                let size = image.size();
                (size.width, size.height)
            });
            (image, size)
        };
        let (width, height) = crate::layout::fit(size, room);
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        image.setSize(NSSize::new(width, height));
        let attachment = NSTextAttachment::new();
        attachment.setImage(Some(&image));
        attachment.setBounds(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height)));
        Some(NSAttributedString::attributedStringWithAttachment(&attachment))
    }

    fn paragraph_block(&mut self, block: &Block) {
        let ink = self.page.ink;
        // GTK's heading scale, gaps (in the heading's ems) and leading;
        // paragraphs keep .95em apart at a 1.65 leading.
        let (size, before, after, leading) = match block.kind {
            BlockKind::Heading => {
                let (_, above, below, leading) = crate::chrome_layout::heading(block.level);
                let size = heading_size(block.level);
                (size, above * size, below * size, leading)
            }
            _ => (body(), 0.0, 0.95 * body(), LEADING),
        };
        // In a callout the panel is the quote: no extra indent, ink not muted.
        let quote_depth = block.quote_depth.saturating_sub(u8::from(self.callout.is_some()));
        let mut indent = crate::hang::indent(block.list_depth, quote_depth);
        if block.list_depth > 0 {
            // Room for a task's box in every item, so tasks and bullets
            // share one text column.
            let task = crate::task_box::TaskBox::new(size, 0.0, 0.0).size + crate::chrome::width("\u{2002}", &font(size, false, false, false));
            // (The drawn box's attachment adds a few points of its own.)
            indent += (task + 8.0 - crate::hang::LIST_STEP).max(0.0).ceil();
        }
        let para = paragraph(before, after, indent, line_multiple(size, leading));
        // A list item's marker hangs left of its text, so wrapped lines
        // keep the text's column (GTK's `ul`/`ol`).
        if let Some(marker) = block.runs.first().filter(|_| block.list_depth > 0).and_then(|run| crate::hang::list_marker(&run.text)).filter(|marker| !marker.contains(['☐', '☑'])) {
            // (A task's drawn box hangs in `task_marker`.)
            let (first, rest) = crate::hang::hanging(indent, crate::chrome::width(marker, &font(size, false, false, false)));
            para.setFirstLineHeadIndent(first);
            para.setHeadIndent(rest);
        }
        if let Some((panel, _)) = &self.callout {
            in_block(&para, panel.clone());
        }
        if block.kind == BlockKind::Rule {
            append(&self.out, "\u{2014}\u{2014}\u{2014}\n", &Look { font: font(body(), false, false, false), color: ink.muted.clone(), paragraph: para, strike: false, shade: None });
            return;
        }
        // A paragraph that is only pictures stands centred, as a figure.
        if !block.runs.is_empty() && block.runs.iter().all(|run| run.kind == RunKind::Image || run.text.trim().is_empty()) {
            para.setAlignment(NSTextAlignment::Center);
        }
        // HTML's align="center|right".
        match block.align {
            smd_document::html::Align::Center => para.setAlignment(NSTextAlignment::Center),
            smd_document::html::Align::End => para.setAlignment(NSTextAlignment::Right),
            smd_document::html::Align::Start => {}
        }
        self.sizes = block.image_sizes.clone();
        let room = (self.page.width - indent - if self.callout.is_some() { 2.0 * CALLOUT_PAD.0 } else { 0.0 }).max(80.0);
        let mut body: &[Run] = &block.runs;
        let rest;
        if let (Some(kind), Some((panel, accent))) = (block.callout_start.as_deref(), self.callout.clone()) {
            let (title, after_title) = callout_title(&block.runs);
            self.callout_heading(kind, &title, &accent, &panel);
            if self.fold.is_some_and(|(_, open)| !open) {
                return;
            }
            rest = after_title;
            body = &rest;
            if body.iter().all(|run| run.text.trim().is_empty() && run.kind == RunKind::Text) {
                return;
            }
        }
        if let Some(prefix) = self.prefix.take() {
            append(&self.out, prefix, &Look { font: font(size, false, false, false), color: ink.muted.clone(), paragraph: para.clone(), strike: false, shade: None });
        }
        // A task item: its drawn box, wrapped lines hanging under the text,
        // and a done item's text muted.
        let task = body.first().filter(|_| block.list_depth > 0).and_then(|first| task_at(&first.text));
        let (mut para, mut quiet, owned) = (para, quote_depth > 0, Vec::new());
        let owned = if let Some((at, checked)) = task {
            para = self.task_marker(&body[0].text[..at], checked, size, &para);
            quiet |= checked;
            let mut first = body[0].clone();
            first.text.drain(..at + "☐ ".len());
            std::iter::once(first).chain(body[1..].iter().cloned()).collect()
        } else {
            owned
        };
        if task.is_some() {
            body = &owned;
        }
        self.runs(body, size, &para, block.kind == BlockKind::Heading, quiet, room);
        let end = Look { font: font(size, false, false, false), color: ink.text.clone(), paragraph: para, strike: false, shade: None };
        append(&self.out, "\n", &end);
    }

    /// A fenced or indented code block: monospaced, on a tinted, padded
    /// block, with its language above the code as the GTK app shows it.
    fn code_block(&mut self, block: &Block) {
        let ink = self.page.ink;
        let code: String = block.runs.iter().map(|run| run.text.as_str()).collect();
        let code = code.strip_suffix('\n').unwrap_or(&code);
        // A one-cell table: a lone text block shrinks to its narrowest
        // line, while a table's cell takes the text width (and follows it).
        let holder = NSTextTable::new();
        holder.setNumberOfColumns(1);
        holder.setLayoutAlgorithm(NSTextTableLayoutAlgorithm::AutomaticLayoutAlgorithm);
        holder.setValue_type_forDimension(100.0, NSTextBlockValueType::PercentageValueType, NSTextBlockDimension::Width);
        let indent = crate::hang::indent(block.list_depth, block.quote_depth);
        let cell = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(
            NSTextTableBlock::alloc(),
            &holder,
            0,
            1,
            0,
            1,
        );
        cell.setBackgroundColor(Some(&ink.code));
        pad(&cell, CODE_PAD.0, CODE_PAD.1);
        margin(&cell, indent, 4.0, 16.0);
        let frame: Retained<NSTextBlock> = Retained::into_super(cell);
        let outer = self.callout.as_ref().map(|(panel, _)| panel.clone());
        let in_block = |style: &NSMutableParagraphStyle, frame: Retained<NSTextBlock>| match &outer {
            Some(panel) => style.setTextBlocks(&NSArray::from_retained_slice(&[panel.clone(), frame])),
            None => in_block(style, frame),
        };
        let language = block.language.trim();
        if !language.is_empty() {
            let label = paragraph(0.0, 6.0, 0.0, 1.0);
            in_block(&label, frame.clone());
            if crate::cells::is_cell(language) {
                crate::cells::tabs(&label, self.code_width(indent));
            }
            let look = Look {
                font: NSFont::systemFontOfSize_weight(body() * 0.72, unsafe { NSFontWeightSemibold }),
                color: ink.muted.clone(),
                paragraph: label,
                strike: false,
                shade: None,
            };
            // Reze's own fences by their Reze names (`smd-chart` → `reze-chart`), as GTK.
            let name = language.to_lowercase();
            let name = name.strip_prefix("smd-").map_or(name.clone(), |rest| format!("reze-{rest}"));
            append(&self.out, &name.to_uppercase(), &look);
            // A Python cell's play button at the line's end (`crate::cells`).
            if crate::cells::is_cell(language) {
                crate::cells::button(&self.out, &look.paragraph, code, self.page.folder, ink, self.page.scale, self.code_width(indent));
            }
            append(&self.out, "\n", &look);
        }
        let para = paragraph(0.0, 0.0, 0.0, 1.25);
        in_block(&para, frame);
        let look = Look { font: font(body(), false, false, true), color: ink.text.clone(), paragraph: para, strike: false, shade: None };
        append(&self.out, &format!("{}\n", if code.is_empty() { " " } else { code }), &look);
        // Its output and plots, in the box under the code, once it has run.
        if crate::cells::is_cell(language) {
            crate::cells::output(&self.out, &look.paragraph, code, ink, self.page.scale, self.code_width(indent));
        }
    }

    /// The text width inside a code block at `indent` (its padding and the
    /// line-fragment padding off).
    fn code_width(&self, indent: f64) -> f64 {
        let callout = if self.callout.is_some() { 2.0 * CALLOUT_PAD.0 } else { 0.0 };
        (self.page.width - indent - callout - 2.0 * CODE_PAD.0 - 10.0).max(80.0)
    }

    /// A chart, tree, diagram, Mermaid or SVG block as a centred picture;
    /// `false` when it does not render (it then shows as code).
    fn figure(&mut self, block: &Block) -> bool {
        let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
        let Some(svg) = crate::visual::svg(&block.language, &source, &self.page.ink.media) else { return false };
        // In a callout the panel is the quote: no extra indent, its padding off the room.
        let quote_depth = block.quote_depth.saturating_sub(u8::from(self.callout.is_some()));
        let indent = crate::hang::indent(block.list_depth, quote_depth);
        let room = (self.page.width - indent - if self.callout.is_some() { 2.0 * CALLOUT_PAD.0 } else { 0.0 }).max(80.0);
        let max_height = self.max_height;
        let Some((image, (width, height))) =
            crate::figures::svg_image(&svg, self.page.scale, |natural| crate::visual::fit_block(&block.language, natural, room, max_height))
        else {
            return false;
        };
        image.setSize(NSSize::new(width, height));
        let attachment = NSTextAttachment::new();
        attachment.setImage(Some(&image));
        attachment.setBounds(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height)));
        let picture = labelled(&NSAttributedString::attributedStringWithAttachment(&attachment), &crate::page_focus::figure_name(&block.language));
        let para = paragraph(8.0, 18.0, indent, 1.0);
        para.setAlignment(NSTextAlignment::Center);
        if let Some((panel, _)) = &self.callout {
            in_block(&para, panel.clone());
        }
        append_attachment(&self.out, &picture, &para);
        let end = Look { font: font(body(), false, false, false), color: self.page.ink.text.clone(), paragraph: para, strike: false, shade: None };
        append(&self.out, "\n", &end);
        true
    }

    /// A step deck as GTK's card: a raised, bordered panel with the deck's
    /// title, its place ("2 / 5") and the presenter button, its
    /// introduction, then the current step under its "STEP n" kicker and
    /// title (its body read as a note of its own, pictures kept shorter),
    /// and Previous, a dot per step and Next. Without a place to keep the
    /// step (`Page::steps`), every step shows in order.
    fn deck(&mut self, block: &Block) -> bool {
        let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
        let indent = crate::hang::indent(block.list_depth, block.quote_depth);
        self.card(&source, indent)
    }

    fn card(&mut self, source: &str, indent: f64) -> bool {
        let Some(deck) = smd_document::parse_steps(source) else { return false };
        let ink = self.page.ink;
        let holder = NSTextTable::new();
        holder.setNumberOfColumns(1);
        holder.setLayoutAlgorithm(NSTextTableLayoutAlgorithm::AutomaticLayoutAlgorithm);
        holder.setValue_type_forDimension(100.0, NSTextBlockValueType::PercentageValueType, NSTextBlockDimension::Width);
        let cell = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(NSTextTableBlock::alloc(), &holder, 0, 1, 0, 1);
        let fill = ink.paper.blendedColorWithFraction_ofColor(0.62, &ink.raised).unwrap_or_else(|| ink.raised.clone());
        cell.setBackgroundColor(Some(&fill));
        cell.setWidth_type_forLayer(1.0, NSTextBlockValueType::AbsoluteValueType, NSTextBlockLayer::Border);
        cell.setBorderColor(Some(&ink.line));
        // The presenter's card: GTK's 18/44 padding at 1.45x, here in
        // the magnified page's points.
        let card_pad = if self.presenting { (30.0, 12.0) } else { CARD_PAD };
        pad(&cell, card_pad.0, card_pad.1);
        if self.presenting {
            margin(&cell, 0.0, 0.0, 0.0);
        } else {
            margin(&cell, indent, 10.0, 22.0);
        }
        let card: Retained<NSTextBlock> = Retained::into_super(cell);

        let inner = Page {
            scale: self.page.scale,
            ink,
            folder: self.page.folder,
            width: (self.page.width - indent - 2.0 * (card_pad.0 + 1.0)).max(120.0),
            steps: self.page.steps,
        };
        let content = NSMutableAttributedString::new();
        let count = deck.steps.len();
        let id = crate::stepnav::identity(source);
        // A line inside the card is shorter by its line-fragment padding.
        let usable = inner.width - 12.0;
        let place = self.page.steps.map(|steps| {
            steps.remember(id, source);
            steps.current(id, count)
        });
        let heading = paragraph(0.0, 6.0, 0.0, 1.1);
        let title_look = Look { font: NSFont::systemFontOfSize_weight(body() * 0.86, unsafe { NSFontWeightBold }), color: ink.muted.clone(), paragraph: heading.clone(), strike: false, shade: None };
        match place {
            Some(current) => {
                // One picture: a tab stop inside a text block does not
                // hold, and the place and button sit against its right edge.
                let accessory = crate::steps::heading(deck.title.trim(), &format!("{} / {}", current + 1, count), ink, self.presenting, usable);
                tagged(&content, &accessory, &heading, id, "heading");
            }
            None => {
                let title = if deck.title.is_empty() { "Steps".to_owned() } else { deck.title.clone() };
                append(&content, &title, &title_look);
                let chip = if count == 1 { "1 step".to_owned() } else { format!("{count} steps") };
                append(&content, "   ", &Look { font: font(body() * 0.78, false, false, false), color: ink.muted.clone(), paragraph: heading.clone(), strike: false, shade: None });
                append(&content, &format!("\u{2009}{chip}\u{2009}"), &Look {
                    font: NSFont::systemFontOfSize_weight(body() * 0.78, unsafe { NSFontWeightBold }),
                    color: ink.accent.clone(),
                    paragraph: heading.clone(),
                    strike: false,
                    shade: Some(ink.accent.colorWithAlphaComponent(0.14)),
                });
            }
        }
        append(&content, "\n", &Look { font: font(body() * 0.86, false, false, false), color: ink.text.clone(), paragraph: heading, strike: false, shade: None });
        let pictures = if self.presenting { self.max_height } else { CARD_FIGURE };
        if !deck.intro.trim().is_empty() {
            let intro = read_with(&deck.intro, &inner, pictures);
            quiet(&intro, &ink.muted);
            content.appendAttributedString(&intro);
        }
        let shown: Vec<usize> = match place {
            Some(current) => vec![current],
            None => (0..count).collect(),
        };
        for (order, &index) in shown.iter().enumerate() {
            let Some(step) = deck.steps.get(index) else { continue };
            let kicker = paragraph(if order == 0 { 10.0 } else { 22.0 }, 2.0, 0.0, 1.0);
            append(&content, &format!("STEP {}\n", index + 1), &Look {
                font: NSFont::systemFontOfSize_weight(body() * 0.7, unsafe { NSFontWeightBold }),
                color: ink.accent.clone(),
                paragraph: kicker,
                strike: false,
                shade: None,
            });
            let label = paragraph(0.0, 10.0, 0.0, 1.1);
            append(&content, &format!("{}\n", deck.label(index)), &Look {
                font: NSFont::systemFontOfSize_weight(body() * 1.42, unsafe { NSFontWeightBold }),
                color: ink.text.clone(),
                paragraph: label,
                strike: false,
                shade: None,
            });
            content.appendAttributedString(&read_with(&step.body, &inner, pictures));
        }
        if let Some(current) = place {
            let row = paragraph(12.0, 0.0, 0.0, 1.0);
            let controls = crate::steps::controls(usable, count, current, ink);
            tagged(&content, &controls, &row, id, "controls");
            append(&content, "\n", &Look { font: font(4.0, false, false, false), color: ink.text.clone(), paragraph: row, strike: false, shade: None });
            // Any of the card answers the arrow keys under the pointer.
            let length = content.length();
            let tag = NSString::from_str(&crate::stepnav::tag(id, "card"));
            unsafe { content.addAttribute_value_range(crate::steps::deck_key(), &tag, objc2_foundation::NSRange::new(0, length)) };
        }
        crate::figures::nest(&content, &card);
        self.out.appendAttributedString(&content);
        true
    }

    /// Consecutive table rows as one bordered grid: a raised, bold header
    /// row and padded cells on the paper, with hairlines in the outline
    /// colour (the GTK app's `.native-table`).
    fn table(&mut self, rows: &[&Block]) {
        let ink = self.page.ink;
        let grid: Vec<Vec<Vec<Run>>> = rows.iter().map(|row| crate::layout::cells(&row.runs)).collect();
        let columns = grid.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let indent = crate::hang::indent(rows[0].list_depth, rows[0].quote_depth);
        let room = (self.page.width - indent).max(80.0);
        // Each cell laid out once, then
        // measured for the shared column rule, as GTK and Windows do.
        let mut pieces: Vec<Vec<Retained<NSMutableAttributedString>>> = Vec::new();
        let mut measures = vec![smd_document::table_layout::ColumnMeasure { longest_word: 0.0, widest_object: 0.0, one_line: 0.0 }; columns];
        // Padding, the hairline, and the text container's line-fragment
        // padding (5 points a side), which AppKit applies inside every cell.
        let edge = 2.0 * CELL_PAD.0 + 1.0 + 10.0;
        for (row, cells) in rows.iter().zip(&grid) {
            let mut line = Vec::new();
            for column in 0..columns {
                let saved = std::mem::replace(&mut self.out, NSMutableAttributedString::new());
                let para = paragraph(0.0, 0.0, 0.0, 1.25);
                if let Some(runs) = cells.get(column) {
                    self.runs(runs, body(), &para, row.table_header, false, room - edge);
                }
                let piece = std::mem::replace(&mut self.out, saved);
                let (word, object, one) = measure_cell(&piece);
                let measure = &mut measures[column];
                measure.longest_word = measure.longest_word.max((word + edge) as f32);
                if object > 0.0 {
                    measure.widest_object = measure.widest_object.max((object + edge) as f32);
                }
                measure.one_line = measure.one_line.max((one + edge) as f32);
                line.push(piece);
            }
            pieces.push(line);
        }
        let (mut widths, scroll) = smd_document::table_layout::table_column_widths(&measures, room as f32, body() as f32);
        if scroll {
            // One table can't scroll sideways inside the text here (GTK's
            // does): the least widths and the cells' text shrink together
            // to the column, so words stay whole instead of breaking.
            let total: f32 = widths.iter().sum();
            if total > 0.0 {
                let fit = (room as f32 / total).min(1.0);
                widths.iter_mut().for_each(|width| *width *= fit);
                for piece in pieces.iter().flatten() {
                    shrink(piece, f64::from(fit));
                }
            }
        }
        let table = NSTextTable::new();
        table.setNumberOfColumns(columns);
        table.setLayoutAlgorithm(NSTextTableLayoutAlgorithm::FixedLayoutAlgorithm);
        table.setCollapsesBorders(true);
        table.setHidesEmptyCells(false);
        let total: f64 = widths.iter().map(|width| f64::from(*width)).sum::<f64>() + indent;
        table.setValue_type_forDimension(total.min(self.page.width), NSTextBlockValueType::AbsoluteValueType, NSTextBlockDimension::Width);
        for (index, (row, line)) in rows.iter().zip(pieces).enumerate() {
            let header = row.table_header;
            for (column, piece) in line.into_iter().enumerate() {
                let cell = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(
                    NSTextTableBlock::alloc(),
                    &table,
                    index as isize,
                    1,
                    column as isize,
                    1,
                );
                cell.setWidth_type_forLayer(1.0, NSTextBlockValueType::AbsoluteValueType, NSTextBlockLayer::Border);
                cell.setBorderColor(Some(&ink.line));
                cell.setBackgroundColor(Some(if header { &ink.raised } else { &ink.paper }));
                pad(&cell, CELL_PAD.0, CELL_PAD.1);
                // Centred in its row, as GTK's grid centres each cell.
                cell.setVerticalAlignment(objc2_app_kit::NSTextBlockVerticalAlignment::MiddleAlignment);
                // The widths include the cell's padding and border; the
                // block's width holds the line-fragment padding too.
                let content = (f64::from(widths[column]) - edge + 10.0).max(8.0);
                cell.setValue_type_forDimension(content, NSTextBlockValueType::AbsoluteValueType, NSTextBlockDimension::Width);
                let top = if index == 0 { 4.0 } else { 0.0 };
                margin(&cell, if column == 0 { indent } else { 0.0 }, top, 0.0);
                let para = paragraph(0.0, 0.0, 0.0, 1.25);
                in_block(&para, objc2::rc::Retained::into_super(cell));
                let length = piece.length();
                if length > 0 {
                    unsafe { piece.addAttribute_value_range(NSParagraphStyleAttributeName, &para, objc2_foundation::NSRange::new(0, length)) };
                    self.out.appendAttributedString(&piece);
                }
                let end = Look { font: font(body(), header, false, false), color: ink.text.clone(), paragraph: para, strike: false, shade: None };
                append(&self.out, "\n", &end);
            }
        }
        // AppKit drops margins below a table with collapsed borders: a
        // short empty line gives the space instead.
        let gap = Look { font: font(9.0, false, false, false), color: ink.text.clone(), paragraph: paragraph(0.0, 0.0, 0.0, 1.0), strike: false, shade: None };
        append(&self.out, "\n", &gap);
    }
}

/// Scale a laid-out cell's text by `fit` (its pictures keep their size).
fn shrink(piece: &NSMutableAttributedString, fit: f64) {
    let length = piece.length();
    let mut at = 0;
    while at < length {
        let mut span = objc2_foundation::NSRange::new(0, 0);
        let value = unsafe { piece.attribute_atIndex_effectiveRange(NSFontAttributeName, at, &mut span) };
        if let Some(face) = value.and_then(|value| value.downcast::<NSFont>().ok()) {
            let descriptor = face.fontDescriptor();
            if let Some(smaller) = NSFont::fontWithDescriptor_size(&descriptor, face.pointSize() * fit) {
                unsafe { piece.addAttribute_value_range(NSFontAttributeName, &smaller, span) };
            }
        }
        at = (span.location + span.length).max(at + 1);
    }
}

/// A laid-out cell's longest word, widest picture or formula, and width on
/// one line, in points.
fn measure_cell(piece: &NSMutableAttributedString) -> (f64, f64, f64) {
    use objc2_app_kit::NSAttributedStringNSStringDrawing;
    let one = piece.size().width.ceil();
    // Each word measured in its own fonts; a little over, so the widest
    // never needs to break.
    let text: Vec<u16> = piece.string().to_string().encode_utf16().collect();
    let mut word: f64 = 0.0;
    let mut start = None;
    for (at, unit) in text.iter().copied().chain([u16::from(b' ')]).enumerate() {
        let space = unit == u16::from(b' ') || unit == u16::from(b'\n') || unit == u16::from(b'\t') || unit == 0xa0 || unit == 0xfffc;
        match (space, start) {
            (false, None) => start = Some(at),
            (true, Some(first)) => {
                let range = objc2_foundation::NSRange::new(first, at - first);
                word = word.max(piece.attributedSubstringFromRange(range).size().width);
                start = None;
            }
            _ => {}
        }
    }
    let word = word.ceil() + 4.0;
    let mut object: f64 = 0.0;
    let length = piece.length();
    let mut at = 0;
    while at < length {
        let mut span = objc2_foundation::NSRange::new(0, 0);
        let value = unsafe { piece.attribute_atIndex_effectiveRange(objc2_app_kit::NSAttachmentAttributeName, at, &mut span) };
        if let Some(attachment) = value.and_then(|value| value.downcast::<NSTextAttachment>().ok()) {
            object = object.max(attachment.bounds().size.width);
        }
        at = (span.location + span.length).max(at + 1);
    }
    (word, object, one)
}

/// Where a list item's first run has its task box (`☐ `/`☑ `, maybe after
/// an ordered item's "3. "): the glyph's byte offset and whether it is ticked.
fn task_at(first: &str) -> Option<(usize, bool)> {
    let digits = first.chars().take_while(char::is_ascii_digit).count();
    let at = if digits > 0 && first[digits..].starts_with(". ") { digits + 2 } else { 0 };
    crate::task_box::marker(&first[at..]).map(|checked| (at, checked))
}

/// A task's checkbox (`task_box`), drawn when shown so it stays sharp at
/// any zoom, centred on the capitals' middle: an outline in the muted ink, or the
/// accent filled with an on-accent check mark.
fn task_attachment(checked: bool, size: f64, ink: &Ink) -> Retained<NSAttributedString> {
    use objc2::runtime::Bool;
    use objc2_app_kit::{NSBezierPath, NSLineCapStyle, NSLineJoinStyle};
    let geometry = crate::task_box::TaskBox::new(size, 0.0, 0.0);
    let side = geometry.size;
    let shape = crate::task_box::TaskBox { y: 0.0, ..geometry };
    let (fill, mark, edge) = (ink.accent.clone(), ink.on_accent.clone(), ink.muted.clone());
    let handler = block2::RcBlock::new(move |_: NSRect| -> Bool {
        if checked {
            fill.setFill();
            let square = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side));
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(square, shape.radius, shape.radius).fill();
            let [first, corner, last] = shape.check();
            let path = NSBezierPath::bezierPath();
            path.moveToPoint(NSPoint::new(first.0, first.1));
            path.lineToPoint(NSPoint::new(corner.0, corner.1));
            path.lineToPoint(NSPoint::new(last.0, last.1));
            path.setLineWidth(shape.check_stroke);
            path.setLineCapStyle(NSLineCapStyle::Round);
            path.setLineJoinStyle(NSLineJoinStyle::Round);
            mark.setStroke();
            path.stroke();
        } else {
            // The outline drawn inside the box.
            let inset = shape.border / 2.0;
            let square = NSRect::new(NSPoint::new(inset, inset), NSSize::new(side - shape.border, side - shape.border));
            let radius = (shape.radius - inset).max(0.0);
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(square, radius, radius);
            path.setLineWidth(shape.border);
            edge.setStroke();
            path.stroke();
        }
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), true, &handler);
    image.setAccessibilityDescription(Some(&NSString::from_str(if checked { "checked" } else { "not checked" })));
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(&image));
    // Bounds are y-up from the baseline: the box's bottom edge.
    attachment.setBounds(NSRect::new(NSPoint::new(0.0, -(geometry.y + side)), NSSize::new(side, side)));
    // VoiceOver reads the box as a checkbox with its state (`page_access`).
    let boxed = objc2_foundation::NSMutableAttributedString::from_attributed_nsstring(&NSAttributedString::attributedStringWithAttachment(&attachment));
    unsafe {
        boxed.addAttribute_value_range(&NSString::from_str(crate::page_focus::TASK), &NSString::from_str(if checked { "1" } else { "0" }), objc2_foundation::NSRange::new(0, boxed.length()))
    };
    Retained::into_super(boxed)
}

/// `picture` named `label` for VoiceOver (`page_focus::LABEL`): a
/// formula's TeX, a picture's alt text, a diagram's kind.
fn labelled(picture: &NSAttributedString, label: &str) -> Retained<NSAttributedString> {
    let named = objc2_foundation::NSMutableAttributedString::from_attributed_nsstring(picture);
    if !label.is_empty() {
        unsafe { named.addAttribute_value_range(&NSString::from_str(crate::page_focus::LABEL), &NSString::from_str(label), objc2_foundation::NSRange::new(0, named.length())) };
    }
    Retained::into_super(named)
}

impl Writer<'_> {
    /// A task item's marker (an ordered item's number, the box, the glyph
    /// kept invisibly for copying and search, an en space), returning the
    /// item's paragraph style with wrapped lines hanging under its text.
    fn task_marker(&mut self, number: &str, checked: bool, size: f64, para: &Retained<NSMutableParagraphStyle>) -> Retained<NSMutableParagraphStyle> {
        use objc2_app_kit::NSAttributedStringNSStringDrawing;
        let ink = self.page.ink;
        let hung = objc2_foundation::NSMutableCopying::mutableCopy(&**para);
        let look = Look { font: font(size, false, false, false), color: ink.text.clone(), paragraph: hung.clone(), strike: false, shade: None };
        let marker = NSMutableAttributedString::new();
        append(&marker, number, &look);
        append_attachment(&marker, &task_attachment(checked, size, ink), &hung);
        let hidden = Look { font: font(size * 0.01, false, false, false), color: NSColor::clearColor(), paragraph: hung.clone(), strike: false, shade: None };
        append(&marker, if checked { "☑" } else { "☐" }, &hidden);
        // The en space, kerned so the gap is exactly `task_box::GAP` em
        // (Manrope's en space is narrower than half an em).
        let gap = marker.length();
        append(&marker, "\u{2002}", &look);
        let space = marker.attributedSubstringFromRange(objc2_foundation::NSRange::new(gap, 1)).size().width;
        let kern = NSNumber::new_f64(crate::task_box::GAP * size - space);
        unsafe { marker.addAttribute_value_range(objc2_app_kit::NSKernAttributeName, &kern, objc2_foundation::NSRange::new(gap, 1)) };
        // The box hangs left of the item's text column, as a bullet does
        // (`crate::hang`), so task and bullet items share one column.
        let (first, column) = crate::hang::hanging(para.headIndent(), marker.size().width);
        hung.setFirstLineHeadIndent(first);
        hung.setHeadIndent(column);
        self.out.appendAttributedString(&marker);
        hung
    }
}

/// A deck control (a picture) that answers clicks: tagged with its deck
/// and part, under the pointing hand.
fn tagged(target: &NSMutableAttributedString, picture: &NSAttributedString, paragraph: &NSMutableParagraphStyle, deck: u64, part: &str) {
    let start = target.length();
    append_attachment(target, picture, paragraph);
    let range = objc2_foundation::NSRange::new(start, target.length() - start);
    let tag = NSString::from_str(&crate::stepnav::tag(deck, part));
    let hand = objc2_app_kit::NSCursor::pointingHandCursor();
    unsafe {
        target.addAttribute_value_range(crate::steps::part_key(), &tag, range);
        target.addAttribute_value_range(objc2_app_kit::NSCursorAttributeName, &hand, range);
    }
}

/// The presenter's page: one deck alone, its pictures up to `pictures` tall.
pub fn presenter(source: &str, page: &Page, pictures: f64) -> Retained<NSMutableAttributedString> {
    let mut writer = Writer { out: NSMutableAttributedString::new(), page, callout: None, fold: None, formulas: Formulas(Default::default()), max_height: pictures, presenting: true, sizes: Vec::new(), prefix: None };
    writer.card(source, 0.0);
    writer.out
}

/// Read mode: the note as the reader sees it.
pub fn read(source: &str, page: &Page) -> Retained<NSMutableAttributedString> {
    read_with(source, page, PAGE_FIGURE)
}

/// A callout's padding inside its panel (GTK `.callout`: 18 px across, 12 down).
const CALLOUT_PAD: (f64, f64) = (20.0, 12.0);

/// GTK's callout accents (`decorations::callout_color`): dark, then light;
/// other kinds take the theme's accent.
fn callout_accent(kind: &str, ink: &Ink) -> Retained<NSColor> {
    let (dark, light) = match kind {
        "tip" | "success" | "check" => (0x39aa7a, 0x1b6948),
        "warning" | "caution" => (0xd49a3d, 0x7d520d),
        "error" | "danger" | "failure" => (0xdf6f72, 0xa52b30),
        "info" | "question" => (0x65a7e6, 0x245d92),
        "example" | "abstract" | "summary" => (0xad8be3, 0x6b3998),
        _ => return ink.accent.clone(),
    };
    let rgb: u32 = if ink.dark { dark } else { light };
    let channel = |shift: u32| f64::from((rgb >> shift) & 0xff) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(channel(16), channel(8), channel(0), 1.0)
}

/// The shared reader's callout icons (`.callout-title::before`).
fn callout_icon(kind: &str) -> &'static str {
    match kind {
        "tip" | "hint" => include_str!("../../../public/icons/CalloutTip.svg"),
        "warning" | "caution" => include_str!("../../../public/icons/CalloutWarning.svg"),
        "error" | "danger" => include_str!("../../../public/icons/CalloutError.svg"),
        "success" => include_str!("../../../public/icons/CalloutSuccess.svg"),
        "question" | "faq" => include_str!("../../../public/icons/CalloutQuestion.svg"),
        "answer" | "solution" => include_str!("../../../public/icons/CalloutAnswer.svg"),
        "example" => include_str!("../../../public/icons/CalloutExample.svg"),
        "quote" => include_str!("../../../public/icons/CalloutQuote.svg"),
        _ => include_str!("../../../public/icons/CalloutInfo.svg"),
    }
}

/// A callout's first line (its title, formulas kept as runs) and the runs
/// after it.
fn callout_title(runs: &[Run]) -> (Vec<Run>, Vec<Run>) {
    let mut title: Vec<Run> = Vec::new();
    let mut rest = Vec::new();
    let mut split = false;
    for run in runs {
        if split {
            rest.push(run.clone());
            continue;
        }
        match run.text.split_once('\n') {
            Some((head, tail)) if run.kind == RunKind::Text => {
                title.push(Run { text: head.to_string(), ..run.clone() });
                if !tail.is_empty() {
                    rest.push(Run { text: tail.to_string(), ..run.clone() });
                }
                split = true;
            }
            _ => title.push(run.clone()),
        }
    }
    // Trimmed at both ends, as the title text was.
    if let Some(first) = title.first_mut().filter(|run| run.kind == RunKind::Text) {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = title.last_mut().filter(|run| run.kind == RunKind::Text) {
        last.text = last.text.trim_end().to_string();
    }
    title.retain(|run| !(run.kind == RunKind::Text && run.text.is_empty()));
    (title, rest)
}

/// GTK's callout panel: tinted with its accent, a hairline edge, and the
/// accent's bar down the left.
fn callout_panel(accent: &NSColor, indent: f64) -> Retained<NSTextBlock> {
    let holder = NSTextTable::new();
    holder.setNumberOfColumns(1);
    holder.setLayoutAlgorithm(NSTextTableLayoutAlgorithm::AutomaticLayoutAlgorithm);
    holder.setValue_type_forDimension(100.0, NSTextBlockValueType::PercentageValueType, NSTextBlockDimension::Width);
    let cell = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(NSTextTableBlock::alloc(), &holder, 0, 1, 0, 1);
    cell.setBackgroundColor(Some(&accent.colorWithAlphaComponent(0.08)));
    pad(&cell, CALLOUT_PAD.0, CALLOUT_PAD.1);
    margin(&cell, indent, 6.0, 18.0);
    let absolute = NSTextBlockValueType::AbsoluteValueType;
    let edge = accent.colorWithAlphaComponent(0.36);
    for side in [NSRectEdge::MaxX, NSRectEdge::MinY, NSRectEdge::MaxY] {
        cell.setWidth_type_forLayer_edge(1.0, absolute, NSTextBlockLayer::Border, side);
        cell.setBorderColor_forEdge(Some(&edge), side);
    }
    cell.setWidth_type_forLayer_edge(4.0, absolute, NSTextBlockLayer::Border, NSRectEdge::MinX);
    cell.setBorderColor_forEdge(Some(accent), NSRectEdge::MinX);
    Retained::into_super(cell)
}

impl Writer<'_> {
    /// A callout's title line: its icon in the accent, then the title in bold.
    fn callout_heading(&mut self, kind: &str, title: &[Run], accent: &Retained<NSColor>, panel: &Retained<NSTextBlock>) {
        let para = paragraph(0.0, 0.45 * body(), 0.0, line_multiple(body(), LEADING));
        in_block(&para, panel.clone());
        let size = (1.15 * 0.89 * body()).round();
        let ink = callout_hex(accent);
        let svg = regex::Regex::new(r##"fill="#[0-9a-fA-F]{3,6}""##)
            .map(|fill| fill.replace_all(callout_icon(kind), format!("fill=\"{ink}\"").as_str()).into_owned())
            .unwrap_or_else(|_| callout_icon(kind).to_string());
        if let Some((image, _)) = crate::figures::svg_image(&svg, self.page.scale, |_| (size, size)) {
            image.setSize(NSSize::new(size, size));
            let attachment = NSTextAttachment::new();
            attachment.setImage(Some(&image));
            // Centred on the title's x-height, as GTK places it.
            attachment.setBounds(NSRect::new(NSPoint::new(0.0, -0.18 * size), NSSize::new(size, size)));
            append_attachment(&self.out, &NSAttributedString::attributedStringWithAttachment(&attachment), &para);
            append(&self.out, "\u{2002}", &Look { font: font(body(), true, false, false), color: accent.clone(), paragraph: para.clone(), strike: false, shade: None });
        }
        let look = Look { font: font(body(), true, false, false), color: accent.clone(), paragraph: para, strike: false, shade: None };
        let start = self.out.length();
        // A foldable callout's title toggles it, its chevron showing which way.
        let chevron = match self.fold {
            Some((_, true)) => " \u{25BE}",
            Some((_, false)) => " \u{25B8}",
            None => "",
        };
        // The title's formulas in the accent, as GTK draws them.
        let tint = callout_rgb(accent);
        for run in title {
            let formula = matches!(run.kind, RunKind::Math | RunKind::DisplayMath)
                .then(|| self.formulas.get(run))
                .flatten()
                .and_then(|image| crate::math::attachment(image, body(), self.page.scale, tint))
                .map(|picture| labelled(&picture, run.text.trim()));
            match formula {
                Some(picture) => append_attachment(&self.out, &picture, &look.paragraph),
                None => append(&self.out, &run.text, &look),
            }
        }
        append(&self.out, chevron, &look);
        if let Some((number, _)) = self.fold {
            link(&self.out, start, &format!("{CALLOUT_LINK}{number}"));
        }
        append(&self.out, "\n", &look);
    }
}

/// An sRGB colour as RGB bytes, for a formula drawn in it.
fn callout_rgb(color: &NSColor) -> [u8; 3] {
    let srgb = objc2_app_kit::NSColorSpace::sRGBColorSpace();
    let color = color.colorUsingColorSpace(&srgb).unwrap_or_else(|| objc2::Message::retain(color));
    let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(color.redComponent()), byte(color.greenComponent()), byte(color.blueComponent())]
}

/// An sRGB colour as `#rrggbb`, for tinting an SVG.
fn callout_hex(color: &NSColor) -> String {
    let srgb = objc2_app_kit::NSColorSpace::sRGBColorSpace();
    let color = color.colorUsingColorSpace(&srgb).unwrap_or_else(|| objc2::Message::retain(color));
    let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(color.redComponent()), byte(color.greenComponent()), byte(color.blueComponent()))
}

fn read_with(source: &str, page: &Page, max_height: f64) -> Retained<NSMutableAttributedString> {
    // Raw HTML's common tags render, as GTK's Read (`rich_presentation_html`).
    let blocks = smd_document::rich_presentation_html(source);
    // Every formula of the note in one engine pass.
    let snippets: Vec<smd_document::MathSnippet> = blocks
        .iter()
        .filter(|block| block.kind != BlockKind::Code)
        .flat_map(|block| block.runs.iter())
        .filter(|run| matches!(run.kind, RunKind::Math | RunKind::DisplayMath))
        .map(|run| smd_document::MathSnippet { tex: run.text.clone(), display: run.kind == RunKind::DisplayMath })
        .collect();
    let mut snippets = snippets;
    snippets.sort_by(|a, b| (&a.tex, a.display).cmp(&(&b.tex, b.display)));
    snippets.dedup_by(|a, b| a.tex == b.tex && a.display == b.display);
    let formulas = if snippets.is_empty() { Vec::new() } else { crate::math::typeset(&snippets) };
    let formulas = Formulas::new(&snippets, formulas);
    let mut writer = Writer { out: NSMutableAttributedString::new(), page, formulas, max_height, presenting: false, callout: None, fold: None, sizes: Vec::new(), prefix: None };
    let mut index = 0;
    let mut headings = 0;
    let mut callouts = 0;
    // The front matter as GTK's properties card, above the note.
    if let Some(properties) = crate::properties::parse(source) {
        let card = crate::props_card::card(&properties, page.ink, page.width - 12.0);
        let para = paragraph(8.0, 0.95 * body(), 0.0, 1.0);
        append_attachment(&writer.out, &card, &para);
        append(&writer.out, "\n", &Look { font: font(body(), false, false, false), color: page.ink.text.clone(), paragraph: para, strike: false, shade: None });
    }
    // Each block's start carries its source offset, for Split's scroll sync.
    let (mut byte, mut unit) = (0usize, 0usize);
    let mut mark = |out: &NSMutableAttributedString, begin: usize, origin: Option<usize>| {
        let (Some(origin), true) = (origin, out.length() > begin) else { return };
        if origin < byte || origin > source.len() || !source.is_char_boundary(origin) {
            return;
        }
        unit += source[byte..origin].encode_utf16().count();
        byte = origin;
        let number = NSNumber::new_usize(unit);
        unsafe { out.addAttribute_value_range(&NSString::from_str(crate::split::SOURCE), &number, objc2_foundation::NSRange::new(begin, 1)) };
    };
    while index < blocks.len() {
        let block = &blocks[index];
        let begin = writer.out.length();
        if let Some(kind) = block.callout_start.as_deref() {
            let accent = callout_accent(kind, page.ink);
            let indent = 22.0 * f64::from(block.list_depth);
            writer.callout = Some((callout_panel(&accent, indent), accent));
            writer.fold = block.callout_fold.map(|initial| {
                callouts += 1;
                let number = callouts - 1;
                (number, initial != FOLDED.with(|folded| folded.borrow().contains(&number)))
            });
        }
        let closes = block.callout_end;
        match block.kind {
            BlockKind::TableRow => {
                let rows: Vec<&Block> = blocks[index..].iter().take_while(|row| row.kind == BlockKind::TableRow).collect();
                index += rows.len();
                writer.table(&rows);
                mark(&writer.out, begin, block.source_start);
                if rows.iter().any(|row| row.callout_end) {
                    writer.callout = None;
                }
                continue;
            }
            BlockKind::Code => match crate::visual::kind(&block.language) {
                Some(crate::visual::Kind::Steps) if writer.deck(block) => {}
                Some(kind) if kind != crate::visual::Kind::Steps && writer.figure(block) => {}
                _ => writer.code_block(block),
            },
            BlockKind::Heading => {
                // Marked with its place among the headings, for Contents.
                let start = writer.out.length();
                writer.paragraph_block(block);
                let range = objc2_foundation::NSRange::new(start, writer.out.length() - start);
                let place = NSNumber::new_usize(headings);
                unsafe { writer.out.addAttribute_value_range(&NSString::from_str(HEADING), &place, range) };
                headings += 1;
            }
            _ if block.details.is_some() => {
                // A <details> summary: a chevron, and a click flips it.
                let details = block.details.unwrap_or_default();
                let section = blocks[..index].iter().filter(|block| block.details.is_some()).count();
                let open = details.open != page.steps.is_some_and(|steps| steps.details.borrow().contains(&section));
                writer.prefix = Some(if open { "▾\u{2002}" } else { "▸\u{2002}" });
                let start = writer.out.length();
                writer.paragraph_block(block);
                let range = objc2_foundation::NSRange::new(start, writer.out.length() - start);
                unsafe {
                    writer.out.addAttribute_value_range(crate::steps::details_key(), &NSString::from_str(&section.to_string()), range);
                    writer.out.addAttribute_value_range(objc2_app_kit::NSCursorAttributeName, &objc2_app_kit::NSCursor::pointingHandCursor(), range);
                }
                mark(&writer.out, begin, block.source_start);
                index += 1 + if open { 0 } else { details.body };
                continue;
            }
            _ => writer.paragraph_block(block),
        }
        mark(&writer.out, begin, block.source_start);
        anchor(&writer.out, begin, block);
        // A folded callout shows its title alone.
        if block.callout_start.is_some() && !closes && writer.fold.is_some_and(|(_, open)| !open) {
            index += blocks[index..].iter().position(|next| next.callout_end).unwrap_or(blocks.len() - index - 1);
            writer.callout = None;
            writer.fold = None;
            index += 1;
            continue;
        }
        if closes {
            writer.callout = None;
            writer.fold = None;
        }
        index += 1;
    }
    writer.out
}

/// The link a foldable callout's title carries: `reze-callout:<n>`.
pub const CALLOUT_LINK: &str = "reze-callout:";

thread_local! {
    /// Callouts the reader toggled from their written fold, by number.
    static FOLDED: std::cell::RefCell<std::collections::HashSet<usize>> = Default::default();
}

/// Open a folded callout or fold an open one.
pub fn toggle_callout(number: usize) {
    FOLDED.with(|folded| {
        let mut folded = folded.borrow_mut();
        if !folded.remove(&number) {
            folded.insert(number);
        }
    });
}

/// A new note starts with its callouts as written.
pub fn reset_callouts() {
    FOLDED.with(|folded| folded.borrow_mut().clear());
}

/// Where in-note links land: `RezeAnchor` holds a heading's slug or an
/// equation's `eq-<label>`s, one per line.
pub const ANCHOR: &str = "RezeAnchor";

/// A heading's slug, as the other apps match `#heading` links.
pub fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { Some(c) } else if c.is_whitespace() { Some('-') } else { None })
        .collect()
}

fn link(out: &NSMutableAttributedString, start: usize, target: &str) {
    let end = out.length();
    if end > start {
        unsafe {
            out.addAttribute_value_range(objc2_app_kit::NSLinkAttributeName, &NSString::from_str(target), objc2_foundation::NSRange::new(start, end - start));
        }
    }
}

fn anchor(out: &NSMutableAttributedString, begin: usize, block: &Block) {
    let mut names: Vec<String> = block.runs.iter().flat_map(|run| run.anchors.iter().cloned()).collect();
    if block.kind == BlockKind::Heading {
        names.push(slug(&block.runs.iter().map(|run| run.text.as_str()).collect::<String>()));
    }
    if names.is_empty() || out.length() <= begin {
        return;
    }
    unsafe {
        out.addAttribute_value_range(&NSString::from_str(ANCHOR), &NSString::from_str(&names.join("\n")), objc2_foundation::NSRange::new(begin, 1));
    }
}

/// The attribute that numbers Read's headings (as `sidebar::headings`).
pub const HEADING: &str = "RezeHeading";

/// Source mode: the Markdown as typed; GTK's code editor: JetBrains Mono at 0.8 of the reading size
/// on a 1.7 leading.
pub fn source(text: &str, ink: &Ink) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    // What was typed, character for character: no ligatures (`-->` stays three).
    let face = crate::chrome::mono_plain(body() * 0.8, 400.0);
    let natural = face.ascender() - face.descender() + face.leading();
    let line = if natural > 0.0 { 1.7 * body() * 0.8 / natural } else { 1.3 };
    let look = Look {
        font: face,
        color: ink.text.clone(),
        paragraph: paragraph(0.0, 0.0, 0.0, line),
        strike: false,
        shade: None,
    };
    // Wrapped lines under `- `, `1. `, `> `, `# ` or a task box continue
    // under the text, as GTK's Source.
    for piece in text.split_inclusive('\n') {
        match crate::hang::hang_text(piece) {
            Some(marker) => {
                let para = paragraph(0.0, 0.0, 0.0, line);
                para.setHeadIndent(crate::chrome::width(marker, &look.font));
                append(&out, piece, &Look { paragraph: para, font: look.font.clone(), color: look.color.clone(), strike: false, shade: None });
            }
            None => append(&out, piece, &look),
        }
    }
    // And no ligatures from fallback faces either.
    let none = NSNumber::new_i32(0);
    unsafe { out.addAttribute_value_range(objc2_app_kit::NSLigatureAttributeName, &none, objc2_foundation::NSRange::new(0, out.length())) };
    out
}

/// Live mode: the Markdown stays editable; headings, emphasis and code take
/// their shape while their marks fade.
pub fn live(text: &str, ink: &Ink) -> Retained<NSMutableAttributedString> {
    live_from(text, false, ink)
}

/// Live's styling for `text`, which starts inside a code fence when
/// `fenced`; an edit restyles only the lines it touched with it.
pub fn live_from(text: &str, fenced: bool, ink: &Ink) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    let faint = ink.faint.clone();
    let ink_text = ink.text.clone();
    let mut fenced = fenced;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            append(&out, line, &Look { font: font(body(), false, false, true), color: faint.clone(), paragraph: paragraph(0.0, 0.0, 0.0, 1.3), strike: false, shade: None });
            continue;
        }
        if fenced {
            append(&out, line, &Look { font: font(body(), false, false, true), color: ink_text.clone(), paragraph: paragraph(0.0, 0.0, 0.0, 1.3), strike: false, shade: Some(ink.code.clone()) });
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let size = heading_size(hashes as u8);
            let para = paragraph(14.0, 4.0, 0.0, 1.1);
            let split = line.len() - trimmed.len() + hashes + 1;
            para.setHeadIndent(crate::chrome::width(&line[..split], &font(size, true, false, false)));
            append(&out, &line[..split], &Look { font: font(size, true, false, false), color: faint.clone(), paragraph: para.clone(), strike: false, shade: None });
            inline(&out, &line[split..], size, true, &para, &ink_text, &faint);
            continue;
        }
        // Wrapped lines of a list item or quote continue under its text.
        let para = paragraph(0.0, 6.0, 0.0, line_multiple(body(), LEADING));
        if let Some(marker) = crate::hang::hang_text(line) {
            para.setHeadIndent(crate::chrome::width(marker, &font(body(), false, false, false)));
        }
        inline(&out, line, body(), false, &para, &ink_text, &faint);
    }
    out
}

/// `**bold**`, `*italic*`, `` `code` `` and `$math$` inside one line.
fn inline(
    out: &NSMutableAttributedString,
    line: &str,
    size: f64,
    heading: bool,
    para: &Retained<NSMutableParagraphStyle>,
    ink: &Retained<NSColor>,
    faint: &Retained<NSColor>,
) {
    let plain = |text: &str, bold: bool, italic: bool, mono: bool| Look {
        font: font(size, bold || heading, italic, mono),
        color: ink.clone(),
        paragraph: para.clone(),
        strike: false,
        shade: None,
    }
    .and_text(text);
    let mark = |text: &str| Look {
        font: font(size, heading, false, false),
        color: faint.clone(),
        paragraph: para.clone(),
        strike: false,
        shade: None,
    }
    .and_text(text);
    let mut rest = line;
    while !rest.is_empty() {
        let next = ["**", "`", "$", "*", "_"]
            .iter()
            .filter_map(|m| rest.find(m).map(|at| (at, *m)))
            .min_by_key(|(at, m)| (*at, std::cmp::Reverse(m.len())));
        let Some((at, marker)) = next else {
            let (look, text) = plain(rest, false, false, false);
            append(out, &text, &look);
            break;
        };
        let after = &rest[at + marker.len()..];
        let Some(close) = after.find(marker).filter(|&c| c > 0) else {
            let (look, text) = plain(&rest[..at + marker.len()], false, false, false);
            append(out, &text, &look);
            rest = after;
            continue;
        };
        let (look, text) = plain(&rest[..at], false, false, false);
        append(out, &text, &look);
        let inner = &after[..close];
        let (bold, italic, mono) = match marker {
            "**" => (true, false, false),
            "*" | "_" => (false, true, false),
            _ => (false, false, true),
        };
        let (look, text) = mark(marker);
        append(out, &text, &look);
        let (look, text) = plain(inner, bold, italic, mono);
        append(out, &text, &look);
        let (look, text) = mark(marker);
        append(out, &text, &look);
        rest = &after[close + marker.len()..];
    }
}

trait AndText {
    fn and_text(self, text: &str) -> (Look, String);
}
impl AndText for Look {
    fn and_text(self, text: &str) -> (Look, String) {
        (self, text.to_owned())
    }
}
