//! Minimal RGBA8 PNG encoding for CPU-frame screenshots.
//!
//! Screenshots come out of GL in bottom-up rows; [`flip_vertical_rgba`] turns
//! them into ordinary top-down RGBA, and [`encode_rgba_png`] writes a standard
//! 8-bit RGBA PNG using the pure-Rust deflate implementation already in the
//! dependency tree (`miniz_oxide`, via `zip`/`flate2`) for IDAT compression.
//! No image crate or FFI is pulled into the safe control-plane crate.

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn pixel_len(width: usize, height: usize) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err(format!(
            "PNG dimensions must be positive, got {width}x{height}"
        ));
    }
    if width > u32::MAX as usize || height > u32::MAX as usize {
        return Err(format!(
            "PNG dimensions exceed the 32-bit PNG header limit: {width}x{height}"
        ));
    }
    width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| format!("PNG pixel buffer size overflows for {width}x{height}"))
}

/// Flip RGBA8 rows from GL's bottom-up order to image top-down order.
pub fn flip_vertical_rgba(
    width: usize,
    height: usize,
    bottom_up: &[u8],
) -> Result<Vec<u8>, String> {
    let expected = pixel_len(width, height)?;
    if bottom_up.len() != expected {
        return Err(format!(
            "RGBA buffer is {} bytes, expected {expected} for {width}x{height}",
            bottom_up.len()
        ));
    }
    let row_bytes = width * 4;
    let mut out = vec![0u8; expected];
    for y in 0..height {
        let src = (height - 1 - y) * row_bytes;
        let dst = y * row_bytes;
        out[dst..dst + row_bytes].copy_from_slice(&bottom_up[src..src + row_bytes]);
    }
    Ok(out)
}

