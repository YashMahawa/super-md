use crate::session::Reading;
use crate::{fonts, formulas::Picture, reader};
use smd_document::{Align, Block, BlockKind, Run, RunKind, BOLD, ITALIC, STRIKE, SUB, SUP};
use std::{ops::Range, sync::Arc};

/// Space kept outside an inline-code pill on each side, in ems.
const PILL_GAP: f32 = 0.16;
use windows::core::{implement, w, IUnknown, Interface, Ref, BOOL};
use windows::Win32::Graphics::DirectWrite::*;

pub struct Typography {
    factory: IDWriteFactory,
    fonts: Option<IDWriteFontCollection>,
    loader: Option<IDWriteInMemoryFontFileLoader>,
    rendering: Option<IDWriteRenderingParams>,
    features: IDWriteTypography,
    pub reading: Reading,
}

impl Typography {
    pub unsafe fn new() -> windows::core::Result<Self> {
        let factory = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_ISOLATED)?;
        let features = factory.CreateTypography()?;
        for tag in [
            DWRITE_FONT_FEATURE_TAG_KERNING,
            DWRITE_FONT_FEATURE_TAG_STANDARD_LIGATURES,
            DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_LIGATURES,
        ] {
            features.AddFontFeature(DWRITE_FONT_FEATURE {
                nameTag: tag,
                parameter: 1,
            })?;
        }
        let rendering = factory
            .CreateCustomRenderingParams(
                2.2,
                1.0,
                0.0,
                DWRITE_PIXEL_GEOMETRY_FLAT,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            )
            .ok();
        let mut typography = Self {
            factory,
            fonts: None,
            loader: None,
            rendering,
            features,
            reading: Reading::default(),
        };
        typography.fonts = typography.bundled_fonts().ok();
        Ok(typography)
    }

    unsafe fn bundled_fonts(&mut self) -> windows::core::Result<IDWriteFontCollection> {
        let factory: IDWriteFactory5 = self.factory.cast()?;
        let builder = factory.CreateFontSetBuilder()?;
        let loader = factory.CreateInMemoryFontFileLoader()?;
        factory.RegisterFontFileLoader(&loader)?;
        self.loader = Some(loader.clone());
        for bytes in fonts::READING_FACES
            .into_iter()
            .chain([fonts::JETBRAINS_MONO])
            .chain(fonts::custom().map(|(_, bytes, _)| bytes))
        {
            let file = loader.CreateInMemoryFontFileReference(
                &self.factory,
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                None::<&IUnknown>,
            )?;
            builder.AddFontFile(&file)?;
        }
        let set = builder.CreateFontSet()?;
        IDWriteFactory3::CreateFontCollectionFromFontSet(&factory, &set)?.cast()
    }

    pub fn rendering(&self) -> Option<&IDWriteRenderingParams> {
        self.rendering.as_ref()
    }

    fn family(&self, mono: bool, weight: i32) -> windows::core::PCWSTR {
        if mono {
            w!("JetBrains Mono")
        } else if let Some((_, _, family)) = fonts::custom().filter(|_| self.fonts.is_some()) {
            windows::core::PCWSTR(family.as_ptr())
        } else if self.fonts.is_none() {
            w!("Super MD Manrope 400")
        } else {
            match weight {
                800.. => w!("Super MD Manrope 800"),
                700.. => w!("Super MD Manrope 700"),
                650.. => w!("Super MD Manrope 650"),
                _ => w!("Super MD Manrope 400"),
            }
        }
    }

    unsafe fn line(
        &self,
        fragments: &[Fragment<'_>],
        style: Style,
        width: f32,
        zoom: f32,
        nowrap: bool,
    ) -> windows::core::Result<Line> {
        let mut text = Vec::new();
        let mut spans = Vec::new();
        let mut inline = Vec::new();
        let mut rejected = Vec::new();
        let mut pills = Vec::new();
        let mut pill_gap = 0.0;
        let mut links = Vec::new();
        let mut selection = Vec::new();
        let mut raised: Vec<RaisedPending> = Vec::new();
        let available = width;
        for fragment in fragments {
            let start = text.len() as u32;
            if let Some([width, height, descent]) = fragment
                .picture
                .as_ref()
                .map(|picture| picture.dimensions())
                .or(fragment.reserve)
            {
                text.push(0xfffc);
                let is_media = fragment.run.is_none_or(|run| run.kind == RunKind::Image);
                let scale = if is_media && width > 0.0 {
                    (available / (width * zoom)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let scale = if let Some(wanted) = fragment.html_width.filter(|_| is_media && width > 0.0) {
                    // `<img width height>`: that size at the reading scale,
                    // never wider than the column.
                    scale.min((wanted * self.reading.size as f32 / 18.0).max(8.0) / width)
                } else if is_media {
                    scale
                } else {
                    self.reading.size as f32 / 18.0
                };
                // A tall inline formula (\\dfrac, \\int) keeps about 4 px
                // of air on the side it grows, as GTK's; others unchanged.
                let tall = !is_media && fragment.run.is_some() && height > 26.0;
                let (width, height, descent) = (width * scale, height * scale, descent * scale);
                let metrics = DWRITE_INLINE_OBJECT_METRICS {
                    width: width * zoom,
                    height: height * zoom,
                    baseline: (height - descent) * zoom,
                    supportsSideways: false.into(),
                };
                let air = if tall { 4.0 * zoom } else { 0.0 };
                inline.push((
                    start,
                    fragment.picture.clone(),
                    fragment.media_slot,
                    (metrics, air),
                    fragment
                        .run
                        .filter(|run| matches!(run.kind, RunKind::Math | RunKind::DisplayMath))
                        .map(|run| run.text.clone()),
                ));
            } else if let Some(run) = fragment
                .run
                .filter(|run| run.marks & (SUB | SUP) != 0 && !fragment.text.is_empty() && fragment.text.len() <= 120)
            {
                // `<sub>`/`<sup>`: a smaller layout of its own, set as an
                // inline object raised or lowered from the baseline (GTK's
                // 0.75 scale and rise), which the surface paints.
                text.push(0xfffc);
                let em = style.size * zoom;
                let layout = self.raised(fragment.text, run, style, zoom)?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut metrics)?;
                let baseline = first_baseline(&layout);
                let rise = if run.marks & SUP != 0 { 0.36 * em } else { -0.2 * em };
                // The nested text sits at the object's top: its baseline is
                // `rise` above the line's (below it for a subscript).
                raised.push((
                    start,
                    layout,
                    DWRITE_INLINE_OBJECT_METRICS {
                        width: metrics.widthIncludingTrailingWhitespace,
                        height: metrics.height + rise.max(0.0),
                        baseline: baseline + rise,
                        supportsSideways: false.into(),
                    },
                    run.target.is_some(),
                ));
            } else if fragment.rejected {
                text.extend("Could not typeset formula".encode_utf16());
                rejected.push(DWRITE_TEXT_RANGE {
                    startPosition: start,
                    length: text.len() as u32 - start,
                });
            } else {
                text.extend(fragment.text.encode_utf16());
            }
            if text.len() as u32 > start {
                selection.push(SelectionSpan {
                    shaped: start..text.len() as u32,
                    projected: fragment.start
                        ..fragment.start + fragment.text.encode_utf16().count() as u32,
                });
            }
            if let Some(run) = fragment
                .run
                .filter(|_| !fragment.rejected && !raised.last().is_some_and(|r: &RaisedPending| r.0 == start))
            {
                spans.push((
                    run,
                    DWRITE_TEXT_RANGE {
                        startPosition: start,
                        length: text.len() as u32 - start,
                    },
                ));
            }
        }
        let format = self.factory.CreateTextFormat(
            self.family(style.mono, style.weight),
            self.fonts.as_ref(),
            DWRITE_FONT_WEIGHT(style.weight),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            style.size * zoom,
            w!("en-us"),
        )?;
        if nowrap {
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        } else {
            // A word longer than its column (a long code token in a table
            // cell) breaks inside the word instead of spilling out.
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
        }
        if let Ok(format) = format.cast::<IDWriteTextFormat3>() {
            let _ = format.SetLineSpacing(&DWRITE_LINE_SPACING {
                method: DWRITE_LINE_SPACING_METHOD_PROPORTIONAL,
                height: style.leading,
                baseline: 1.0,
                leadingBefore: 0.5,
                fontLineGapUsage: DWRITE_FONT_LINE_GAP_USAGE_ENABLED,
            });
        }
        let layout = self
            .factory
            .CreateTextLayout(&text, &format, width.max(1.0), 1_000_000.0)?;
        if !text.is_empty() {
            layout.SetTypography(
                &self.features,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: text.len() as u32,
                },
            )?;
        }
        for (run, range) in spans {
            if range.length == 0 {
                continue;
            }
            let mono = style.mono
                || matches!(
                    run.kind,
                    RunKind::Code | RunKind::Math | RunKind::DisplayMath
                );
            if run.marks & BOLD != 0 {
                let weight = style.weight.max(DWRITE_FONT_WEIGHT_BOLD.0);
                layout.SetFontFamilyName(self.family(mono, weight), range)?;
                layout.SetFontWeight(DWRITE_FONT_WEIGHT(weight), range)?;
            }
            if run.marks & ITALIC != 0 {
                layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
            }
            if run.marks & STRIKE != 0 {
                layout.SetStrikethrough(true, range)?;
            }
            if matches!(
                run.kind,
                RunKind::Code | RunKind::Math | RunKind::DisplayMath
            ) {
                layout.SetFontFamilyName(w!("JetBrains Mono"), range)?;
                if !style.mono {
                    layout.SetFontSize(style.size * 0.9 * zoom, range)?;
                }
                if run.kind == RunKind::Code && !style.mono {
                    // Room outside the pill, so it never touches the words
                    // beside it (GTK pads inline code with no-break spaces).
                    if let Ok(spaced) = layout.cast::<IDWriteTextLayout1>() {
                        let gap = style.size * zoom * PILL_GAP;
                        let last = range.startPosition + range.length - 1;
                        let one = |at: u32| DWRITE_TEXT_RANGE { startPosition: at, length: 1 };
                        if range.length == 1 {
                            spaced.SetCharacterSpacing(gap, gap, 0.0, one(last))?;
                        } else {
                            spaced.SetCharacterSpacing(gap, 0.0, 0.0, one(range.startPosition))?;
                            spaced.SetCharacterSpacing(0.0, gap, 0.0, one(last))?;
                        }
                        pill_gap = gap;
                    }
                    pills.push(range);
                }
            } else if run.kind == RunKind::Text && run.target.is_some() {
                // The underline is drawn by the surface, below the
                // descenders (the font's own position cuts through "(1)").
                links.push(range);
            }
        }
        for (position, _, _, (metrics, air), _) in &inline {
            let object: IDWriteInlineObject = Inline(DWRITE_INLINE_OBJECT_METRICS {
                height: metrics.height + air * 2.0,
                baseline: metrics.baseline + air,
                ..*metrics
            })
            .into();
            layout.SetInlineObject(
                &object,
                DWRITE_TEXT_RANGE {
                    startPosition: *position,
                    length: 1,
                },
            )?;
        }
        for (position, _, metrics, _) in &raised {
            let object: IDWriteInlineObject = Inline(*metrics).into();
            layout.SetInlineObject(&object, DWRITE_TEXT_RANGE { startPosition: *position, length: 1 })?;
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        let mut lines = vec![DWRITE_LINE_METRICS::default(); metrics.lineCount as usize];
        if !raised.is_empty() || inline.iter().any(|(_, picture, _, _, _)| picture.is_some()) {
            let mut count = 0;
            layout.GetLineMetrics(Some(&mut lines), &mut count)?;
        }
        let graphics = inline
            .into_iter()
            .filter_map(|(position, picture, media_slot, (size, _), tex)| {
                let picture = picture?;
                let mut x = 0.0;
                let mut y = 0.0;
                let mut hit = DWRITE_HIT_TEST_METRICS::default();
                layout
                    .HitTestTextPosition(position, false, &mut x, &mut y, &mut hit)
                    .ok()?;
                let mut remaining = position;
                let mut top = 0.0;
                for line in &lines {
                    if remaining < line.length {
                        top += line.baseline - size.baseline;
                        break;
                    }
                    top += line.height;
                    remaining -= line.length;
                }
                Some(Graphic {
                    x: hit.left,
                    y: top,
                    width: size.width,
                    height: size.height,
                    picture,
                    media_slot,
                    tex,
                })
            })
            .collect();
        let raised = raised
            .into_iter()
            .filter_map(|(position, nested, size, link)| {
                let (mut x, mut y) = (0.0, 0.0);
                let mut hit = DWRITE_HIT_TEST_METRICS::default();
                layout.HitTestTextPosition(position, false, &mut x, &mut y, &mut hit).ok()?;
                Some(Raised { x: hit.left, y: row_top(&lines, position, size.baseline), layout: nested, link })
            })
            .collect();
        Ok(Line {
            x: 0.0,
            y: 0.0,
            width: metrics.width,
            height: metrics.height,
            layout,
            graphics,
            rejected,
            pills,
            pill_gap,
            links,
            syntax: Vec::new(),
            selection,
            raised,
        })
    }

    /// A `<sub>`/`<sup>` run's own layout, at 0.75 of the line's size.
    unsafe fn raised(&self, text: &str, run: &Run, style: Style, zoom: f32) -> windows::core::Result<IDWriteTextLayout> {
        let code = run.kind == RunKind::Code;
        let weight = if run.marks & BOLD != 0 { style.weight.max(DWRITE_FONT_WEIGHT_BOLD.0) } else { style.weight };
        let size = style.size * zoom * 0.75 * if code && !style.mono { 0.9 } else { 1.0 };
        let format = self.factory.CreateTextFormat(
            self.family(style.mono || code, weight),
            self.fonts.as_ref(),
            DWRITE_FONT_WEIGHT(weight),
            if run.marks & ITALIC != 0 { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL },
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let layout = self.factory.CreateTextLayout(&units, &format, 100_000.0, size * 4.0)?;
        if run.marks & STRIKE != 0 {
            layout.SetStrikethrough(true, DWRITE_TEXT_RANGE { startPosition: 0, length: units.len() as u32 })?;
        }
        Ok(layout)
    }

    /// A one-line label for the code header.
    pub(crate) unsafe fn label(
        &self,
        text: &str,
        size: f32,
        weight: i32,
        mono: bool,
    ) -> windows::core::Result<IDWriteTextLayout> {
        let format = self.factory.CreateTextFormat(
            self.family(mono, weight),
            self.fonts.as_ref(),
            DWRITE_FONT_WEIGHT(weight),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let text: Vec<u16> = text.encode_utf16().collect();
        self.factory
            .CreateTextLayout(&text, &format, 10_000.0, size * 2.0)
    }

    pub unsafe fn block(
        &self,
        block: &Block,
        pictures: Option<&reader::Pictures>,
        width: f32,
        zoom: f32,
        spacing: Spacing,
        callout: bool,
        columns: Option<&[f32]>,
        collapsed: bool,
        summary: Option<bool>,
    ) -> windows::core::Result<Tile> {
        let mut style = Style::for_block(block, self.reading);
        if summary.is_some() {
            // A `<details>` summary reads semi-bold, as GTK's.
            style.weight = style.weight.max(650);
        }
        let em = self.reading.size as f32;
        let quoted = callout || block.quote_depth > 0;
        // As on GTK: a list item's marker hangs in its own column (1.5 em),
        // so wrapped lines line up with the item's text, not the bullet.
        let hang = (1.5 * em).round();
        let indent =
            (f32::from(block.list_depth.min(8)) * hang + if quoted { 23.0 } else { 0.0 }) * zoom;
        let table = columns.is_some();
        let code = block.kind == BlockKind::Code;
        let padding = if code {
            20.0 * zoom
        } else if table {
            12.0 * zoom
        } else {
            0.0
        };
        let width =
            (width - indent - padding * 2.0 - if quoted { 20.0 * zoom } else { 0.0 }).max(1.0);
        let mut y = spacing.above * zoom;
        let mut task = None;
        let mut lines = Vec::new();
        let mut scroll_width = 0.0_f32;
        let mut header = None;
        let mut fold = None;
        let mut disclosure = None;
        let headed =
            code && !matches!(
                block.language.as_str(),
                "mermaid" | "svg" | "smd-chart" | "smd-tree" | "smd-diagram" | "smd-steps"
            ) && !pictures.is_some_and(|pictures| pictures.images.contains_key(&reader::DIAGRAM));

        if headed {
            // GTK's code card: a header row sized in the reading em, then the
            // source wrapped at full mono size with continuation rows hung in.
            let label = (em * 0.55).max(11.0);
            let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            let source = source.trim_end_matches('\n').to_owned();
            let rows = source.split('\n').count();
            let count = if rows == 1 {
                "1 line".to_owned()
            } else {
                format!("{rows} lines")
            };
            let count = self.label(&count, label * zoom, 500, false)?;
            let language = (!block.language.is_empty())
                .then(|| self.label(&block.language, label * 0.92 * zoom, 700, true))
                .transpose()?;
            let height = (label * 3.4).round() * zoom;
            header = Some(CodeHeader {
                top: y,
                height,
                em: label * zoom,
                language,
                count,
                collapsed,
                source: source.clone(),
                runnable: matches!(
                    block.language.to_ascii_lowercase().as_str(),
                    "python" | "py"
                ),
            });
            y += height;
            if !collapsed {
                let run = block.runs.first();
                let advance = style.size * 0.6 * zoom;
                let hang = 2.0 * advance;
                let colours = crate::syntax::spans(&block.language, &source);
                let mut units = Vec::with_capacity(source.len() + 1);
                let mut at = 0u32;
                for ch in source.chars() {
                    units.push(at);
                    at += ch.len_utf16() as u32;
                }
                units.push(at);
                let colours: Vec<(u32, u32, crate::syntax::Kind)> = colours
                    .into_iter()
                    .map(|(from, to, kind)| {
                        (
                            units[from.min(units.len() - 1)],
                            units[to.min(units.len() - 1)],
                            kind,
                        )
                    })
                    .collect();
                let mut offset = 0u32;
                for text in source.split('\n') {
                    let mut rest = text;
                    let mut start = offset;
                    let mut first = true;
                    loop {
                        let shift = if first { 0.0 } else { hang };
                        let mut line = self.line(
                            &[Fragment::code(rest, start, run)],
                            style,
                            width - shift,
                            zoom,
                            false,
                        )?;
                        let mut taken = rest.encode_utf16().count() as u32;
                        if let Some(length) = line.first_row() {
                            let mut bytes = 0;
                            let mut seen = 0;
                            for ch in rest.chars() {
                                if seen >= length {
                                    break;
                                }
                                seen += ch.len_utf16() as u32;
                                bytes += ch.len_utf8();
                            }
                            if bytes > 0 && bytes < rest.len() {
                                line = self.line(
                                    &[Fragment::code(&rest[..bytes], start, run)],
                                    style,
                                    width - shift,
                                    zoom,
                                    true,
                                )?;
                                taken = seen;
                                rest = &rest[bytes..];
                            } else {
                                rest = "";
                            }
                        } else {
                            rest = "";
                        }
                        for &(from, to, kind) in &colours {
                            let from = from.max(start);
                            let to = to.min(start + taken);
                            if from < to {
                                line.syntax.push((
                                    DWRITE_TEXT_RANGE {
                                        startPosition: from - start,
                                        length: to - from,
                                    },
                                    kind,
                                ));
                                if kind == crate::syntax::Kind::Comment {
                                    let _ = line.layout.SetFontStyle(
                                        DWRITE_FONT_STYLE_ITALIC,
                                        DWRITE_TEXT_RANGE {
                                            startPosition: from - start,
                                            length: to - from,
                                        },
                                    );
                                }
                            }
                        }
                        line.x = indent + padding + shift;
                        line.y = y;
                        y += line.height;
                        lines.push(line);
                        start += taken;
                        first = false;
                        if rest.is_empty() {
                            break;
                        }
                    }
                    offset += text.encode_utf16().count() as u32 + 1;
                }
                y += padding;
            }
        } else if let Some(columns) = columns {
            let cells = cells(block, pictures);
            let mut x = padding;
            let mut height = 0.0_f32;
            for (cell, &column) in cells.iter().zip(columns) {
                let mut line = self.line(cell, style, column - 2.0 * padding, zoom, false)?;
                line.x = indent + x;
                line.y = y + 12.0 * zoom;
                height = height.max(line.height);
                lines.push(line);
                x += column;
            }
            scroll_width = columns.iter().sum();
            y += height + 24.0 * zoom;
        } else if let Some(picture) =
            pictures.and_then(|pictures| pictures.images.get(&reader::DIAGRAM))
        {
            lines.push(self.line(
                &[Fragment::picture(picture, &block.runs)],
                style,
                width,
                zoom,
                true,
            )?);
            lines[0].x = indent + padding + ((width - lines[0].width) * 0.5).max(0.0);
            lines[0].y = y;
            y += lines[0].height;
            scroll_width = lines[0].width + padding * 2.0;
        } else {
            let mut fragments = fragments(block, pictures);
            // A `<details>` summary: its ▸/▾ sits in a gutter before the text.
            let gutter = if summary.is_some() { (1.3 * em).round() * zoom } else { 0.0 };
            let indent = indent + gutter;
            let width = (width - gutter).max(1.0);
            let aligned = |line: &mut Line| {
                if block.align != Align::Start {
                    let alignment = if block.align == Align::Center {
                        DWRITE_TEXT_ALIGNMENT_CENTER
                    } else {
                        DWRITE_TEXT_ALIGNMENT_TRAILING
                    };
                    if line.layout.SetTextAlignment(alignment).is_ok() {
                        // The row spans the column, so hits reach its text.
                        line.width = width;
                    }
                }
            };
            // Pictures and display maths centre in the column unless the
            // block is aligned to its end.
            let picture_fraction = if block.align == Align::Start {
                0.5
            } else {
                crate::projection::align_fraction(block.align)
            };
            let first_line = lines.len();
            let mut marker_line = None;
            let mut task_checked = None;
            let mut task_shift = 0.0_f32;
            if let Some((marker, cut)) = list_marker(block) {
                if let Some(first) = fragments.first_mut().filter(|_| is_task(marker)) {
                    // A task's box is drawn, not printed: the glyph stays in the
                    // block's text for copy, search and screen readers.
                    task_checked = Some(marker == "☑");
                    first.start += first.text[..cut].encode_utf16().count() as u32;
                    first.text = &first.text[cut..];
                } else if let Some(first) = fragments.first_mut() {
                    let bullet = marker.chars().count() == 1;
                    let marker_style = Style {
                        size: if bullet { style.size * 1.4 } else { style.size },
                        ..style
                    };
                    let part = Fragment {
                        start: 0,
                        text: marker,
                        run: first.run,
                        picture: None,
                        reserve: None,
            html_width: None,
                        media_slot: None,
                        rejected: false,
                    };
                    let mut line = self.line(&[part], marker_style, hang * zoom, zoom, true)?;
                    line.x = indent - hang * zoom;
                    first.start += first.text[..cut].encode_utf16().count() as u32;
                    first.text = &first.text[cut..];
                    // An ordered task (`1. [ ] …`): the drawn box follows the
                    // number, as GTK's "1. ☐ "; the text moves right when
                    // number and box need more than the hanging column.
                    if let Some(glyph) = ["☐ ", "☑ "].into_iter().find(|glyph| !bullet && first.text.starts_with(*glyph)) {
                        task_checked = Some(glyph == "☑ ");
                        first.start += glyph.encode_utf16().count() as u32;
                        first.text = &first.text[glyph.len()..];
                        let em = style.size * zoom;
                        let text_left = line.x + line.width + 0.28 * em + crate::task_box::TaskGeometry::new(em, 0.0, 0.0).size + 0.5 * em;
                        task_shift = (text_left - indent).max(0.0);
                    }
                    marker_line = Some(line);
                }
            }
            let indent = indent + task_shift;
            let width = (width - task_shift).max(1.0);
            let text_from = lines.len();
            if block.callout_start.is_some() {
                let (title, body) = callout_parts(fragments);
                let title_style = Style {
                    size: style.size * 0.89,
                    weight: 800,
                    ..style
                };
                let title_indent = (1.65 * 0.89 * em).round() * zoom;
                // `[!kind]-` folds to its title, `[!kind]+` can fold (as Obsidian);
                // the chevron sits at the row's end.
                let folded = collapsed && block.callout_fold.is_some();
                let chevron = if block.callout_fold.is_some() { 1.8 * em * zoom } else { 0.0 };
                let mut line = self.line(&title, title_style, width - title_indent - chevron, zoom, false)?;
                line.x = indent + title_indent;
                line.y = y;
                let gap = (0.55 * 0.89 * em).round() * zoom;
                fold = block.callout_fold.map(|_| (line.y, line.height, folded));
                y += line.height + if body.is_empty() || folded { 0.0 } else { gap };
                lines.push(line);
                fragments = if folded { Vec::new() } else { body };
            }
            let mut start = 0;
            for (index, fragment) in fragments.iter().enumerate().filter(|(_, part)| {
                part.run
                    .is_some_and(|run| matches!(run.kind, RunKind::DisplayMath | RunKind::Image))
            }) {
                if index > start {
                    let mut line =
                        self.line(&fragments[start..index], style, width, zoom, false)?;
                    aligned(&mut line);
                    line.x = indent + padding;
                    line.y = y;
                    y += line.height;
                    lines.push(line);
                }
                let gap = if fragment
                    .run
                    .is_some_and(|run| run.kind == RunKind::DisplayMath)
                {
                    17.0 * zoom
                } else {
                    6.0 * zoom
                };
                let mut line =
                    self.line(std::slice::from_ref(fragment), style, width, zoom, true)?;
                line.x = indent + padding + (width - line.width).max(0.0) * picture_fraction;
                line.y = y + gap;
                // `\tag{…}`: the number at the right margin, as MathJax.
                let number = fragment.run.and_then(|run| run.tag.as_deref()).map(|tag| {
                    self.line(&[Fragment::code(tag, fragment.start, None)], style, width, zoom, false)
                });
                if let Some(Ok(mut number)) = number {
                    number.x = indent + padding + width - number.width;
                    number.y = line.y + (line.height - number.height).max(0.0) / 2.0;
                    line.x = line.x.min(number.x - line.width - 12.0 * zoom).max(indent + padding);
                    lines.push(number);
                }
                y += line.height + 2.0 * gap;
                scroll_width = scroll_width.max(line.width + padding * 2.0);
                lines.push(line);
                start = index + 1;
            }
            if start < fragments.len() || lines.is_empty() && block.kind != BlockKind::Rule {
                let mut line = self.line(&fragments[start..], style, width, zoom, false)?;
                aligned(&mut line);
                line.x = indent + padding;
                line.y = y;
                y += line.height;
                lines.push(line);
            }
            // The marker sits on the first text line's baseline.
            if let Some(mut marker) = marker_line {
                if let Some(first) = lines.get(text_from) {
                    marker.y = first.y + first_baseline(&first.layout) - first_baseline(&marker.layout);
                    lines.insert(text_from, marker);
                }
            }
            if let (Some(checked), Some(first)) = (task_checked, lines.get(text_from)) {
                let baseline = first.y + first_baseline(&first.layout);
                task = Some(TaskMark { geometry: TaskGeometry::new(style.size * zoom, indent, baseline), checked });
            }
            if let (Some(open), Some(first)) = (summary, lines.get(first_line)) {
                let row = first_row_height(&first.layout).min(first.height);
                disclosure = Some((indent - gutter, first.y, gutter, row, open));
            }
        }
        let body_bottom = y;
        let rule = match (block.kind, block.level) {
            (BlockKind::Rule, _) => {
                y += 2.0 * zoom;
                Some((body_bottom + 8.2 * zoom, 1.1, true))
            }
            (BlockKind::Heading, 2) => {
                let offset = style.size * 0.36;
                y += (offset + 1.0) * zoom;
                Some((body_bottom + offset * zoom, 1.0, false))
            }
            _ => None,
        };
        y += spacing.below * zoom;
        Ok(Tile {
            lines,
            height: y,
            body_bottom,
            rule,
            diagram: pictures
                .is_some_and(|pictures| pictures.images.contains_key(&reader::DIAGRAM)),
            code: header,
            fold,
            summary: disclosure,
            task,
            overflow: (scroll_width + indent - width - padding * 2.0 - indent).max(0.0),
        })
    }

    pub unsafe fn columns<'a>(
        &self,
        rows: impl Iterator<Item = (&'a Block, Option<&'a reader::Pictures>)>,
        picture_widths: &[f32],
        available: f32,
        zoom: f32,
    ) -> windows::core::Result<Vec<f32>> {
        // The rule every Reze reader shares (smd_document::table_layout).
        let mut natural = Vec::<f32>::new();
        let mut objects = Vec::<f32>::new();
        let mut words = Vec::<f32>::new();
        let mut em = 16.0 * zoom;
        for (block, pictures) in rows {
            let style = Style::for_block(block, self.reading);
            em = style.size * zoom;
            for (index, cell) in cells(block, pictures).iter().enumerate() {
                if natural.len() <= index {
                    natural.push(0.0);
                    words.push(0.0);
                    let picture = picture_widths.get(index).copied().unwrap_or(0.0);
                    objects.push(if picture > 0.0 { (picture + 24.0) * zoom } else { 0.0 });
                }
                let line = self.line(cell, style, 1.0, zoom, true)?;
                // Leave room for DirectWrite's cluster rounding at the edge
                // of an exactly fitted cell.
                natural[index] = natural[index].max(line.width.ceil() + 25.0 * zoom);
                let graphic = line
                    .graphics
                    .iter()
                    .map(|graphic| graphic.width)
                    .fold(0.0, f32::max);
                if graphic > 0.0 {
                    objects[index] = objects[index].max(graphic + 24.0 * zoom);
                }
                // The longest word, in proportion to the cell's one-line width.
                let text: String = cell.iter().map(|fragment| fragment.text).collect();
                let chars = text.chars().count().max(1) as f32;
                let longest = text.split_whitespace().map(|word| word.chars().count()).max().unwrap_or(0) as f32;
                words[index] = words[index].max(line.width * longest / chars + 24.0 * zoom);
            }
        }
        use smd_document::table_layout::{table_column_widths, ColumnMeasure};
        let measures: Vec<ColumnMeasure> = (0..natural.len())
            .map(|index| ColumnMeasure {
                longest_word: words[index].max(58.0 * zoom),
                widest_object: objects[index],
                one_line: natural[index].max(objects[index]),
            })
            .collect();
        Ok(table_column_widths(&measures, available, em).0)
    }
}

impl Drop for Typography {
    fn drop(&mut self) {
        if let Some(loader) = &self.loader {
            self.fonts.take();
            unsafe {
                let _ = self.factory.UnregisterFontFileLoader(loader);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    leading: f32,
    weight: i32,
    mono: bool,
}

impl Style {
    fn for_block(block: &Block, reading: Reading) -> Self {
        let level = usize::from(block.level.saturating_sub(1).min(5));
        let em = reading.size as f32;
        let size = match block.kind {
            BlockKind::Heading => HEADINGS[level].size(em),
            BlockKind::Code => em * 0.88,
            _ => em,
        };
        Self {
            size,
            // Pango's line-height multiplies the CSS font size. DirectWrite
            // proportional line spacing multiplies the Manrope line box.
            leading: if block.kind == BlockKind::Heading && level < 3 {
                1.23 / 1.366
            } else if block.kind == BlockKind::Code {
                reading.leading / 1.32
            } else {
                reading.leading / 1.366
            },
            weight: match block.kind {
                BlockKind::Heading if level == 0 => 800,
                BlockKind::Heading => 700,
                BlockKind::TableRow if block.table_header => 650,
                _ => 400,
            },
            mono: block.kind == BlockKind::Code,
        }
    }
}

#[derive(Clone, Copy)]
struct Heading {
    scale: f32,
    above: f32,
    below: f32,
}

impl Heading {
    const fn new(scale: f32, above: f32, below: f32) -> Self {
        Self {
            scale,
            above,
            below,
        }
    }

    fn size(self, em: f32) -> f32 {
        self.scale * em
    }
}

// Sizes and CSS margin multipliers from the GTK reader.
const HEADINGS: [Heading; 6] = [
    Heading::new(2.0, 0.25, 0.67),
    Heading::new(1.5, 1.75, 0.83),
    Heading::new(1.17, 1.75, 1.0),
    Heading::new(1.0, 1.33, 1.33),
    Heading::new(0.83, 1.67, 1.67),
    Heading::new(0.67, 2.33, 2.33),
];

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Spacing {
    pub above: f32,
    pub below: f32,
    pub callout_inset: f32,
}

pub fn spacing(blocks: &[Block], callouts: &[Option<usize>], reading: Reading) -> Vec<Spacing> {
    let em = reading.size as f32;
    let callout_margin = 1.55 * em;
    let mut previous_margin = 0.0_f32;
    let mut previous_kind = None;
    let mut previous_list = false;
    let mut previous_callout = None;
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let callout = callouts[index];
            let opens = callout.is_some() && callout != previous_callout;
            let closes = callout.is_some() && callouts.get(index + 1).copied().flatten() != callout;
            let next = blocks.get(index + 1);
            let list = block.list_depth > 0;
            let (mut top, mut bottom) = match block.kind {
                BlockKind::Heading => {
                    let heading = HEADINGS[usize::from(block.level.clamp(1, 6) - 1)];
                    (
                        heading.above * heading.size(em),
                        heading.below * heading.size(em),
                    )
                }
                BlockKind::Rule => (0.5 * em, 0.5 * em),
                BlockKind::TableRow => (
                    if previous_kind != Some(BlockKind::TableRow) || block.table_header {
                        1.4 * em
                    } else {
                        0.0
                    },
                    if next
                        .is_some_and(|next| next.kind == BlockKind::TableRow && !next.table_header)
                    {
                        0.0
                    } else {
                        1.4 * em
                    },
                ),
                BlockKind::Code => {
                    let margin = match block.language.to_ascii_lowercase().as_str() {
                        "svg" | "mermaid" => 1.5 * em,
                        "smd-steps" => 1.45 * em,
                        _ => 16.0,
                    };
                    (margin, margin)
                }
                BlockKind::Paragraph if callout.is_some() => (0.4 * em, 0.45 * em),
                _ => (0.95 * em, 0.95 * em),
            };
            if list {
                top = if previous_list || block.list_depth > 1 {
                    0.0
                } else {
                    em
                };
                bottom = if next.is_some_and(|next| next.list_depth > 0) {
                    0.0
                } else {
                    em
                };
            }
            let callout_inset = if opens {
                previous_margin.max(callout_margin)
            } else {
                0.0
            };
            let above = if opens {
                callout_inset + 13.0 + 0.25 * 0.89 * em
            } else {
                previous_margin.max(top)
            };
            let below = if closes { 14.0 + 0.3 * em } else { 0.0 };
            previous_margin = if closes { callout_margin } else { bottom };
            previous_kind = Some(block.kind);
            previous_list = list;
            previous_callout = callout;
            Spacing {
                above: above.round(),
                below: below.round(),
                callout_inset: callout_inset.round(),
            }
        })
        .collect()
}

pub struct Graphic {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub picture: Arc<Picture>,
    pub media_slot: Option<usize>,
    /// The TeX of a formula picture, for "Copy TeX".
    pub tex: Option<String>,
}

/// A `<sub>`/`<sup>` run, drawn by the surface at (x, y) in its line.
pub struct Raised {
    pub x: f32,
    pub y: f32,
    pub layout: IDWriteTextLayout,
    pub link: bool,
}

type RaisedPending = (u32, IDWriteTextLayout, DWRITE_INLINE_OBJECT_METRICS, bool);

/// The top of an inline object at text `position` whose baseline is
/// `baseline` below its top, from the row metrics of its layout.
fn row_top(rows: &[DWRITE_LINE_METRICS], position: u32, baseline: f32) -> f32 {
    let mut remaining = position;
    let mut top = 0.0;
    for row in rows {
        if remaining < row.length {
            return top + row.baseline - baseline;
        }
        top += row.height;
        remaining -= row.length;
    }
    top
}

/// The width an `<img width height>` asks for, given the picture's aspect
/// (as GTK's `html_width`).
fn html_width(width: Option<u32>, height: Option<u32>, aspect: f32) -> Option<f32> {
    match (width, height) {
        (Some(width), _) => Some(width as f32),
        (None, Some(height)) if aspect.is_finite() && aspect > 0.0 => Some(height as f32 * aspect),
        _ => None,
    }
}

pub struct Line {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub layout: IDWriteTextLayout,
    pub graphics: Vec<Graphic>,
    pub rejected: Vec<DWRITE_TEXT_RANGE>,
    /// Inline code runs, drawn on a tonal pill.
    pub pills: Vec<DWRITE_TEXT_RANGE>,
    /// Spacing added outside each pill's ends, excluded from its box.
    pub pill_gap: f32,
    /// Links, drawn in the accent as GTK does.
    pub links: Vec<DWRITE_TEXT_RANGE>,
    /// Code colouring as layout ranges, painted with the reader's palette.
    pub syntax: Vec<(DWRITE_TEXT_RANGE, crate::syntax::Kind)>,
    selection: Vec<SelectionSpan>,
    /// `<sub>`/`<sup>` runs, painted over their inline objects.
    pub raised: Vec<Raised>,
}

struct SelectionSpan {
    shaped: Range<u32>,
    projected: Range<u32>,
}

impl Line {
    /// Each link's boxes on this line, from the line's origin.
    pub unsafe fn link_boxes(&self) -> Vec<Vec<[f32; 4]>> {
        self.links
            .iter()
            .map(|range| {
                let mut needed = 0;
                let _ = self.layout.HitTestTextRange(range.startPosition, range.length, 0.0, 0.0, None, &mut needed);
                let mut hits = vec![DWRITE_HIT_TEST_METRICS::default(); needed as usize];
                if needed == 0 || self.layout.HitTestTextRange(range.startPosition, range.length, 0.0, 0.0, Some(&mut hits), &mut needed).is_err() {
                    return Vec::new();
                }
                hits.iter().take(needed as usize).map(|hit| [hit.left, hit.top, hit.width, hit.height]).collect()
            })
            .collect()
    }

    /// A highlight no taller than the text: rows grown by a tall inline
    /// formula keep their highlight on the text's own box, as GTK's.
    pub unsafe fn hug(&self, rect: &DWRITE_HIT_TEST_METRICS) -> DWRITE_HIT_TEST_METRICS {
        let mut out = *rect;
        let mut size = 0.0;
        if self
            .layout
            .GetFontSize(rect.textPosition, &mut size, None)
            .is_err()
        {
            return out;
        }
        if size <= 0.0 || rect.height <= size * 1.6 {
            return out;
        }
        let mut count = 0;
        let _ = self.layout.GetLineMetrics(None, &mut count);
        let mut rows = vec![DWRITE_LINE_METRICS::default(); count as usize];
        if self
            .layout
            .GetLineMetrics(Some(&mut rows), &mut count)
            .is_err()
        {
            return out;
        }
        let mut top = 0.0;
        for row in &rows {
            if (top - rect.top).abs() < 0.5 || top + row.height > rect.top + rect.height * 0.5 {
                let baseline = top + row.baseline;
                let ascent = size * 1.02;
                out.top = baseline - ascent;
                out.height = ascent + size * 0.32;
                break;
            }
            top += row.height;
        }
        out
    }

    /// Boxes behind inline code, one per row it spans. Built from caret
    /// positions, which every DirectWrite (Wine's too) reports.
    pub unsafe fn pill_rects(&self) -> Vec<[f32; 4]> {
        let mut boxes = Vec::new();
        for range in &self.pills {
            let caret = |position: u32, trailing: bool| {
                let (mut x, mut y) = (0.0, 0.0);
                let mut hit = DWRITE_HIT_TEST_METRICS::default();
                self.layout
                    .HitTestTextPosition(position, trailing, &mut x, &mut y, &mut hit)
                    .ok()
                    .map(|_| (x, hit.top, hit.height))
            };
            let (Some((x0, top0, h0)), Some((x1, top1, h1))) = (
                caret(range.startPosition, false),
                caret(range.startPosition + range.length - 1, true),
            ) else {
                continue;
            };
            let (x0, x1) = (x0 + self.pill_gap, x1 - self.pill_gap);
            if (top0 - top1).abs() < 1.0 {
                boxes.push([x0, top0, (x1 - x0).max(1.0), h0]);
            } else {
                boxes.push([x0, top0, self.width - x0, h0]);
                boxes.push([0.0, top1, x1, h1]);
            }
        }
        boxes
    }

    /// Where each link's underline runs, one [left, baseline, width] per
    /// row it spans.
    pub unsafe fn link_rows(&self) -> Vec<[f32; 3]> {
        let mut count = 0;
        let _ = self.layout.GetLineMetrics(None, &mut count);
        let mut rows = vec![DWRITE_LINE_METRICS::default(); count as usize];
        if count == 0 || self.layout.GetLineMetrics(Some(&mut rows), &mut count).is_err() {
            return Vec::new();
        }
        let mut tops = Vec::with_capacity(rows.len());
        let mut top = 0.0;
        for row in &rows {
            tops.push((top, top + row.baseline));
            top += row.height;
        }
        let mut out = Vec::new();
        for range in &self.links {
            let mut needed = 0;
            let _ = self.layout.HitTestTextRange(range.startPosition, range.length, 0.0, 0.0, None, &mut needed);
            let mut hits = vec![DWRITE_HIT_TEST_METRICS::default(); needed as usize];
            if needed == 0 || self.layout.HitTestTextRange(range.startPosition, range.length, 0.0, 0.0, Some(&mut hits), &mut needed).is_err() {
                continue;
            }
            for hit in hits.iter().take(needed as usize) {
                let baseline = tops
                    .iter()
                    .min_by(|a, b| (a.0 - hit.top).abs().total_cmp(&(b.0 - hit.top).abs()))
                    .map_or(hit.top + hit.height * 0.8, |row| row.1);
                out.push([hit.left, baseline, hit.width]);
            }
        }
        out
    }

    /// The text units on the first row, when the layout wrapped.
    unsafe fn first_row(&self) -> Option<u32> {
        let mut count = 0;
        let _ = self.layout.GetLineMetrics(None, &mut count);
        if count < 2 {
            return None;
        }
        let mut rows = vec![DWRITE_LINE_METRICS::default(); count as usize];
        self.layout
            .GetLineMetrics(Some(&mut rows), &mut count)
            .ok()?;
        Some(rows[0].length).filter(|&length| length > 0)
    }

    pub unsafe fn hit(&self, x: f32, y: f32) -> Option<u32> {
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        let mut trailing = BOOL(0);
        let mut inside = BOOL(0);
        self.layout
            .HitTestPoint(x, y, &mut trailing, &mut inside, &mut hit)
            .ok()?;
        let index = hit.textPosition + if trailing.as_bool() { hit.length } else { 0 };
        self.selection
            .iter()
            .find(|span| index <= span.shaped.end)
            .map(|span| {
                if span.shaped.len() == span.projected.len() {
                    span.projected.start + index.saturating_sub(span.shaped.start)
                } else if index == span.shaped.end {
                    span.projected.end
                } else {
                    span.projected.start
                }
            })
    }

    pub unsafe fn selection_rects(&self, range: Range<u32>) -> Vec<DWRITE_HIT_TEST_METRICS> {
        let (mut start, mut end) = (u32::MAX, 0);
        for span in &self.selection {
            let from = range.start.max(span.projected.start);
            let to = range.end.min(span.projected.end);
            if from >= to {
                continue;
            }
            if span.shaped.len() == span.projected.len() {
                start = start.min(span.shaped.start + from - span.projected.start);
                end = end.max(span.shaped.start + to - span.projected.start);
            } else {
                start = start.min(span.shaped.start);
                end = end.max(span.shaped.end);
            }
        }
        if start >= end {
            return Vec::new();
        }
        let mut count = 0;
        let _ = self
            .layout
            .HitTestTextRange(start, end - start, 0.0, 0.0, None, &mut count);
        let mut rects = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
        if self
            .layout
            .HitTestTextRange(start, end - start, 0.0, 0.0, Some(&mut rects), &mut count)
            .is_err()
        {
            return Vec::new();
        }
        rects
    }
}

pub struct Tile {
    pub lines: Vec<Line>,
    pub height: f32,
    pub body_bottom: f32,
    pub rule: Option<(f32, f32, bool)>,
    pub diagram: bool,
    pub overflow: f32,
    /// The header row of a code block: caret, language chip, line count, copy.
    pub code: Option<CodeHeader>,
    /// A foldable callout's title row (top, height, folded), from the tile's top.
    pub fold: Option<(f32, f32, bool)>,
    /// A `<details>` summary's disclosure triangle: (left, top, width,
    /// height, open), from the tile's origin.
    pub summary: Option<(f32, f32, f32, f32, bool)>,
    /// A task list item's drawn box, from the tile's origin.
    pub task: Option<TaskMark>,
}

pub use crate::task_box::TaskGeometry;

pub struct TaskMark {
    pub geometry: TaskGeometry,
    pub checked: bool,
}

fn is_task(marker: &str) -> bool {
    marker == "☐" || marker == "☑"
}

impl Tile {
    /// A block folded away inside a callout: no lines, no height.
    pub fn hidden() -> Self {
        Self { lines: Vec::new(), height: 0.0, body_bottom: 0.0, rule: None, diagram: false, overflow: 0.0, code: None, fold: None, summary: None, task: None }
    }
}

pub struct CodeHeader {
    /// Height of the header row, from the tile's top (after spacing above).
    pub top: f32,
    pub height: f32,
    pub em: f32,
    pub language: Option<IDWriteTextLayout>,
    pub count: IDWriteTextLayout,
    pub collapsed: bool,
    /// The block's source as copied: its lines without the closing newline.
    pub source: String,
    /// A Python cell: the header has a Run button.
    pub runnable: bool,
}

#[derive(Clone)]
struct Fragment<'a> {
    start: u32,
    text: &'a str,
    run: Option<&'a Run>,
    picture: Option<Arc<Picture>>,
    reserve: Option<[f32; 3]>,
    /// `<img width height>`: the width asked for, in CSS px.
    html_width: Option<f32>,
    media_slot: Option<usize>,
    rejected: bool,
}

impl<'a> Fragment<'a> {
    fn code(text: &'a str, start: u32, run: Option<&'a Run>) -> Self {
        Self {
            start,
            text,
            run,
            picture: None,
            reserve: None,
            html_width: None,
            media_slot: None,
            rejected: false,
        }
    }

    fn picture(picture: &Arc<Picture>, runs: &'a [Run]) -> Self {
        Self {
            start: 0,
            text: runs.first().map_or("", |run| &run.text),
            run: None,
            picture: Some(picture.clone()),
            reserve: None,
            html_width: None,
            media_slot: Some(usize::MAX),
            rejected: false,
        }
    }
}

/// A list item's marker, by depth as GTK draws it (•, ◦, ▪) or its number,
/// and how many bytes of the first run it replaces.
fn list_marker(block: &Block) -> Option<(&'static str, usize)> {
    if block.list_depth == 0 {
        return None;
    }
    let first = block.runs.first()?.text.as_str();
    for task in ["☐ ", "☑ "] {
        if first.starts_with(task) {
            return Some((task.trim_end(), task.len()));
        }
    }
    if first.starts_with("• ") {
        let bullet = match block.list_depth {
            0 | 1 => "•",
            2 => "◦",
            _ => "▪",
        };
        return Some((bullet, "• ".len()));
    }
    let digits = first.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits < 4 && (first[digits..].starts_with(". ") || first[digits..].starts_with(") ")) {
        // Numbers come from a fixed table so the marker can borrow 'static.
        const NUMBERS: [&str; 100] = [
            "0.", "1.", "2.", "3.", "4.", "5.", "6.", "7.", "8.", "9.", "10.", "11.", "12.", "13.", "14.", "15.", "16.", "17.", "18.", "19.",
            "20.", "21.", "22.", "23.", "24.", "25.", "26.", "27.", "28.", "29.", "30.", "31.", "32.", "33.", "34.", "35.", "36.", "37.", "38.", "39.",
            "40.", "41.", "42.", "43.", "44.", "45.", "46.", "47.", "48.", "49.", "50.", "51.", "52.", "53.", "54.", "55.", "56.", "57.", "58.", "59.",
            "60.", "61.", "62.", "63.", "64.", "65.", "66.", "67.", "68.", "69.", "70.", "71.", "72.", "73.", "74.", "75.", "76.", "77.", "78.", "79.",
            "80.", "81.", "82.", "83.", "84.", "85.", "86.", "87.", "88.", "89.", "90.", "91.", "92.", "93.", "94.", "95.", "96.", "97.", "98.", "99.",
        ];
        let number: usize = first[..digits].parse().ok()?;
        return NUMBERS.get(number).map(|marker| (*marker, digits + 2));
    }
    None
}

/// The first row's height in a text layout.
unsafe fn first_row_height(layout: &IDWriteTextLayout) -> f32 {
    let mut count = 0;
    let _ = layout.GetLineMetrics(None, &mut count);
    let mut rows = vec![DWRITE_LINE_METRICS::default(); count.max(1) as usize];
    if layout.GetLineMetrics(Some(&mut rows), &mut count).is_err() {
        return 0.0;
    }
    rows[0].height
}

/// The first line's baseline in a text layout, from its top.
unsafe fn first_baseline(layout: &IDWriteTextLayout) -> f32 {
    let mut count = 0;
    let _ = layout.GetLineMetrics(None, &mut count);
    let mut rows = vec![DWRITE_LINE_METRICS::default(); count.max(1) as usize];
    if layout.GetLineMetrics(Some(&mut rows), &mut count).is_err() {
        return 0.0;
    }
    rows[0].baseline
}

fn fragments<'a>(block: &'a Block, pictures: Option<&reader::Pictures>) -> Vec<Fragment<'a>> {
    let mut start = 0;
    block
        .runs
        .iter()
        .enumerate()
        .map(|(index, run)| {
            let part = Fragment {
                start,
                text: &run.text,
                run: Some(run),
                media_slot: (run.kind == RunKind::Image).then_some(index),
                html_width: (run.kind == RunKind::Image)
                    .then(|| block.image_size(index))
                    .flatten()
                    .and_then(|size| {
                        let natural = pictures?.images.get(&index)?.dimensions();
                        html_width(size.width, size.height, natural[0] / natural[1].max(1.0))
                    }),
                picture: pictures
                    .and_then(|pictures| pictures.images.get(&index))
                    .cloned(),
                rejected: pictures.is_some_and(|pictures| pictures.rejected.contains(&index)),
                reserve: if pictures.is_none() {
                    match run.kind {
                        RunKind::Math => Some([
                            (run.text.chars().count() as f32 * 7.0).clamp(13.0, 160.0),
                            21.0,
                            4.0,
                        ]),
                        RunKind::DisplayMath => Some([100.0, 36.0, 5.0]),
                        _ => None,
                    }
                } else {
                    None
                },
            };
            start += run.text.encode_utf16().count() as u32;
            part
        })
        .collect()
}

