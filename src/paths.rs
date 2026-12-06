//! Local filesystem helpers for captured media.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Default folder for saved stills: `<cwd>/photos` (created on demand).
pub fn photos_dir() -> Result<PathBuf> {
    let dir = std::env::current_dir()
        .map_err(|e| Error::Other(format!("current dir: {e}")))?
        .join("photos");
    fs::create_dir_all(&dir)
        .map_err(|e| Error::Other(format!("create photos dir {}: {e}", dir.display())))?;
    Ok(dir)
}

/// Write `data` under `photos/` using `file_name` (no path separators).
pub fn save_to_photos(file_name: &str, data: &[u8]) -> Result<PathBuf> {
    let safe = file_name
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("capture.bin");
    let path = photos_dir()?.join(safe);
    fs::write(&path, data)
        .map_err(|e| Error::Other(format!("write {}: {e}", path.display())))?;
    Ok(path)
}

/// Always open a Save dialog, defaulting to `photos/` + suggested name.
/// Returns `None` if the user cancels.
pub fn save_dialog(suggested_name: &str, data: &[u8]) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new().set_file_name(suggested_name);
    if let Ok(dir) = photos_dir() {
        dlg = dlg.set_directory(dir);
    }
    let lower = suggested_name.to_ascii_lowercase();
    if lower.ends_with(".cr3") {
        dlg = dlg.add_filter("Canon RAW CR3", &["cr3"]);
    } else if lower.ends_with(".cr2") {
        dlg = dlg.add_filter("Canon RAW CR2", &["cr2"]);
    }
    dlg = dlg.add_filter("JPEG", &["jpg", "jpeg"]);
    dlg = dlg.add_filter("Tous les fichiers", &["*"]);
    let path = dlg.save_file()?;
    if let Err(e) = fs::write(&path, data) {
        tracing::error!(error = %e, path = %path.display(), "save dialog write");
        return None;
    }
    tracing::info!(path = %path.display(), "saved via dialog");
    Some(path)
}

#[allow(dead_code)]
pub fn photos_dir_path() -> PathBuf {
    photos_dir().unwrap_or_else(|_| PathBuf::from("photos"))
}

#[allow(dead_code)]
pub fn ensure_photos_dir() -> bool {
    photos_dir().is_ok()
}

#[allow(dead_code)]
pub fn join_photos(name: &str) -> PathBuf {
    Path::new("photos").join(name)
}
