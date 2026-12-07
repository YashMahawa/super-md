//! A picture of what a tab shows, for agents (MCP `view_current` with an
//! image): the note's visible viewport rendered by GSK, downscaled and
//! encoded small enough for a remote MCP client.
use gtk::{gdk, gdk_pixbuf, graphene, prelude::*};

/// Widest picture sent, whatever the window size or the width asked for.
pub(super) const MAX_EDGE: u32 = 1280;
/// Encoded size the picture is shrunk to fit (remote connectors reject
/// large tool results).
pub(super) const MAX_BYTES: usize = 1024 * 1024;
const MIN_EDGE: f64 = 480.0;
const MAX_HEIGHT: f64 = 8192.0;

pub(super) struct Capture {
    pub(super) data: Vec<u8>,
    pub(super) mime_type: &'static str,
    pub(super) width: u32,
    pub(super) height: u32,
}

/// Render `widget` as it is on screen, at most `max_width` (and
/// `MAX_EDGE`) pixels wide, as JPEG or PNG under `MAX_BYTES`.
pub(super) fn capture(widget: &gtk::Widget, max_width: u32, jpeg: bool) -> Result<Capture, String> {
    const OFF_SCREEN: &str = "The note is not on screen; activate its tab and try again";
    if !widget.is_drawable() {
        return Err(OFF_SCREEN.into());
    }
    let root = widget.root().ok_or(OFF_SCREEN)?.upcast::<gtk::Widget>();
    let bounds = widget.compute_bounds(&root).ok_or(OFF_SCREEN)?;
    let (width, height) = (f64::from(bounds.width()), f64::from(bounds.height()));
    if width < 1.0 || height < 1.0 {
        return Err(OFF_SCREEN.into());
    }
    let renderer = widget
        .native()
        .and_then(|native| native.renderer())
        .ok_or("The window cannot render a picture right now")?;
    // The window, cropped to the note, so the paper and glass behind the
    // text are included.
    let paintable = gtk::WidgetPaintable::new(Some(&root));
    let device = widget
        .native()
        .and_then(|native| native.surface())
        .map_or(f64::from(widget.scale_factor()), |surface| surface.scale());
    let mut edge = fit_edge(width, height, device, max_width);
    let paper = if luminance(&widget.color()) > 0.5 { gdk::RGBA::new(0.11, 0.11, 0.12, 1.0) } else { gdk::RGBA::WHITE };
    loop {
        let scale = edge / width;
        let (pixels_w, pixels_h) = ((width * scale).round().max(1.0), (height * scale).round().max(1.0));
        let snapshot = gtk::Snapshot::new();
        let frame = graphene::Rect::new(0.0, 0.0, pixels_w as f32, pixels_h as f32);
        snapshot.append_color(&paper, &frame);
        snapshot.push_clip(&frame);
        snapshot.scale(scale as f32, scale as f32);
        snapshot.translate(&graphene::Point::new(-bounds.x(), -bounds.y()));
        paintable.snapshot(&snapshot, f64::from(root.width()), f64::from(root.height()));
        snapshot.pop();
        let node = snapshot.to_node().ok_or("Nothing was drawn")?;
        let texture = renderer.render_texture(&node, Some(&frame));
        let (data, mime_type) = encode(&texture, jpeg)?;
        if data.len() <= MAX_BYTES || edge <= MIN_EDGE {
            return Ok(Capture {
                data,
                mime_type,
                width: texture.width() as u32,
                height: texture.height() as u32,
            });
        }
        edge = (edge * 0.75).max(MIN_EDGE);
    }
}

/// Picture width: the view's device pixels, capped by the request,
/// `MAX_EDGE` and a height the MCP server accepts.
fn fit_edge(width: f64, height: f64, device: f64, max_width: u32) -> f64 {
    let mut edge = (width * device.max(1.0)).min(f64::from(max_width.min(MAX_EDGE)));
    if height * edge / width > MAX_HEIGHT {
        edge = MAX_HEIGHT * width / height;
    }
    edge.floor().max(1.0)
}

fn luminance(color: &gdk::RGBA) -> f32 {
    0.2126 * color.red() + 0.7152 * color.green() + 0.0722 * color.blue()
}