fn callout_parts(fragments: Vec<Fragment<'_>>) -> (Vec<Fragment<'_>>, Vec<Fragment<'_>>) {
    let mut title = Vec::new();
    let mut body = Vec::new();
    let mut fragments = fragments.into_iter();
    for fragment in fragments.by_ref() {
        if let Some((label, text)) = fragment.text.split_once('\n') {
            if !label.is_empty() {
                title.push(Fragment {
                    text: label,
                    ..fragment.clone()
                });
            }
            if !text.is_empty() {
                body.push(Fragment {
                    start: fragment.start + label.encode_utf16().count() as u32 + 1,
                    text,
                    ..fragment
                });
            }
            break;
        }
        title.push(fragment);
    }
    body.extend(fragments);
    (title, body)
}

fn cells<'a>(block: &'a Block, pictures: Option<&reader::Pictures>) -> Vec<Vec<Fragment<'a>>> {
    let mut cells = vec![Vec::new()];
    for fragment in fragments(block, pictures) {
        if fragment.run.is_some_and(|run| run.kind == RunKind::Text) {
            let mut start = fragment.start;
            for (index, text) in fragment.text.split('\t').enumerate() {
                if index != 0 {
                    cells.push(Vec::new());
                }
                cells.last_mut().unwrap().push(Fragment {
                    start,
                    text,
                    run: fragment.run,
                    picture: None,
                    reserve: None,
            html_width: None,
                    media_slot: None,
                    rejected: fragment.rejected,
                });
                start += text.encode_utf16().count() as u32 + 1;
            }
        } else {
            cells.last_mut().unwrap().push(fragment);
        }
    }
    cells
}

