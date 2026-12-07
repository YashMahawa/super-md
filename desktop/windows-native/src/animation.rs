use image::{codecs::gif::GifDecoder, metadata::LoopCount, AnimationDecoder, Frames, ImageDecoder};
use std::{
    io::Cursor,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_CANVAS_PIXELS: u64 = 1_048_576;

pub struct Playback {
    frames: Frames<'static>,
    source: Arc<[u8]>,
    remaining: Option<u32>,
    next: Option<Instant>,
    paused: Option<Instant>,
}

impl Playback {
    pub fn new(source: Arc<[u8]>, now: Instant) -> Option<Self> {
        let decoder = decoder(source.clone())?;
        let remaining = match decoder.loop_count() {
            LoopCount::Infinite => None,
            LoopCount::Finite(count) => Some(count.get()),
        };
        Some(Self {
            frames: decoder.into_frames(),
            source,
            remaining,
            next: Some(now),
            paused: None,
        })
    }

    pub fn tick(&mut self, now: Instant, enabled: bool) -> Option<image::RgbaImage> {
        if !enabled {
            self.paused.get_or_insert(now);
            return None;
        }
        if let Some(paused) = self.paused.take() {
            self.next = self.next.map(|next| next + (now - paused));
        }
        if self.next? > now {
            return None;
        }
        self.next = None;
        let frame = match self.frames.next() {
            Some(frame) => frame.ok()?,
            None => {
                if let Some(remaining) = &mut self.remaining {
                    *remaining = remaining.saturating_sub(1);
                    if *remaining == 0 {
                        return None;
                    }
                }
                self.frames = decoder(self.source.clone())?.into_frames();
                self.frames.next()?.ok()?
            }
        };
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let milliseconds = if numerator == 0 {
            100
        } else {
            numerator.div_ceil(denominator).max(16)
        };
        self.next = Some(now + Duration::from_millis(u64::from(milliseconds)));
        Some(frame.into_buffer())
    }

    pub fn next_tick(&self) -> Option<Instant> {
        self.next.filter(|_| self.paused.is_none())
    }
}

fn decoder(source: Arc<[u8]>) -> Option<GifDecoder<Cursor<Arc<[u8]>>>> {
    let mut decoder = GifDecoder::new(Cursor::new(source)).ok()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_CANVAS_PIXELS {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(12 * MAX_CANVAS_PIXELS);
    decoder.set_limits(limits).ok()?;
    Some(decoder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{
        codecs::gif::{GifEncoder, Repeat},
        Delay, Frame, RgbaImage,
    };

    #[test]
    fn hidden_playback_preserves_the_remaining_frame_delay() {
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(Repeat::Infinite).unwrap();
            for color in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                let image = RgbaImage::from_raw(1, 1, color.to_vec()).unwrap();
                encoder
                    .encode_frame(Frame::from_parts(
                        image,
                        0,
                        0,
                        Delay::from_numer_denom_ms(100, 1),
                    ))
                    .unwrap();
            }
        }
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let mut playback = Playback::new(bytes.into(), now).unwrap();
        assert_eq!(
            playback.tick(now, true).unwrap().as_raw(),
            &[255, 0, 0, 255]
        );
        assert!(playback.tick(at(30), false).is_none());
        assert_eq!(playback.next_tick(), None);
        assert!(playback.tick(at(1000), true).is_none());
        assert_eq!(playback.next_tick(), Some(at(1070)));
        assert_eq!(
            playback.tick(at(1070), true).unwrap().as_raw(),
            &[0, 255, 0, 255]
        );
    }
}
