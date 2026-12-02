//! True vector rendering of SVG diagrams and formulas: a `usvg` tree is
//! converted once into GSK render nodes (path fills and strokes, gradients,
//! clips, masks and opacity), which the GPU renderer draws at native device
//! resolution at any zoom level, with no bitmap re-rendering. Only filter
//! effects and patterns, which GSK cannot express, fall back to a raster
//! of that one element.
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use resvg::{tiny_skia, usvg};

/// Device pixels per user unit for the rare raster fallbacks.
const FALLBACK_DENSITY: f32 = 4.0;

fn matrix(t: usvg::Transform) -> graphene::Matrix {
    graphene::Matrix::from_2d(
        f64::from(t.sx),
        f64::from(t.ky),
        f64::from(t.kx),
        f64::from(t.sy),
        f64::from(t.tx),
        f64::from(t.ty),
    )
}

fn apply(snapshot: &gtk::Snapshot, t: usvg::Transform) {
    if !t.is_identity() {
        snapshot.transform_matrix(&matrix(t));
    }
}

fn path(data: &tiny_skia::Path) -> gsk::Path {
    let builder = gsk::PathBuilder::new();
    for segment in data.segments() {
        match segment {
            tiny_skia::PathSegment::MoveTo(p) => builder.move_to(p.x, p.y),
            tiny_skia::PathSegment::LineTo(p) => builder.line_to(p.x, p.y),
            tiny_skia::PathSegment::QuadTo(a, p) => builder.quad_to(a.x, a.y, p.x, p.y),
            tiny_skia::PathSegment::CubicTo(a, b, p) => builder.cubic_to(a.x, a.y, b.x, b.y, p.x, p.y),
            tiny_skia::PathSegment::Close => builder.close(),
        }
    }
    builder.to_path()
}

fn rgba(color: usvg::Color, opacity: f32) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(color.red) / 255.0,
        f32::from(color.green) / 255.0,
        f32::from(color.blue) / 255.0,
        opacity.clamp(0.0, 1.0),
    )
}

fn rule(rule: usvg::FillRule) -> gsk::FillRule {
    match rule {
        usvg::FillRule::EvenOdd => gsk::FillRule::EvenOdd,
        usvg::FillRule::NonZero => gsk::FillRule::Winding,
    }
}

fn stroke_style(stroke: &usvg::Stroke) -> gsk::Stroke {
    let style = gsk::Stroke::new(stroke.width().get());
    style.set_line_cap(match stroke.linecap() {
        usvg::LineCap::Butt => gsk::LineCap::Butt,
        usvg::LineCap::Round => gsk::LineCap::Round,
        usvg::LineCap::Square => gsk::LineCap::Square,
    });
    style.set_line_join(match stroke.linejoin() {
        usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => gsk::LineJoin::Miter,
        usvg::LineJoin::Round => gsk::LineJoin::Round,
        usvg::LineJoin::Bevel => gsk::LineJoin::Bevel,
    });
    style.set_miter_limit(stroke.miterlimit().get());
    if let Some(dashes) = stroke.dasharray() {
        style.set_dash(dashes);
        style.set_dash_offset(stroke.dashoffset());
    }
    style
}

fn stops(stops: &[usvg::Stop], opacity: f32) -> Vec<gsk::ColorStop> {
    stops
        .iter()
        .map(|stop| gsk::ColorStop::new(stop.offset().get(), rgba(stop.color(), stop.opacity().get() * opacity)))
        .collect()
}

/// Paint the current clip (set by `push_fill`/`push_stroke`) with `paint`.
/// `area` is the shape's bounds in user space. Returns false for patterns.
fn paint(snapshot: &gtk::Snapshot, paint: &usvg::Paint, opacity: f32, area: tiny_skia::Rect) -> bool {
    match paint {
        usvg::Paint::Color(color) => {
            let bounds = graphene::Rect::new(area.x(), area.y(), area.width(), area.height());
            snapshot.append_color(&rgba(*color, opacity), &bounds);
            true
        }
        usvg::Paint::LinearGradient(gradient) => {
            snapshot.save();
            apply(snapshot, gradient.transform());
            let local = gradient
                .transform()
                .invert()
                .and_then(|inverse| area.transform(inverse))
                .unwrap_or(area);
            let bounds = graphene::Rect::new(local.x(), local.y(), local.width(), local.height());
            let (start, end) = (
                graphene::Point::new(gradient.x1(), gradient.y1()),
                graphene::Point::new(gradient.x2(), gradient.y2()),
            );
            let stops = stops(gradient.stops(), opacity);
            if gradient.spread_method() == usvg::SpreadMethod::Pad {
                snapshot.append_linear_gradient(&bounds, &start, &end, &stops);
            } else {
                snapshot.append_repeating_linear_gradient(&bounds, &start, &end, &stops);
            }
            snapshot.restore();
            true
        }
        usvg::Paint::RadialGradient(gradient) => {
            snapshot.save();
            apply(snapshot, gradient.transform());
            let local = gradient
                .transform()
                .invert()
                .and_then(|inverse| area.transform(inverse))
                .unwrap_or(area);
            let bounds = graphene::Rect::new(local.x(), local.y(), local.width(), local.height());
            let radius = gradient.r().get();
            let stops = stops(gradient.stops(), opacity);
            let center = graphene::Point::new(gradient.cx(), gradient.cy());
            if gradient.spread_method() == usvg::SpreadMethod::Pad {
                snapshot.append_radial_gradient(&bounds, &center, radius, radius, 0.0, 1.0, &stops);
            } else {
                snapshot.append_repeating_radial_gradient(&bounds, &center, radius, radius, 0.0, 1.0, &stops);
            }
            snapshot.restore();
            true
        }
        usvg::Paint::Pattern(_) => false,
    }
}

