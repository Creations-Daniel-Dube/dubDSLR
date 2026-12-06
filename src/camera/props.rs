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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Jpeg,
    Raw,
    Other,
}

impl ObjectKind {
    pub fn from_ptp_format(format: Option<u16>) -> Self {
        match format {
            Some(0x3801) | Some(0x3804) => Self::Jpeg, // Exif/JPEG, JFIF
            Some(0xB103) => Self::Raw,                 // CR2
            Some(0xB108) | Some(0xB10A) => Self::Raw,  // CR3
            _ => Self::Other,
        }
    }

    /// File extension from PTP ObjectFormat (CR2 vs CR3).
    pub fn extension_for_format(format: Option<u16>) -> &'static str {
        match format {
            Some(0x3801) | Some(0x3804) => "JPG",
            Some(0xB103) => "CR2",
            Some(0xB108) | Some(0xB10A) => "CR3",
            _ => "BIN",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "JPG",
            // Prefer CR3 only when format unknown and kind is Raw — callers should
            // use `extension_for_format` when the PTP code is available.
            Self::Raw => "CR2",
            Self::Other => "BIN",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Raw => "RAW",
            Self::Other => "fichier",
        }
    }

    pub fn is_cr3(format: Option<u16>) -> bool {
        matches!(format, Some(0xB108) | Some(0xB10A))
    }
}

/// Object still on the transfer queue — download on demand (avoids multi‑MB RAW on Wi‑Fi).
#[derive(Debug, Clone)]
pub struct PendingObject {
    pub handle: u32,
    pub format: Option<u16>,
    pub kind: ObjectKind,
    pub name: String,
    pub size_hint: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct CaptureResult {
    /// Fast preview for the UI (JPEG bytes).
    pub preview_jpeg: Vec<u8>,
    pub suggested_name: String,
    /// Full files (typically RAW) left for later download in this session.
    pub pending: Vec<PendingObject>,
    /// False when the camera closed TCP after the transfer (common on 6D Wi-Fi + CR2).
    pub session_alive: bool,
}

#[derive(Debug, Clone)]
pub struct DownloadedObject {
    pub data: Vec<u8>,
    pub suggested_name: String,
    pub session_alive: bool,
}