/// JPEG (quality stepped down until it fits) or PNG bytes of `texture`.
fn encode(texture: &gdk::Texture, jpeg: bool) -> Result<(Vec<u8>, &'static str), String> {
    if !jpeg {
        return Ok((texture.save_to_png_bytes().to_vec(), "image/png"));
    }
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8);
    let (bytes, stride) = downloader.download_bytes();
    let pixbuf = gdk_pixbuf::Pixbuf::from_bytes(
        &bytes,
        gdk_pixbuf::Colorspace::Rgb,
        false,
        8,
        texture.width(),
        texture.height(),
        stride as i32,
    );
    let mut best = None;
    for quality in ["85", "70", "55"] {
        match pixbuf.save_to_bufferv("jpeg", &[("quality", quality)]) {
            Ok(data) => {
                let fits = data.len() <= MAX_BYTES;
                best = Some(data);
                if fits {
                    break;
                }
            }
            // No JPEG writer in this gdk-pixbuf: PNG is always available.
            Err(_) => return Ok((texture.save_to_png_bytes().to_vec(), "image/png")),
        }
    }
    best.map(|data| (data, "image/jpeg")).ok_or_else(|| "Could not encode the picture".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noisy(width: usize, height: usize) -> gdk::Texture {
        // Worst case for compression: every pixel different.
        let mut seed = 0x1234_5678u32;
        let pixels: Vec<u8> = (0..width * height * 4)
            .map(|index| {
                if index % 4 == 3 {
                    return 255;
                }
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &gtk::glib::Bytes::from_owned(pixels),
            width * 4,
        )
        .upcast()
    }

    #[gtk::test]
    fn a_shown_view_is_captured_within_the_requested_width() {
        let label = gtk::Label::new(Some("Super MD agent capture"));
        let window = gtk::Window::builder().default_width(900).default_height(500).child(&label).build();
        window.present();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !(label.is_drawable() && label.width() > 0) && std::time::Instant::now() < deadline {
            gtk::glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let widget: gtk::Widget = label.clone().upcast();
        let jpeg = capture(&widget, 400, true).expect("capture");
        assert!(jpeg.width <= 400 && jpeg.width > 0 && jpeg.height > 0);
        assert!(jpeg.data.len() <= MAX_BYTES);
        if jpeg.mime_type == "image/jpeg" {
            assert!(jpeg.data.starts_with(&[0xff, 0xd8, 0xff]));
        }
        let png = capture(&widget, 1600, false).expect("capture");
        assert_eq!(png.mime_type, "image/png");
        assert!(png.data.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.width <= MAX_EDGE);
        window.set_visible(false);
        assert!(capture(&widget, 400, true).is_err(), "a hidden view is not captured");
        window.destroy();
    }

    #[test]
    fn pictures_are_capped_at_the_requested_and_maximum_width() {
        assert_eq!(fit_edge(1600.0, 900.0, 1.0, 1000), 1000.0);
        assert_eq!(fit_edge(1600.0, 900.0, 2.0, 1600), f64::from(MAX_EDGE));
        assert_eq!(fit_edge(700.0, 500.0, 1.0, 1600), 700.0);
        assert_eq!(fit_edge(700.0, 500.0, 1.5, 1600), 1050.0);
        // A very tall view stays within the MCP server's height bound.
        let edge = fit_edge(400.0, 20_000.0, 2.0, 1600);
        assert!(20_000.0 * edge / 400.0 <= MAX_HEIGHT);
    }

    #[gtk::test]
    fn jpeg_and_png_are_real_images() {
        let texture = noisy(64, 48);
        let (png, mime) = encode(&texture, false).unwrap();
        assert_eq!(mime, "image/png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let (jpeg, mime) = encode(&texture, true).unwrap();
        if mime == "image/jpeg" {
            assert!(jpeg.starts_with(&[0xff, 0xd8, 0xff]));
        }
    }

    #[gtk::test]
    fn a_large_noisy_jpeg_steps_its_quality_down_to_fit() {
        let texture = noisy(1280, 800);
        let (jpeg, mime) = encode(&texture, true).unwrap();
        if mime == "image/jpeg" {
            let first = {
                let mut downloader = gdk::TextureDownloader::new(&texture);
                downloader.set_format(gdk::MemoryFormat::R8g8b8);
                let (bytes, stride) = downloader.download_bytes();
                gdk_pixbuf::Pixbuf::from_bytes(&bytes, gdk_pixbuf::Colorspace::Rgb, false, 8, 1280, 800, stride as i32)
                    .save_to_bufferv("jpeg", &[("quality", "85")])
                    .unwrap()
                    .len()
            };
            assert!(jpeg.len() <= first);
        }
    }
}