fn bounds_of(data: &tiny_skia::Path, extra: f32) -> tiny_skia::Rect {
    let b = data.bounds();
    tiny_skia::Rect::from_ltrb(b.left() - extra, b.top() - extra, b.right() + extra, b.bottom() + extra)
        .unwrap_or(b)
}

fn draw_fill(snapshot: &gtk::Snapshot, shape: &gsk::Path, node: &usvg::Path, fill: &usvg::Fill) {
    let opacity = fill.opacity().get();
    if let usvg::Paint::Color(color) = fill.paint() {
        snapshot.append_fill(shape, rule(fill.rule()), &rgba(*color, opacity));
        return;
    }
    snapshot.push_fill(shape, rule(fill.rule()));
    paint(snapshot, fill.paint(), opacity, bounds_of(node.data(), 1.0));
    snapshot.pop();
}

fn draw_stroke(snapshot: &gtk::Snapshot, shape: &gsk::Path, node: &usvg::Path, stroke: &usvg::Stroke) {
    let opacity = stroke.opacity().get();
    let style = stroke_style(stroke);
    if let usvg::Paint::Color(color) = stroke.paint() {
        snapshot.append_stroke(shape, &style, &rgba(*color, opacity));
        return;
    }
    snapshot.push_stroke(shape, &style);
    paint(snapshot, stroke.paint(), opacity, bounds_of(node.data(), stroke.width().get() * 2.0 + 4.0));
    snapshot.pop();
}

/// Rasterise one node (filters, patterns) at a high fixed density, in
/// painter order. `abs` maps the snapshot's current space to the root.
fn raster_fallback(snapshot: &gtk::Snapshot, node: &usvg::Node, abs: usvg::Transform) {
    let Some(bounds) = node.abs_layer_bounding_box() else { return };
    snapshot.save();
    if let Some(inverse) = abs.invert() {
        apply(snapshot, inverse);
    }
    let scale = FALLBACK_DENSITY;
    let limit = (48.0 * 1024.0 * 1024.0 / 4.0 / (bounds.width() * bounds.height() * scale * scale)).sqrt().min(1.0);
    let scale = scale * limit;
    let width = (bounds.width() * scale).ceil().max(1.0) as u32;
    let height = (bounds.height() * scale).ceil().max(1.0) as u32;
    let Some(mut pixels) = tiny_skia::Pixmap::new(width, height) else { return };
    let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, -bounds.x() * scale, -bounds.y() * scale);
    resvg::render_node(node, transform, &mut pixels.as_mut());
    let texture = gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &glib::Bytes::from_owned(pixels.take()),
        width as usize * 4,
    );
    snapshot.append_scaled_texture(
        &texture,
        gsk::ScalingFilter::Trilinear,
        &graphene::Rect::new(bounds.x(), bounds.y(), bounds.width(), bounds.height()),
    );
    snapshot.restore();
}

/// The union of a clip path's shapes, in the clip's user space.
fn clip_shape(clip: &usvg::ClipPath) -> Option<(gsk::Path, gsk::FillRule)> {
    let builder = gsk::PathBuilder::new();
    let mut fill_rule = None;
    fn collect(group: &usvg::Group, base: usvg::Transform, builder: &gsk::PathBuilder, fill_rule: &mut Option<gsk::FillRule>) {
        for child in group.children() {
            match child {
                usvg::Node::Path(shape) => {
                    let ts = base.pre_concat(group.transform());
                    if let Some(data) = shape.data().clone().transform(ts) {
                        builder.add_path(&path(&data));
                        fill_rule.get_or_insert(rule(shape.fill().map_or(usvg::FillRule::NonZero, usvg::Fill::rule)));
                    }
                }
                usvg::Node::Group(inner) => collect(inner, base.pre_concat(group.transform()), builder, fill_rule),
                usvg::Node::Text(text) => collect(text.flattened(), base.pre_concat(group.transform()), builder, fill_rule),
                usvg::Node::Image(_) => {}
            }
        }
    }
    collect(clip.root(), clip.transform(), &builder, &mut fill_rule);
    Some((builder.to_path(), fill_rule?))
}

