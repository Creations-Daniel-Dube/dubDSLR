pub mod ccapi;
pub mod props;
pub mod ptpip;

use async_trait::async_trait;

pub use props::{CameraProps, CaptureResult, ObjectKind, PropKind};
pub use ptpip::values::{prop_choices, step_prop_value};

use crate::error::Result;

/// Shared camera control surface for PTP/IP and CCAPI backends.
#[async_trait]
pub trait Camera: Send {
    async fn connect(&mut self) -> Result<()>;
    async fn disconnect(&mut self) -> Result<()>;
    async fn get_props(&mut self) -> Result<CameraProps>;
    async fn set_prop(&mut self, prop: PropKind, value: &str) -> Result<()>;
    /// Shoot; return a JPEG preview only. Full files remain on the SD card.
    async fn capture(&mut self) -> Result<CaptureResult>;
    async fn start_liveview(&mut self) -> Result<()>;
    async fn stop_liveview(&mut self) -> Result<()>;
    async fn next_frame(&mut self) -> Result<Vec<u8>>;
    /// Prevent camera Wi-Fi / auto-power-off while the session is idle.
    async fn keepalive(&mut self) -> Result<()>;
    fn backend_name(&self) -> &'static str;
    fn target(&self) -> &str;
}
