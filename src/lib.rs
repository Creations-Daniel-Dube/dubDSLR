pub mod camera;
pub mod discovery;
pub mod error;
pub mod identity;
pub mod manager;
pub mod preview;

pub use camera::{
    Camera, CameraProps, CaptureResult, DownloadedObject, ObjectKind, PendingObject, PropKind,
};
pub use error::{Error, Result};
pub use identity::Identity;
pub use manager::{open_camera, BackendKind};
pub use preview::jpeg_vignette;
