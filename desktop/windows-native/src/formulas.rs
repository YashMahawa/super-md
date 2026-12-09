use resvg::{tiny_skia, usvg};
use smd_document::FormulaImage;
#[cfg(windows)]
use smd_document::{MathSnippet, Run, RunKind};
#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::io::{Read, Seek, Write};
#[cfg(windows)]
use std::path::Path;
#[cfg(windows)]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::{Duration, Instant};

pub struct Picture {
    pub png: Vec<u8>,
    pub size: [f32; 3],
    #[cfg(windows)]
    pub gif: Option<Arc<[u8]>>,
}

impl Picture {
    pub fn dimensions(&self) -> [f32; 3] {
        self.size
    }
}

#[cfg(windows)]
pub enum Rendered {
    Picture(Arc<Picture>),
    Rejected,
}

#[cfg(windows)]
type Pictures = HashMap<MathSnippet, Rendered>;

#[cfg(windows)]
pub fn snippet(run: &Run) -> Option<MathSnippet> {
    matches!(run.kind, RunKind::Math | RunKind::DisplayMath).then(|| MathSnippet {
        tex: run.text.clone(),
        display: run.kind == RunKind::DisplayMath,
    })
}

#[cfg(windows)]
pub fn render(
    engine: &Path,
    input: &[MathSnippet],
    color: u32,
    obsolete: impl Fn() -> bool,
) -> Pictures {
    let mut result = Pictures::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut remaining = input;
    let mut bytes_left = 8 * 1024 * 1024usize;
    while !remaining.is_empty() && !obsolete() && Instant::now() < deadline {
        let mut bytes = 2;
        let count = remaining
            .iter()
            .take(128)
            .take_while(|snippet| {
                bytes += serde_json::to_vec(snippet).map_or(512_288, |part| part.len() + 1);
                bytes <= 500_000
            })
            .count();
        if count == 0 {
            break;
        }
        let (batch, rest) = remaining.split_at(count);
        remaining = rest;
        if let Some(images) = run::<_, Vec<Option<FormulaImage>>>(
            engine,
            "formula-images-partial-json",
            batch,
            &obsolete,
            deadline,
        ) {
            let images = wrap_wide(engine, batch, images, &obsolete, deadline);
            for (part, image) in batch.iter().zip(images).take_while(|_| !obsolete()) {
                let Some(image) = image else {
                    result.insert(part.clone(), Rendered::Rejected);
                    continue;
                };
                if let Some(picture) = rasterize(image, color) {
                    if let Some(left) = bytes_left.checked_sub(picture.png.len()) {
                        bytes_left = left;
                        result.insert(part.clone(), Rendered::Picture(Arc::new(picture)));
                    }
                }
            }
        }
    }
    result
}

/// Lay wide display formulas out again to the column, as GTK's math_wrap:
/// a layout that cannot get narrow enough keeps its one line and scrolls.
#[cfg(windows)]
fn wrap_wide(
    engine: &Path,
    batch: &[MathSnippet],
    mut images: Vec<Option<FormulaImage>>,
    obsolete: &impl Fn() -> bool,
    deadline: Instant,
) -> Vec<Option<FormulaImage>> {
    use std::sync::atomic::Ordering;
    let width = WRAP_POINTS.load(Ordering::Relaxed);
    if !BREAK_EQUATIONS.load(Ordering::Relaxed) || width == 0 {
        return images;
    }
    let width = f64::from(width);
    let wide: Vec<usize> = batch
        .iter()
        .zip(&images)
        .enumerate()
        .filter(|(_, (part, image))| {
            part.display && image.as_ref().is_some_and(|i| i.width > width)
        })
        .map(|(index, _)| index)
        .collect();
    if wide.is_empty() {
        return images;
    }
    let input: Vec<(&str, f64)> = wide
        .iter()
        .map(|&i| (batch[i].tex.as_str(), width))
        .collect();
    if let Some(layouts) =
        run::<_, Vec<Option<FormulaImage>>>(engine, "formula-wrap-json", &input, obsolete, deadline)
    {
        for (index, layout) in wide.into_iter().zip(layouts) {
            if let Some(layout) = layout.filter(|layout| layout.width <= width + 2.0) {
                images[index] = Some(layout);
            }
        }
    }
    images
}

#[cfg(windows)]
pub fn run<Input: serde::Serialize + ?Sized, Output: serde::de::DeserializeOwned>(
    engine: &Path,
    subcommand: &str,
    input: &Input,
    obsolete: impl Fn() -> bool,
    deadline: Instant,
) -> Option<Output> {
    let mut request = tempfile::tempfile().ok()?;
    request.write_all(&serde_json::to_vec(input).ok()?).ok()?;
    request.rewind().ok()?;
    let mut output = tempfile::tempfile().ok()?;
    let mut command = Command::new(engine);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .arg(subcommand)
        .stdin(request)
        .stdout(output.try_clone().ok()?)
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if !obsolete() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    output.rewind().ok()?;
    serde_json::from_reader(output.take(12_000_000)).ok()
}

/// Raster density in hundredths: 3× by default, more once the reader is
/// zoomed past what 3× keeps sharp (set when a zoom settles).
pub static DENSITY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(300);
/// Settings › Break wide equations (off by default: they scroll sideways).
pub static BREAK_EQUATIONS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// The column in engine points; display formulas wider than this break at
/// top-level relations and operators when the setting is on. 0: unknown.
pub static WRAP_POINTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn rasterize(image: FormulaImage, color: u32) -> Option<Picture> {
    let tree = usvg::Tree::from_str(&image.svg, &usvg::Options::default()).ok()?;
    // Raster density preserves glyph edges on high-DPI screens. Keep very wide
    // formulas scrollable and bound the intermediate bitmap.
    let density = DENSITY.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
    let scale = density.min(4_096.0 / tree.size().width().max(tree.size().height()));
    let size = tree.size().scale_by(scale)?.to_int_size();
    let mut bitmap = tiny_skia::Pixmap::new(size.width(), size.height())?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut bitmap.as_mut(),
    );
    if bitmap
        .pixels()
        .iter()
        .all(|p| p.red() == p.green() && p.green() == p.blue())
    {
        for pixel in bitmap.pixels_mut() {
            let alpha = pixel.alpha();
            *pixel = tiny_skia::ColorU8::from_rgba(
                color as u8,
                (color >> 8) as u8,
                (color >> 16) as u8,
                alpha,
            )
            .premultiply();
        }
    }
    // Match GTK's optical sizing and baseline lift for the shared engine.
    let fit = 1.19_f32;
    let baseline = image.baseline.unwrap_or(image.height);
    Some(Picture {
        png: bitmap.encode_png().ok()?,
        size: [
            (image.width as f32 * fit).max(1.0),
            (image.height as f32 * fit).max(1.0),
            ((image.height - baseline) as f32 * fit - 0.75 * fit).max(0.0),
        ],
        #[cfg(windows)]
        gif: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_formula_raster_preserves_size_and_baseline() {
        let picture = rasterize(FormulaImage {
            width: 20.0, height: 12.0, baseline: Some(8.0),
            svg: r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="12"><path d="M2 2 L18 10 L2 10 Z"/></svg>"#.into(),
        }, 0xff).unwrap();
        let [width, height, descent] = picture.dimensions();
        assert!((width - 23.8).abs() < 0.01);
        assert!((height - 14.28).abs() < 0.01);
        assert!((descent - 3.8675).abs() < 0.01);
        let decoded = tiny_skia::Pixmap::decode_png(&picture.png).unwrap();
        assert_eq!(decoded.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(decoded.pixel(10, 24).unwrap().red(), 255);
    }
}