fn draw_group(snapshot: &gtk::Snapshot, group: &usvg::Group, node: &usvg::Node, abs: usvg::Transform) {
    if !group.filters().is_empty() {
        raster_fallback(snapshot, node, abs);
        return;
    }
    snapshot.save();
    apply(snapshot, group.transform());
    let abs = abs.pre_concat(group.transform());
    let opacity = group.opacity().get();
    let mut pops = 0;
    if opacity < 0.999 {
        snapshot.push_opacity(f64::from(opacity));
        pops += 1;
    }
    if let Some(clip) = group.clip_path() {
        if let Some((shape, fill_rule)) = clip_shape(clip) {
            snapshot.push_fill(&shape, fill_rule);
            pops += 1;
        }
    }
    if let Some(mask) = group.mask() {
        snapshot.push_mask(match mask.kind() {
            usvg::MaskType::Luminance => gsk::MaskMode::Luminance,
            usvg::MaskType::Alpha => gsk::MaskMode::Alpha,
        });
        // GSK draws the mask first, then the masked content.
        let rect = mask.rect();
        snapshot.push_clip(&graphene::Rect::new(rect.x(), rect.y(), rect.width(), rect.height()));
        draw_children(snapshot, mask.root(), abs);
        snapshot.pop();
        snapshot.pop();
        draw_children(snapshot, group, abs);
        snapshot.pop();
    } else {
        draw_children(snapshot, group, abs);
    }
    for _ in 0..pops {
        snapshot.pop();
    }
    snapshot.restore();
}

fn draw_children(snapshot: &gtk::Snapshot, group: &usvg::Group, abs: usvg::Transform) {
    for child in group.children() {
        match child {
            usvg::Node::Group(inner) => draw_group(snapshot, inner, child, abs),
            usvg::Node::Path(shape) => {
                if !shape.is_visible() {
                    continue;
                }
                let data = path(shape.data());
                let order = match shape.paint_order() {
                    usvg::PaintOrder::FillAndStroke => [true, false],
                    usvg::PaintOrder::StrokeAndFill => [false, true],
                };
                let vector = [shape.fill().map(usvg::Fill::paint), shape.stroke().map(usvg::Stroke::paint)]
                    .into_iter()
                    .flatten()
                    .all(|paint| !matches!(paint, usvg::Paint::Pattern(_)));
                if !vector {
                    raster_fallback(snapshot, child, abs);
                    continue;
                }
                for fill_first in order {
                    if fill_first {
                        if let Some(fill) = shape.fill() {
                            draw_fill(snapshot, &data, shape, fill);
                        }
                    } else if let Some(stroke) = shape.stroke() {
                        draw_stroke(snapshot, &data, shape, stroke);
                    }
                }
            }
            usvg::Node::Text(text) => draw_children(snapshot, text.flattened(), abs),
            usvg::Node::Image(image) => draw_image(snapshot, image, child, abs),
        }
    }
}

fn draw_image(snapshot: &gtk::Snapshot, image: &usvg::Image, node: &usvg::Node, abs: usvg::Transform) {
    if !image.is_visible() {
        return;
    }
    let size = image.size();
    let rect = graphene::Rect::new(0.0, 0.0, size.width(), size.height());
    match image.kind() {
        usvg::ImageKind::SVG(tree) => {
            let inner = tree.size();
            snapshot.save();
            let (sx, sy) = (size.width() / inner.width(), size.height() / inner.height());
            snapshot.scale(sx, sy);
            draw_children(snapshot, tree.root(), abs.pre_scale(sx, sy));
            snapshot.restore();
        }
        usvg::ImageKind::PNG(data) | usvg::ImageKind::JPEG(data) | usvg::ImageKind::GIF(data) | usvg::ImageKind::WEBP(data) => {
            match gdk::Texture::from_bytes(&glib::Bytes::from(&data[..])) {
                Ok(texture) => snapshot.append_scaled_texture(&texture, gsk::ScalingFilter::Trilinear, &rect),
                Err(_) => raster_fallback(snapshot, node, abs),
            }
        }
    }
}

/// Record `tree` as one render node in its own user space (0..size).
pub(super) fn record(tree: &usvg::Tree) -> Option<gsk::RenderNode> {
    let snapshot = gtk::Snapshot::new();
    draw_children(&snapshot, tree.root(), usvg::Transform::identity());
    snapshot.to_node()
}