fn zlib_compress(input: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(input, 6)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Result<(), String> {
    let len = u32::try_from(data.len())
        .map_err(|_| format!("PNG chunk {:?} is too large", String::from_utf8_lossy(kind)))?;
    out.extend_from_slice(&len.to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
    Ok(())
}

/// Encode top-down tightly packed RGBA8 pixels as a PNG (bit depth 8, color
/// type 6, filter 0 per scanline).
pub fn encode_rgba_png(
    width: usize,
    height: usize,
    top_down_rgba: &[u8],
) -> Result<Vec<u8>, String> {
    let expected = pixel_len(width, height)?;
    if top_down_rgba.len() != expected {
        return Err(format!(
            "RGBA buffer is {} bytes, expected {expected} for {width}x{height}",
            top_down_rgba.len()
        ));
    }
    let row_bytes = width * 4;
    let scanline_len = height
        .checked_mul(row_bytes + 1)
        .ok_or_else(|| format!("PNG scanline buffer overflows for {width}x{height}"))?;
    let mut scanlines = Vec::with_capacity(scanline_len);
    for y in 0..height {
        scanlines.push(0); // filter type 0 (None)
        let start = y * row_bytes;
        scanlines.extend_from_slice(&top_down_rgba[start..start + row_bytes]);
    }
    let compressed = zlib_compress(&scanlines);

    let mut out = Vec::with_capacity(8 + 25 + 12 + compressed.len() + 12);
    out.extend_from_slice(&PNG_SIGNATURE);
    let mut ihdr = [0u8; 13];
    ihdr[..4].copy_from_slice(&(width as u32).to_be_bytes());
    ihdr[4..8].copy_from_slice(&(height as u32).to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // color type RGBA
    ihdr[10] = 0; // compression method
    ihdr[11] = 0; // filter method
    ihdr[12] = 0; // interlace method
    write_chunk(&mut out, b"IHDR", &ihdr)?;
    write_chunk(&mut out, b"IDAT", &compressed)?;
    write_chunk(&mut out, b"IEND", &[])?;
    Ok(out)
}

/// Flip bottom-up RGBA8 to top-down and encode it as PNG.
pub fn encode_bottom_up_rgba_png(
    width: usize,
    height: usize,
    bottom_up_rgba: &[u8],
) -> Result<Vec<u8>, String> {
    let top_down = flip_vertical_rgba(width, height, bottom_up_rgba)?;
    encode_rgba_png(width, height, &top_down)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zlib_uncompress(input: &[u8], expected_len: usize) -> Vec<u8> {
        let out = miniz_oxide::inflate::decompress_to_vec_zlib(input)
            .expect("miniz_oxide decompress_to_vec_zlib failed");
        assert_eq!(out.len(), expected_len);
        out
    }

    #[test]
    fn flips_bottom_up_rows_to_top_down() {
        // 2x3 image, bottom-up: row 0 = bottom (C), row 1 = middle (B), row 2 = top (A).
        let mut bottom_up = Vec::new();
        for tag in *b"CBA" {
            for _ in 0..2 {
                bottom_up.extend_from_slice(&[tag, tag, tag, 0xff]);
            }
        }
        let top_down = flip_vertical_rgba(2, 3, &bottom_up).unwrap();
        let tags: Vec<u8> = top_down.chunks_exact(8).map(|row| row[0]).collect();
        assert_eq!(tags, vec![b'A', b'B', b'C']);
        assert_eq!(&top_down[0..4], [b'A', b'A', b'A', 0xff].as_slice());
        assert_eq!(&top_down[16..20], [b'C', b'C', b'C', 0xff].as_slice());
    }

    #[test]
    fn encodes_valid_png_with_crcs_and_top_down_pixels() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        // 2x2 bottom-up: bottom row red/green, top row blue/white.
        let bottom_up = [
            0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, // bottom (row 0)
            0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, // top (row 1)
        ];
        let png = encode_bottom_up_rgba_png(2, 2, &bottom_up).unwrap();
        assert_eq!(&png[..8], &PNG_SIGNATURE[..]);

        let mut offset = 8;
        let mut chunks = Vec::new();
        let mut idat = Vec::new();
        while offset < png.len() {
            let len = u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap()) as usize;
            let kind: [u8; 4] = png[offset + 4..offset + 8].try_into().unwrap();
            let data = &png[offset + 8..offset + 8 + len];
            let crc_stored =
                u32::from_be_bytes(png[offset + 8 + len..offset + 12 + len].try_into().unwrap());
            let crc_calc = crc32(&png[offset + 4..offset + 8 + len]);
            assert_eq!(crc_calc, crc_stored, "CRC mismatch for {:?}", kind);
            if &kind == b"IDAT" {
                idat.extend_from_slice(data);
            }
            chunks.push((kind, data.to_vec()));
            offset += 12 + len;
        }
        assert_eq!(offset, png.len());
        assert_eq!(
            chunks.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec![*b"IHDR", *b"IDAT", *b"IEND"]
        );

        let ihdr = &chunks[0].1;
        assert_eq!(u32::from_be_bytes(ihdr[0..4].try_into().unwrap()), 2);
        assert_eq!(u32::from_be_bytes(ihdr[4..8].try_into().unwrap()), 2);
        assert_eq!(&ihdr[8..13], &[8, 6, 0, 0, 0]);

        // Each row is a filter byte 0 followed by 8 RGBA bytes.
        let raw = zlib_uncompress(&idat, 2 * (1 + 2 * 4));
        assert_eq!(raw[0], 0);
        assert_eq!(
            &raw[1..9],
            &[0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]
        );
        assert_eq!(raw[9], 0);
        assert_eq!(
            &raw[10..18],
            &[0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff]
        );
    }

    #[test]
    fn rejects_bad_dimensions_and_buffer_lengths() {
        assert!(flip_vertical_rgba(0, 1, &[]).is_err());
        assert!(flip_vertical_rgba(1, 1, &[0; 3]).is_err());
        assert!(encode_rgba_png(1, 1, &[0; 3]).is_err());
        assert!(encode_bottom_up_rgba_png(1, 1, &[0; 5]).is_err());
    }
}