pub fn widen_picture_columns(
    block: &Block,
    pictures: &reader::Pictures,
    widths: &mut Vec<f32>,
) -> bool {
    let mut changed = false;
    for (index, cell) in cells(block, Some(pictures)).iter().enumerate() {
        let width = cell
            .iter()
            .filter_map(|fragment| fragment.picture.as_ref())
            .map(|picture| picture.dimensions()[0])
            .fold(0.0, f32::max);
        if width > widths.get(index).copied().unwrap_or(0.0) {
            widths.resize(widths.len().max(index + 1), 0.0);
            widths[index] = width;
            changed = true;
        }
    }
    changed
}

// DirectWrite owns line breaking and baseline placement. Direct2D paints the
// corresponding image at the hit-tested inline bounds in the reader window.
#[implement(IDWriteInlineObject)]
struct Inline(DWRITE_INLINE_OBJECT_METRICS);

impl IDWriteInlineObject_Impl for Inline_Impl {
    fn Draw(
        &self,
        _: *const std::ffi::c_void,
        _: Ref<IDWriteTextRenderer>,
        _: f32,
        _: f32,
        _: BOOL,
        _: BOOL,
        _: Ref<IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn GetMetrics(&self) -> windows::core::Result<DWRITE_INLINE_OBJECT_METRICS> {
        Ok(self.0)
    }

    fn GetOverhangMetrics(&self) -> windows::core::Result<DWRITE_OVERHANG_METRICS> {
        Ok(DWRITE_OVERHANG_METRICS::default())
    }

    fn GetBreakConditions(
        &self,
        before: *mut DWRITE_BREAK_CONDITION,
        after: *mut DWRITE_BREAK_CONDITION,
    ) -> windows::core::Result<()> {
        unsafe {
            *before = DWRITE_BREAK_CONDITION_NEUTRAL;
            *after = DWRITE_BREAK_CONDITION_NEUTRAL;
        }
        Ok(())
    }
}

/// A table row's cells as Markdown source: tabs split cells, formulas come
/// back as `$…$`, inline code in backticks and line breaks as `<br>`.
pub fn row_markdown(block: &Block) -> String {
    let mut cells = vec![String::new()];
    for run in &block.runs {
        let cell = cells.last_mut().unwrap();
        match run.kind {
            RunKind::Math => cell.push_str(&format!("${}$", run.text)),
            RunKind::DisplayMath => cell.push_str(&format!("$${}$$", run.text)),
            RunKind::Code => cell.push_str(&format!("`{}`", run.text)),
            RunKind::Image => {
                cell.push_str(&format!("![]({})", run.target.as_deref().unwrap_or("")))
            }
            RunKind::Text => {
                for (index, part) in run.text.split('\t').enumerate() {
                    if index > 0 {
                        cells.push(String::new());
                    }
                    let part = part.replace('\n', "<br>").replace('|', "\\|");
                    // Header cells are bold by presentation, not by source.
                    let bold = run.marks & BOLD != 0 && !block.table_header;
                    let wrap = match (bold, run.marks & ITALIC != 0) {
                        _ if part.trim().is_empty() => "",
                        (true, true) => "***",
                        (true, false) => "**",
                        (false, true) => "*",
                        _ => "",
                    };
                    cells
                        .last_mut()
                        .unwrap()
                        .push_str(&format!("{wrap}{part}{wrap}"));
                }
            }
        }
    }
    let cells: Vec<_> = cells.iter().map(|cell| cell.trim()).collect();
    format!("| {} |", cells.join(" | "))
}

#[cfg(test)]
mod tests {
    use super::row_markdown;

    #[test]
    fn table_rows_copy_back_as_markdown() {
        let source = "| Term | Meaning |\n|---|---|\n| Line<br>break | **First** |\n| Fourier | $X(\\omega)$ and `x` |\n";
        let blocks = smd_document::rich_presentation(source);
        let rows: Vec<String> = blocks
            .iter()
            .filter(|block| block.kind == smd_document::BlockKind::TableRow)
            .map(row_markdown)
            .collect();
        assert_eq!(
            rows,
            [
                "| Term | Meaning |",
                "| Line<br>break | **First** |",
                "| Fourier | $X(\\omega)$ and `x` |",
            ]
        );
    }
}
