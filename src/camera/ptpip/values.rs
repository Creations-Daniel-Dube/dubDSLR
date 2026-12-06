//! Human-readable <-> Canon EOS proprietary property value mappings.

use crate::error::{Error, Result};

pub fn parse_iso(s: &str) -> Result<u32> {
    let t = s.trim().to_ascii_lowercase();
    if let Some(hex) = t.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16)
            .map_err(|e| Error::Unsupported(format!("iso: {e}")));
    }
    if t == "auto" {
        return Ok(0x00);
    }
    let n: u32 = t
        .parse()
        .map_err(|_| Error::Unsupported(format!("iso value '{s}'")))?;
    ISO_TABLE
        .iter()
        .find(|(v, _)| *v == n)
        .map(|(_, code)| *code)
        .ok_or_else(|| Error::Unsupported(format!("unsupported ISO {n}")))
}

pub fn format_iso(code: u32) -> String {
    if code == 0 {
        return "auto".into();
    }
    ISO_TABLE
        .iter()
        .find(|(_, c)| *c == code)
        .map(|(v, _)| v.to_string())
        .unwrap_or_else(|| format!("0x{code:x}"))
}

pub fn parse_aperture(s: &str) -> Result<u32> {
    let t = s.trim().to_ascii_lowercase().replace(' ', "");
    if let Some(hex) = t.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16)
            .map_err(|e| Error::Unsupported(format!("aperture: {e}")));
    }
    let num = t
        .trim_start_matches('f')
        .trim_start_matches('/')
        .parse::<f32>()
        .map_err(|_| Error::Unsupported(format!("aperture value '{s}'")))?;
    APERTURE_TABLE
        .iter()
        .min_by(|a, b| {
            (a.0 - num)
                .abs()
                .partial_cmp(&(b.0 - num).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .filter(|(v, _)| (*v - num).abs() < 0.15)
        .map(|(_, code)| *code)
        .ok_or_else(|| Error::Unsupported(format!("unsupported aperture {s}")))
}

pub fn format_aperture(code: u32) -> String {
    APERTURE_TABLE
        .iter()
        .find(|(_, c)| *c == code)
        .map(|(v, _)| format!("f/{v}"))
        .unwrap_or_else(|| format!("0x{code:x}"))
}

pub fn parse_shutter(s: &str) -> Result<u32> {
    let t = s.trim().to_ascii_lowercase().replace(' ', "");
    if let Some(hex) = t.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16)
            .map_err(|e| Error::Unsupported(format!("shutter: {e}")));
    }
    if t == "bulb" {
        return Ok(0x0C);
    }
    // accept "1/125" or "125" (as 1/125) or "2" (2s) or "0.5"
    let code = SHUTTER_TABLE
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(&t))
        .map(|(_, c)| *c);
    if let Some(c) = code {
        return Ok(c);
    }
    // bare number as 1/N
    if let Ok(n) = t.parse::<u32>() {
        let label = format!("1/{n}");
        if let Some((_, c)) = SHUTTER_TABLE.iter().find(|(l, _)| *l == label) {
            return Ok(*c);
        }
    }
    Err(Error::Unsupported(format!("unsupported shutter '{s}'")))
}

pub fn format_shutter(code: u32) -> String {
    SHUTTER_TABLE
        .iter()
        .find(|(_, c)| *c == code)
        .map(|(l, _)| (*l).to_string())
        .unwrap_or_else(|| format!("0x{code:x}"))
}

const ISO_TABLE: &[(u32, u32)] = &[
    (50, 0x40),
    (100, 0x48),
    (125, 0x4B),
    (160, 0x4D),
    (200, 0x50),
    (250, 0x53),
    (320, 0x55),
    (400, 0x58),
    (500, 0x5B),
    (640, 0x5D),
    (800, 0x60),
    (1000, 0x63),
    (1250, 0x65),
    (1600, 0x68),
    (2000, 0x6B),
    (2500, 0x6D),
    (3200, 0x70),
    (4000, 0x73),
    (5000, 0x75),
    (6400, 0x78),
    (8000, 0x7B),
    (10000, 0x7D),
    (12800, 0x80),
    (16000, 0x83),
    (20000, 0x85),
    (25600, 0x88),
    (32000, 0x8B),
    (40000, 0x8D),
    (51200, 0x90),
];

const APERTURE_TABLE: &[(f32, u32)] = &[
    (1.0, 0x08),
    (1.1, 0x0B),
    (1.2, 0x0C),
    (1.4, 0x10),
    (1.6, 0x13),
    (1.8, 0x15),
    (2.0, 0x18),
    (2.2, 0x1B),
    (2.5, 0x1D),
    (2.8, 0x20),
    (3.2, 0x23),
    (3.5, 0x25),
    (4.0, 0x28),
    (4.5, 0x2B),
    (5.0, 0x2D),
    (5.6, 0x30),
    (6.3, 0x33),
    (7.1, 0x35),
    (8.0, 0x38),
    (9.0, 0x3B),
    (10.0, 0x3D),
    (11.0, 0x40),
    (13.0, 0x43),
    (14.0, 0x45),
    (16.0, 0x48),
    (18.0, 0x4B),
    (20.0, 0x4D),
    (22.0, 0x50),
    (25.0, 0x53),
    (29.0, 0x55),
    (32.0, 0x58),
];

const SHUTTER_TABLE: &[(&str, u32)] = &[
    ("bulb", 0x0C),
    ("30", 0x10),
    ("25", 0x13),
    ("20", 0x15),
    ("15", 0x18),
    ("13", 0x1B),
    ("10", 0x1D),
    ("8", 0x20),
    ("6", 0x23),
    ("5", 0x25),
    ("4", 0x28),
    ("3.2", 0x2B),
    ("2.5", 0x2D),
    ("2", 0x30),
    ("1.6", 0x33),
    ("1.3", 0x35),
    ("1", 0x38),
    ("0.8", 0x3B),
    ("0.6", 0x3D),
    ("0.5", 0x40),
    ("0.4", 0x43),
    ("0.3", 0x45),
    ("1/4", 0x48),
    ("1/5", 0x4B),
    ("1/6", 0x4D),
    ("1/8", 0x50),
    ("1/10", 0x53),
    ("1/13", 0x55),
    ("1/15", 0x58),
    ("1/20", 0x5B),
    ("1/25", 0x5D),
    ("1/30", 0x60),
    ("1/40", 0x63),
    ("1/50", 0x65),
    ("1/60", 0x68),
    ("1/80", 0x6B),
    ("1/100", 0x6D),
    ("1/125", 0x70),
    ("1/160", 0x73),
    ("1/200", 0x75),
    ("1/250", 0x78),
    ("1/320", 0x7B),
    ("1/400", 0x7D),
    ("1/500", 0x80),
    ("1/640", 0x83),
    ("1/800", 0x85),
    ("1/1000", 0x88),
    ("1/1250", 0x8B),
    ("1/1600", 0x8D),
    ("1/2000", 0x90),
    ("1/2500", 0x93),
    ("1/3200", 0x95),
    ("1/4000", 0x98),
    ("1/5000", 0x9B),
    ("1/6400", 0x9D),
    ("1/8000", 0xA0),
];
