pub mod camera;
pub mod discovery;
pub mod error;
pub mod identity;
pub mod manager;

pub use camera::{Camera, CameraProps, CaptureResult, PropKind};
pub use error::{Error, Result};
pub use identity::Identity;
pub use manager::{open_camera, BackendKind};
