use resvg::{tiny_skia, usvg};
use smd_document::{FormulaImage, MathSnippet, Run, RunKind};
use std::collections::HashMap;
use std::rc::Rc;
#[cfg(windows)]
use std::io::{Read, Seek, Write};
#[cfg(windows)]
use std::path::Path;
#[cfg(windows)]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::{Duration, Instant};

pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub goal_width: u32,
    pub goal_height: u32,
    pub descent: u32,
}

pub type Pictures = HashMap<MathSnippet, Rc<Picture>>;

pub fn snippet(run: &Run) -> Option<MathSnippet> {
    matches!(run.kind, RunKind::Math | RunKind::DisplayMath).then(|| MathSnippet {
        tex: run.text.clone(),
        display: run.kind == RunKind::DisplayMath,
    })
}

/// Reuse unchanged equations across Split edits. Retain only a bounded part of
/// the last completed preview and leave rendering coverage independent of the
/// cache budget.
#[cfg(windows)]
#[derive(Default)]
pub struct Cache {
    color: Option<u32>,
    pictures: Pictures,
}

#[cfg(windows)]
impl Cache {
    pub fn resolve(
        &mut self,
        engine: &Path,
        input: &[MathSnippet],
        color: u32,
        obsolete: impl Fn() -> bool,
    ) -> Pictures {
        if self.color != Some(color) {
            self.pictures.clear();
            self.color = Some(color);
        }
        let mut resolved = Pictures::new();
        let mut missing = Vec::new();
        for snippet in input {
            if let Some(picture) = self.pictures.get(snippet) {
                resolved.insert(snippet.clone(), Rc::clone(picture));
            } else {
                missing.push(snippet.clone());
            }
        }
        resolved.extend(render(engine, &missing, color, &obsolete));
        if !obsolete() {
            let mut remaining = 8 * 1024 * 1024usize;
            self.pictures = input
                .iter()
                .filter_map(|snippet| {
                    let picture = resolved.get(snippet)?;
                    remaining = remaining.checked_sub(picture.png.len())?;
                    Some((snippet.clone(), Rc::clone(picture)))
                })
                .collect();
        }
        resolved
    }
}

#[cfg(windows)]
fn render(
    engine: &Path,
    input: &[MathSnippet],
    color: u32,
    obsolete: impl Fn() -> bool,
) -> Pictures {
    let mut result = Pictures::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut remaining = input;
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
            for (part, image) in batch.iter().zip(images).take_while(|_| !obsolete()) {
                if let Some(picture) = image.and_then(|image| rasterize(image, color, part.display))
                {
                    result.insert(part.clone(), Rc::new(picture));
                }
            }
        }
    }
    result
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

fn rasterize(image: FormulaImage, color: u32, display: bool) -> Option<Picture> {
    let tree = usvg::Tree::from_str(&image.svg, &usvg::Options::default()).ok()?;
    // Raster density preserves glyph edges on high-DPI screens. Keep very wide
    // formulas scrollable and bound the intermediate bitmap.
    let scale = 3.0f32.min(2_048.0 / tree.size().width().max(tree.size().height()));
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
    let twips = if display { 20.0 } else { 15.0 };
    let baseline = image.baseline.unwrap_or(image.height);
    Some(Picture {
        png: bitmap.encode_png().ok()?,
        width: size.width(),
        height: size.height(),
        goal_width: (image.width * twips).round().max(1.0) as u32,
        goal_height: (image.height * twips).round().max(1.0) as u32,
        descent: ((image.height - baseline).max(0.0) * twips / 10.0).round() as u32,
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
        }, 0xff, false).unwrap();
        assert_eq!((picture.width, picture.height), (60, 36));
        assert_eq!(
            (picture.goal_width, picture.goal_height, picture.descent),
            (300, 180, 6)
        );
        let decoded = tiny_skia::Pixmap::decode_png(&picture.png).unwrap();
        assert_eq!(decoded.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(decoded.pixel(10, 24).unwrap().red(), 255);
    }
}
