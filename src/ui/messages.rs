//! Cross-thread messages: UI ↔ Comm ↔ Process.

use std::sync::Arc;

use dubdslr::camera::{CameraProps, PropKind};
use dubdslr::discovery::DiscoveredCamera;
use dubdslr::manager::BackendKind;

use super::session::IdentityInfo;

/// Decoded image ready for egui texture upload (produced on the process thread).
#[derive(Clone)]
pub struct RgbaFrame {
    pub width: usize,
    pub height: usize,
    pub pixels: Arc<[u8]>,
    pub source_bytes: usize,
}

/// Commands from the UI thread to the communications worker.
pub enum CommCmd {
    Discover {
        seconds: u64,
    },
    Connect {
        host: String,
        backend: BackendKind,
        name: String,
    },
    Disconnect,
    RefreshProps,
    SetProp {
        kind: PropKind,
        value: String,
    },
    Capture,
    StartLive {
        interval_ms: u64,
    },
    /// Stop polling frames; `keep_evf` leaves camera EVF on (for still capture).
    StopLive {
        keep_evf: bool,
    },
    LoadIdentity {
        name: String,
    },
    SaveIdentity {
        name: String,
    },
    RegenerateIdentity {
        name: String,
    },
    Shutdown,
}

/// Heavy CPU jobs for the process worker (never block UI or PTP I/O).
pub enum ProcessJob {
    CaptureDone {
        data: Vec<u8>,
        suggested_name: String,
        preview_jpeg: Option<Vec<u8>>,
    },
}

/// Events delivered to the egui UI thread.
pub enum UiMsg {
    DiscoverDone(Result<Vec<DiscoveredCamera>, String>),
    Connected {
        backend: String,
        target: String,
    },
    ConnectFailed(String),
    Disconnected,
    DisconnectFailed(String),
    Props(Result<CameraProps, String>),
    PropSet(Result<(), String>),
    /// Full capture finished (file + optional decoded preview).
    Captured {
        name: String,
        data: Vec<u8>,
        preview: Option<RgbaFrame>,
        error: Option<String>,
    },
    CaptureFailed(String),
    /// TCP/PTP session died — UI must return to the connect screen.
    SessionLost(String),
    #[allow(dead_code)]
    DownloadProgress {
        received: usize,
    },
    LiveStarted(Result<(), String>),
    LiveStopped(Result<(), String>),
    LivePaused,
    LiveError(String),
    IdentityLoaded(Result<IdentityInfo, String>),
    IdentitySaved(Result<IdentityInfo, String>),
    Status(String),
}
