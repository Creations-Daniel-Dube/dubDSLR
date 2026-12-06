use egui::{ColorImage, TextureHandle, TextureOptions};

use super::messages::RgbaFrame;

/// Holds the latest live-view (or capture preview) texture.
#[derive(Default)]
pub struct JpegView {
    pub texture: Option<TextureHandle>,
    pub last_bytes: usize,
    pub width: usize,
    pub height: usize,
}

impl JpegView {
    pub fn update_from_rgba(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        frame: &RgbaFrame,
    ) -> Result<(), String> {
        if frame.pixels.len() != frame.width.saturating_mul(frame.height).saturating_mul(4) {
            return Err("buffer RGBA invalide".into());
        }
        let color = ColorImage::from_rgba_unmultiplied(
            [frame.width, frame.height],
            frame.pixels.as_ref(),
        );
        match &mut self.texture {
            Some(tex) => tex.set(color, TextureOptions::LINEAR),
            None => {
                self.texture = Some(ctx.load_texture(id, color, TextureOptions::LINEAR));
            }
        }
        self.last_bytes = frame.source_bytes;
        self.width = frame.width;
        self.height = frame.height;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.texture = None;
        self.last_bytes = 0;
        self.width = 0;
        self.height = 0;
    }

    pub fn show(&self, ui: &mut egui::Ui, max_height: f32) {
        if let Some(tex) = &self.texture {
            let avail = ui.available_size();
            let aspect = self.width as f32 / self.height.max(1) as f32;
            let mut w = avail.x;
            let mut h = w / aspect;
            if h > max_height {
                h = max_height;
                w = h * aspect;
            }
            if w > avail.x {
                w = avail.x;
                h = w / aspect;
            }
            ui.image((tex.id(), egui::vec2(w, h)));
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("Aucune image").color(super::theme::MUTED));
            });
        }
    }
}
