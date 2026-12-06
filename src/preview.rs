//! Extract a displayable JPEG vignette from capture payloads (JPEG or Canon CR2).

/// Return JPEG bytes suitable for on-screen preview.
/// - Pass-through if the buffer is already a JPEG.
/// - Otherwise scan for embedded JPEG streams (CR2/TIFF previews) and keep the largest.
pub fn jpeg_vignette(data: &[u8]) -> Option<Vec<u8>> {
    if data.starts_with(&[0xFF, 0xD8]) {
        return Some(data.to_vec());
    }
    largest_embedded_jpeg(data)
}

fn largest_embedded_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    let mut best: Option<Vec<u8>> = None;
    let mut i = 0;
    while i + 1 < data.len() {
        if data[i] == 0xFF && data[i + 1] == 0xD8 {
            if let Some(end) = find_jpeg_end(&data[i..]) {
                let jpeg = &data[i..i + end];
                // Ignore tiny EXIF thumbnails; keep a usable preview (≥ ~8 KiB).
                if jpeg.len() >= 8 * 1024 {
                    if best.as_ref().map(|b| b.len()).unwrap_or(0) < jpeg.len() {
                        best = Some(jpeg.to_vec());
                    }
                }
                i += end.max(2);
                continue;
            }
        }
        i += 1;
    }
    best
}

fn find_jpeg_end(data: &[u8]) -> Option<usize> {
    // Scan for EOI while skipping marker payloads so we don't stop on nested FF D9 noise.
    let mut i = 2; // after SOI
    while i + 1 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        // Fill bytes
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            break;
        }
        let marker = data[i];
        i += 1;
        match marker {
            0xD9 => return Some(i), // EOI
            0xD0..=0xD8 | 0x01 | 0x00 => {} // RST / TEM / SOI (standalone)
            _ => {
                // Markers with a 2-byte length
                if i + 1 >= data.len() {
                    break;
                }
                let len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
                if len < 2 {
                    break;
                }
                i += len;
            }
        }
    }
    // Fallback: naive last FF D9 after SOI
    data.windows(2)
        .rposition(|w| w == [0xFF, 0xD9])
        .map(|p| p + 2)
}
