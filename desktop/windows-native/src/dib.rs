//! Screenshots on the Windows clipboard (Print Screen, many apps) come as a
//! device-independent bitmap (CF_DIB) with no PNG beside it; this turns one
//! into a PNG so it can be pasted into a note like any image.

pub fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let long = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = long(0)? as usize;
    let width = long(4)? as i32;
    let height = long(8)? as i32;
    let bits = word(14)? as usize;
    let compression = long(16)?;
    if header < 40 || !(1..=16_384).contains(&width) || height == 0 || height.unsigned_abs() > 16_384 {
        return None;
    }
    // Uncompressed (0) or bit-fields (3, BGRA masks) at 24 or 32 bits.
    if !matches!((bits, compression), (24, 0) | (32, 0) | (32, 3)) {
        return None;
    }
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let start = header + masks;
    let (width, rows) = (width as usize, height.unsigned_abs() as usize);
    let stride = (width * bits).div_ceil(32) * 4;
    let pixels = bytes.get(start..start + stride * rows)?;
    let step = bits / 8;
    let opaque = bits == 24 || pixels.chunks(stride).all(|row| row[..width * 4].chunks(4).all(|px| px[3] == 0));
    let mut rgba = Vec::with_capacity(width * rows * 4);
    for y in 0..rows {
        let row = if height > 0 { rows - 1 - y } else { y };
        let line = &pixels[row * stride..row * stride + width * step];
        for px in line.chunks(step) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], if opaque { 255 } else { px[3] }]);
        }
    }
    let image = image::RgbaImage::from_raw(width as u32, rows as u32, rgba)?;
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_bottom_up_bitmap_becomes_an_upright_png() {
        // 2×2, 24-bit, bottom-up: bottom row red, blue; top row green, white.
        let mut dib = Vec::new();
        for value in [40u32, 2, 2] {
            dib.extend_from_slice(&value.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend_from_slice(&[0, 0, 255, 255, 0, 0, 0, 0]); // red, blue + pad
        dib.extend_from_slice(&[0, 255, 0, 255, 255, 255, 0, 0]); // green, white + pad
        let png = super::to_png(&dib).unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [255, 255, 255, 255]);
        assert_eq!(image.get_pixel(0, 1).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(1, 1).0, [0, 0, 255, 255]);
    }
}
