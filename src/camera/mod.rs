pub mod ccapi;
pub mod props;
pub mod ptpip;

use async_trait::async_trait;

pub use props::{
    CameraProps, CaptureResult, DownloadedObject, ObjectKind, PendingObject, PropKind,
};

use crate::error::Result;

/// Shared camera control surface for PTP/IP and CCAPI backends.
#[async_trait]
pub trait Camera: Send {
    async fn connect(&mut self) -> Result<()>;
    async fn disconnect(&mut self) -> Result<()>;
    async fn get_props(&mut self) -> Result<CameraProps>;
    async fn set_prop(&mut self, prop: PropKind, value: &str) -> Result<()>;
    /// Shoot and return a JPEG preview quickly; large RAW stays in `pending`.
    async fn capture(&mut self) -> Result<CaptureResult>;
    /// Pull a previously pending object (full file).
    async fn download_pending(&mut self, handle: u32) -> Result<DownloadedObject>;
    /// Release a pending transfer without downloading (TransferComplete / skip).
    async fn dismiss_pending(&mut self, handle: u32) -> Result<()>;
    async fn start_liveview(&mut self) -> Result<()>;
    async fn stop_liveview(&mut self) -> Result<()>;
    async fn next_frame(&mut self) -> Result<Vec<u8>>;
    /// Prevent camera Wi-Fi / auto-power-off while the session is idle.
    async fn keepalive(&mut self) -> Result<()>;
    /// Optional sink for byte-count progress during `download_pending`.
    fn set_download_progress(&mut self, _sink: Option<std::sync::mpsc::Sender<usize>>) {}
    fn backend_name(&self) -> &'static str;
    fn target(&self) -> &str;
}
