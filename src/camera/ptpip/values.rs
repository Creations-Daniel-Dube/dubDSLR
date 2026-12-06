//! Human-readable <-> Canon EOS proprietary property value mappings.

use crate::camera::props::PropKind;
use crate::error::{Error, Result};

/// Discrete labels the UI can offer for a shooting property.
pub fn prop_choices(kind: PropKind) -> &'static [&'static str] {
    match kind {
        PropKind::Iso => ISO_LABELS,
        PropKind::Aperture => APERTURE_LABELS,
        PropKind::Shutter => SHUTTER_LABELS,
    }
}

/// Neighbor in the discrete list (`dir` = -1 previous, +1 next). Wraps at ends.
pub fn step_prop_value(kind: PropKind, current: &str, dir: i32) -> Option<&'static str> {
    let choices = prop_choices(kind);
    if choices.is_empty() {
        return None;
    }
    let cur = current.trim();
    let idx = choices
        .iter()
        .position(|c| c.eq_ignore_ascii_case(cur))
        .unwrap_or(0);
    let len = choices.len() as i32;
    let next = (idx as i32 + dir).rem_euclid(len) as usize;
    Some(choices[next])
}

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
    if let Some((_, code)) = APERTURE_TABLE
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(&t))
    {
        return Ok(*code);
    }
    let num = t
        .trim_start_matches('f')
        .trim_start_matches('/')
        .parse::<f32>()
        .map_err(|_| Error::Unsupported(format!("aperture value '{s}'")))?;
    APERTURE_TABLE
        .iter()
        .min_by(|(la, _), (lb, _)| {
            let a = aperture_number(la).unwrap_or(f32::MAX);
            let b = aperture_number(lb).unwrap_or(f32::MAX);
            (a - num)
                .abs()
                .partial_cmp(&(b - num).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .filter(|(label, _)| {
            aperture_number(label)
                .map(|v| (v - num).abs() < 0.15)
                .unwrap_or(false)
        })
        .map(|(_, code)| *code)
        .ok_or_else(|| Error::Unsupported(format!("unsupported aperture {s}")))
}

fn aperture_number(label: &str) -> Option<f32> {
    label
        .trim()
        .to_ascii_lowercase()
        .trim_start_matches('f')
        .trim_start_matches('/')
        .parse()
        .ok()
}

pub fn format_aperture(code: u32) -> String {
    APERTURE_TABLE
        .iter()
        .find(|(_, c)| *c == code)
        .map(|(label, _)| (*label).to_string())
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

const ISO_LABELS: &[&str] = &[
    "auto", "50", "100", "125", "160", "200", "250", "320", "400", "500", "640", "800",
    "1000", "1250", "1600", "2000", "2500", "3200", "4000", "5000", "6400", "8000", "10000",
    "12800", "16000", "20000", "25600", "32000", "40000", "51200",
];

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

const APERTURE_LABELS: &[&str] = &[
    "f/1.0", "f/1.1", "f/1.2", "f/1.4", "f/1.6", "f/1.8", "f/2", "f/2.2", "f/2.5", "f/2.8",
    "f/3.2", "f/3.5", "f/4", "f/4.5", "f/5", "f/5.6", "f/6.3", "f/7.1", "f/8", "f/9", "f/10",
    "f/11", "f/13", "f/14", "f/16", "f/18", "f/20", "f/22", "f/25", "f/29", "f/32",
];

const APERTURE_TABLE: &[(&str, u32)] = &[
    ("f/1.0", 0x08),
    ("f/1.1", 0x0B),
    ("f/1.2", 0x0C),
    ("f/1.4", 0x10),
    ("f/1.6", 0x13),
    ("f/1.8", 0x15),
    ("f/2", 0x18),
    ("f/2.2", 0x1B),
    ("f/2.5", 0x1D),
    ("f/2.8", 0x20),
    ("f/3.2", 0x23),
    ("f/3.5", 0x25),
    ("f/4", 0x28),
    ("f/4.5", 0x2B),
    ("f/5", 0x2D),
    ("f/5.6", 0x30),
    ("f/6.3", 0x33),
    ("f/7.1", 0x35),
    ("f/8", 0x38),
    ("f/9", 0x3B),
    ("f/10", 0x3D),
    ("f/11", 0x40),
    ("f/13", 0x43),
    ("f/14", 0x45),
    ("f/16", 0x48),
    ("f/18", 0x4B),
    ("f/20", 0x4D),
    ("f/22", 0x50),
    ("f/25", 0x53),
    ("f/29", 0x55),
    ("f/32", 0x58),
];

const SHUTTER_LABELS: &[&str] = &[
    "bulb", "30", "25", "20", "15", "13", "10", "8", "6", "5", "4", "3.2", "2.5", "2", "1.6",
    "1.3", "1", "0.8", "0.6", "0.5", "0.4", "0.3", "1/4", "1/5", "1/6", "1/8", "1/10", "1/13",
    "1/15", "1/20", "1/25", "1/30", "1/40", "1/50", "1/60", "1/80", "1/100", "1/125", "1/160",
    "1/200", "1/250", "1/320", "1/400", "1/500", "1/640", "1/800", "1/1000", "1/1250", "1/1600",
    "1/2000", "1/2500", "1/3200", "1/4000", "1/5000", "1/6400", "1/8000",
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
