use std::fmt;

use serde::{Deserialize, Serialize};

/// High-level shooting properties exposed by both backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PropKind {
    Iso,
    Aperture,
    Shutter,
}

impl PropKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "iso" | "isospeed" => Some(Self::Iso),
            "av" | "aperture" | "fnumber" => Some(Self::Aperture),
            "tv" | "shutter" | "shutterspeed" => Some(Self::Shutter),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Iso => "iso",
            Self::Aperture => "aperture",
            Self::Shutter => "shutter",
        }
    }
}

impl fmt::Display for PropKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraProps {
    pub iso: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
}

impl Default for CameraProps {
    fn default() -> Self {
        Self {
            iso: None,
            aperture: None,
            shutter: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CaptureResult {
    pub data: Vec<u8>,
    pub suggested_name: String,
    /// Optional JPEG suitable for on-screen vignette (extracted early from RAW if needed).
    pub preview_jpeg: Option<Vec<u8>>,
    /// False when the camera closed TCP after the transfer (common on 6D Wi-Fi + CR2).
    pub session_alive: bool,
}
