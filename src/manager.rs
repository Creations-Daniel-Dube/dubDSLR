//! Backend selection: try PTP/IP first, then CCAPI (Auto).

use std::sync::Arc;

use tokio::sync::Mutex;

use crate::camera::ccapi::CcapiBackend;
use crate::camera::ptpip::PtpIpBackend;
use crate::camera::Camera;
use crate::error::{Error, Result};
use crate::identity::Identity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum BackendKind {
    Auto,
    Ptpip,
    Ccapi,
}

pub async fn open_camera(
    host: &str,
    backend: BackendKind,
    identity: Identity,
) -> Result<Arc<Mutex<Box<dyn Camera>>>> {
    match backend {
        BackendKind::Ptpip => {
            let mut cam = PtpIpBackend::new(host, identity);
            cam.connect().await?;
            Ok(Arc::new(Mutex::new(Box::new(cam))))
        }
        BackendKind::Ccapi => {
            let mut cam = CcapiBackend::new(host);
            cam.connect().await?;
            Ok(Arc::new(Mutex::new(Box::new(cam))))
        }
        BackendKind::Auto => {
            // PTP/IP first (6D, 7D, R, …), then CCAPI if available.
            let mut ptp = PtpIpBackend::new(host, identity);
            match ptp.connect().await {
                Ok(()) => {
                    tracing::info!("auto-selected PTP/IP");
                    Ok(Arc::new(Mutex::new(Box::new(ptp))))
                }
                Err(ptpip_err) => {
                    tracing::info!(
                        error = %ptpip_err,
                        "PTP/IP failed - trying CCAPI"
                    );
                    if CcapiBackend::probe(host).await {
                        let mut cam = CcapiBackend::new(host);
                        cam.connect().await?;
                        Ok(Arc::new(Mutex::new(Box::new(cam))))
                    } else {
                        Err(ptpip_err)
                    }
                }
            }
        }
    }
}

pub async fn connect_only(
    host: &str,
    backend: BackendKind,
    identity: Identity,
) -> Result<(String, String)> {
    let cam = open_camera(host, backend, identity).await?;
    let guard = cam.lock().await;
    Ok((
        guard.backend_name().to_string(),
        guard.target().to_string(),
    ))
}

pub fn require_host(host: Option<&str>) -> Result<String> {
    host.map(|s| s.to_string())
        .ok_or_else(|| Error::Other("missing --host <camera-ip>".into()))
}
