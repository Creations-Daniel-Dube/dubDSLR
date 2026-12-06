//! Extract a displayable JPEG vignette from capture payloads (JPEG, CR2, or CR3).

/// Minimum size for a usable on-screen preview (skip tiny EXIF thumbs ~8–15 Ko).
const MIN_PREVIEW_JPEG: usize = 40 * 1024;

/// Return JPEG bytes suitable for on-screen preview.
/// - Pass-through if the buffer is already a JPEG.
/// - CR3: prefer the PRVW box (≈1620×1080).
/// - Otherwise scan for embedded JPEG streams and keep the largest usable one.
pub fn jpeg_vignette(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 4 {
        return None;
    }
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        if find_jpeg_end(data).is_some() && data.len() >= MIN_PREVIEW_JPEG {
            return Some(data.to_vec());
        }
        if find_jpeg_end(data).is_some() {
            // Small but complete — accept only if nothing better later.
            return Some(data.to_vec());
        }
        return None;
    }
    match extract_cr3_prvw(data) {
        PrvwResult::Complete(jpeg) => return Some(jpeg),
        // Header seen but JPEG not fully in buffer yet — don't fall back to the
        // 12 Ko EXIF thumb or peek will stop too early on EOS R CR3.
        PrvwResult::Incomplete => return None,
        PrvwResult::Absent => {}
    }
    largest_embedded_jpeg(data)
}

/// File extension from payload magic (`ftypcrx` → CR3, TIFF/CRAW → CR2, SOI → JPG).
pub fn sniff_extension(data: &[u8]) -> Option<&'static str> {
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 {
        return Some("JPG");
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        let brand = &data[8..12];
        if brand.eq_ignore_ascii_case(b"crx ") {
            return Some("CR3");
        }
    }
    if data.len() >= 8 && (data.starts_with(b"II*\0") || data.starts_with(b"MM\0*")) {
        return Some("CR2");
    }
    None
}

/// Like [`jpeg_vignette`], but allows the tiny EXIF thumb when nothing better exists.
pub fn jpeg_vignette_allow_small(data: &[u8]) -> Option<Vec<u8>> {
    if let Some(j) = jpeg_vignette(data) {
        return Some(j);
    }
    // Bypass Incomplete-PRVW short-circuit: scan embedded JPEGs including <40 Ko.
    largest_embedded_jpeg_min(data, 8 * 1024)
}

/// Replace / append the extension of `name` from sniffed payload bytes.
pub fn correct_filename(name: &str, data: &[u8]) -> String {
    let Some(ext) = sniff_extension(data) else {
        return name.to_string();
    };
    if let Some((stem, _)) = name.rsplit_once('.') {
        if stem.is_empty() {
            format!("{name}.{ext}")
        } else {
            format!("{stem}.{ext}")
        }
    } else {
        format!("{name}.{ext}")
    }
}

enum PrvwResult {
    Complete(Vec<u8>),
    Incomplete,
    Absent,
}

/// CR3 ISOBMFF preview: box "PRVW" then jpeg at +0x18 (size at +0x14).
fn extract_cr3_prvw(data: &[u8]) -> PrvwResult {
    let mut i = 0;
    let mut saw_incomplete = false;
    while i + 8 <= data.len() {
        if &data[i..i + 4] == b"PRVW" || &data[i + 4..i + 8] == b"PRVW" {
            let base = if &data[i..i + 4] == b"PRVW" {
                i
            } else {
                i + 4
            };
            // PRVW layout: size(4) "PRVW"(4) … jpeg_size @ +0x14, jpeg @ +0x18
            let prvw_start = if base >= 4 && &data[base..base + 4] == b"PRVW" {
                base - 4
            } else {
                base
            };
            if prvw_start + 0x18 <= data.len() {
                let jpeg_size = match data[prvw_start + 0x14..prvw_start + 0x18].try_into() {
                    Ok(b) => u32::from_be_bytes(b) as usize,
                    Err(_) => {
                        i += 1;
                        continue;
                    }
                };
                let jpeg_off = prvw_start + 0x18;
                if jpeg_size >= MIN_PREVIEW_JPEG
                    && data.get(jpeg_off) == Some(&0xFF)
                    && data.get(jpeg_off + 1) == Some(&0xD8)
                {
                    if jpeg_off + jpeg_size <= data.len() {
                        return PrvwResult::Complete(
                            data[jpeg_off..jpeg_off + jpeg_size].to_vec(),
                        );
                    }
                    saw_incomplete = true;
                }
            } else {
                saw_incomplete = true;
            }
        }
        i += 1;
    }
    if saw_incomplete {
        PrvwResult::Incomplete
    } else {
        PrvwResult::Absent
    }
}

fn largest_embedded_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    largest_embedded_jpeg_min(data, MIN_PREVIEW_JPEG)
        .or_else(|| largest_embedded_jpeg_min(data, 8 * 1024))
}

fn largest_embedded_jpeg_min(data: &[u8], min_len: usize) -> Option<Vec<u8>> {
    let mut best: Option<Vec<u8>> = None;
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i] == 0xFF && data[i + 1] == 0xD8 && data[i + 2] == 0xFF {
            if let Some(end) = find_jpeg_end(&data[i..]) {
                let jpeg = &data[i..i + end];
                if jpeg.len() >= min_len
                    && best.as_ref().map(|b| b.len()).unwrap_or(0) < jpeg.len()
                {
                    best = Some(jpeg.to_vec());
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
    let mut i = 2; // after SOI
    while i + 1 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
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
            0xD0..=0xD8 | 0x01 | 0x00 => {}
            _ => {
                if i + 1 >= data.len() {
                    break;
                }
                let len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
                if len < 2 || i + len > data.len() {
                    return None;
                }
                i += len;
            }
        }
    }
    None
}
