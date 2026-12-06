pub mod camera;
pub mod discovery;
pub mod error;
pub mod identity;
pub mod manager;
pub mod paths;
pub mod preview;

pub use camera::{
    Camera, CameraProps, CaptureResult, DownloadedObject, ObjectKind, PendingObject, PropKind,
};
pub use error::{Error, Result};
pub use identity::Identity;
pub use manager::{open_camera, BackendKind};
pub use paths::{photos_dir, save_dialog, save_to_photos};
pub use preview::{correct_filename, jpeg_vignette, sniff_extension};
