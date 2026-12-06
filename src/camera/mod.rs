pub mod ccapi;
pub mod props;
pub mod ptpip;

use async_trait::async_trait;

pub use props::{CameraProps, CaptureResult, PropKind};

use crate::error::Result;

/// Shared camera control surface for PTP/IP and CCAPI backends.
#[async_trait]
pub trait Camera: Send {
    async fn connect(&mut self) -> Result<()>;
    async fn disconnect(&mut self) -> Result<()>;
    async fn get_props(&mut self) -> Result<CameraProps>;
    async fn set_prop(&mut self, prop: PropKind, value: &str) -> Result<()>;
    async fn capture(&mut self) -> Result<CaptureResult>;
    async fn start_liveview(&mut self) -> Result<()>;
    async fn stop_liveview(&mut self) -> Result<()>;
    async fn next_frame(&mut self) -> Result<Vec<u8>>;
    fn backend_name(&self) -> &'static str;
    fn target(&self) -> &str;
}
