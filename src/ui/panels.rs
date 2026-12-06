use dubdslr::camera::{PendingObject, PropKind};
use egui::RichText;

use super::liveview::JpegView;
use super::session::{IdentityInfo, JobBridge};
use super::theme::{ACCENT, MUTED, OK};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    LiveView,
    Exposure,
    Capture,
    Identity,
}

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::LiveView => "Live view",
            Self::Exposure => "Exposition",
            Self::Capture => "Capture",
            Self::Identity => "Identité",
        }
    }
}

pub struct ControlPanels {
    pub tab: Tab,
    pub iso: String,
    pub aperture: String,
    pub shutter: String,
    pub props_busy: bool,
    pub shoot_busy: bool,
    pub live_running: bool,
    pub live_interval_ms: u64,
    pub live_view: JpegView,
    pub capture_view: JpegView,
    /// Last JPEG preview (for Enregistrer aperçu).
    pub last_preview: Option<(String, Vec<u8>)>,
    /// Full files still on the camera transfer queue.
    pub pending: Vec<PendingObject>,
    pub identity: Option<IdentityInfo>,
    pub identity_name_edit: String,
    pub identity_busy: bool,
    pub download_bytes: Option<usize>,
    pub download_busy: Option<u32>,
}

impl ControlPanels {
    pub fn new() -> Self {
        Self {
            tab: Tab::LiveView,
            iso: String::new(),
            aperture: String::new(),
            shutter: String::new(),
            props_busy: false,
            shoot_busy: false,
            live_running: false,
            live_interval_ms: 200,
            live_view: JpegView::default(),
            capture_view: JpegView::default(),
            last_preview: None,
            pending: Vec::new(),
            identity: None,
            identity_name_edit: String::new(),
            identity_busy: false,
            download_bytes: None,
            download_busy: None,
        }
    }

    pub fn on_disconnect(&mut self, bridge: &JobBridge) {
        bridge.stop_liveview(false);
        self.live_running = false;
        self.live_view.clear();
        self.capture_view.clear();
        self.last_preview = None;
        self.pending.clear();
        self.props_busy = false;
        self.shoot_busy = false;
        self.download_bytes = None;
        self.download_busy = None;
    }

    pub fn show_chrome(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        backend: &str,
        target: &str,
        disconnecting: bool,
    ) -> bool {
        let mut want_disconnect = false;
        ui.horizontal(|ui| {
            ui.heading(RichText::new("dubDSLR").color(ACCENT));
            ui.separator();
            ui.label(RichText::new("Connecté").color(OK).strong());
            ui.label(format!("{backend}  ·  {target}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!disconnecting, egui::Button::new("Déconnecter"))
                    .clicked()
                {
                    bridge.stop_liveview(false);
                    self.live_running = false;
                    want_disconnect = true;
                }
                if disconnecting {
                    ui.spinner();
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for tab in [Tab::LiveView, Tab::Exposure, Tab::Capture, Tab::Identity] {
                let selected = self.tab == tab;
                if ui
                    .selectable_label(selected, RichText::new(tab.label()).size(15.0))
                    .clicked()
                {
                    self.tab = tab;
                    if tab == Tab::Exposure && !self.props_busy {
                        self.props_busy = true;
                        bridge.refresh_props();
                    }
                    if tab == Tab::Identity && self.identity.is_none() && !self.identity_busy {
                        self.identity_busy = true;
                        bridge.load_identity(self.identity_name_edit.clone());
                    }
                }
            }
        });
        ui.separator();
        want_disconnect
    }

    pub fn show_tab(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        connect_name: &str,
    ) {
        match self.tab {
            Tab::LiveView => self.show_liveview(ui, bridge),
            Tab::Exposure => self.show_exposure(ui, bridge),
            Tab::Capture => self.show_capture(ui, bridge),
            Tab::Identity => self.show_identity(ui, bridge, connect_name),
        }
    }

    fn show_liveview(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        ui.horizontal(|ui| {
            if !self.live_running {
                if ui
                    .add(egui::Button::new("Démarrer").fill(OK))
                    .clicked()
                {
                    bridge.start_liveview(self.live_interval_ms);
                }
            } else if ui.button("Arrêter").clicked() {
                bridge.stop_liveview(false);
            }
            ui.label("Intervalle");
            ui.add(
                egui::DragValue::new(&mut self.live_interval_ms)
                    .range(50..=1000)
                    .suffix(" ms")
                    .speed(5.0),
            );
            if self.live_running {
                ui.spinner();
                ui.label(RichText::new("Live").color(OK));
            }
            if self.live_view.width > 0 {
                ui.label(
                    RichText::new(format!(
                        "{}×{}  ·  {} Ko",
                        self.live_view.width,
                        self.live_view.height,
                        self.live_view.last_bytes / 1024
                    ))
                    .color(MUTED)
                    .small(),
                );
            }
        });
        ui.add_space(8.0);
        egui::Frame::group(ui.style())
            .inner_margin(8.0)
            .show(ui, |ui| {
                let h = (ui.available_height() - 8.0).max(200.0);
                self.live_view.show(ui, h);
            });
    }

    fn show_exposure(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.props_busy, egui::Button::new("Rafraîchir"))
                .clicked()
            {
                self.props_busy = true;
                bridge.refresh_props();
            }
            if self.props_busy {
                ui.spinner();
            }
        });
        ui.add_space(12.0);

        let busy = self.props_busy;
        let mut apply: Option<(PropKind, String)> = None;

        egui::Grid::new("exposure_grid")
            .num_columns(3)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                for (label, value, kind) in [
                    ("ISO", &mut self.iso, PropKind::Iso),
                    ("Ouverture", &mut self.aperture, PropKind::Aperture),
                    ("Vitesse", &mut self.shutter, PropKind::Shutter),
                ] {
                    ui.label(RichText::new(label).strong());
                    ui.add(egui::TextEdit::singleline(value).desired_width(140.0));
                    if ui
                        .add_enabled(!busy && !value.is_empty(), egui::Button::new("Appliquer"))
                        .clicked()
                    {
                        apply = Some((kind, value.clone()));
                    }
                    ui.end_row();
                }
            });

        if let Some((kind, value)) = apply {
            self.props_busy = true;
            bridge.set_prop(kind, value);
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new("Exemples : 400  ·  f/5.6  ·  1/125  (ou auto / bulb selon le backend)")
                .color(MUTED)
                .small(),
        );
    }

    fn show_capture(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        ui.horizontal(|ui| {
            let busy = self.shoot_busy || self.download_busy.is_some();
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(RichText::new("Déclencher").strong()).fill(ACCENT),
                )
                .clicked()
            {
                self.shoot_busy = true;
                self.download_bytes = None;
                bridge.capture();
            }
            if self.shoot_busy {
                ui.spinner();
                ui.label("Capture (aperçu)…");
            } else if self.download_busy.is_some() {
                ui.spinner();
                if let Some(n) = self.download_bytes {
                    ui.label(format!("Téléchargement… {} Ko", n / 1024));
                } else {
                    ui.label("Téléchargement fichier…");
                }
            }
            if let Some((name, data)) = &self.last_preview {
                ui.label(
                    RichText::new(format!("Aperçu {name}  ·  {} Ko", data.len() / 1024))
                        .color(MUTED),
                );
                if ui.button("Enregistrer aperçu…").clicked() {
                    let suggested = name.clone();
                    let bytes = data.clone();
                    std::thread::Builder::new()
                        .name("dubdslr-save".into())
                        .spawn(move || {
                            let dlg = rfd::FileDialog::new()
                                .set_file_name(&suggested)
                                .add_filter("JPEG", &["jpg", "jpeg"]);
                            if let Some(path) = dlg.save_file() {
                                if let Err(e) = std::fs::write(&path, &bytes) {
                                    tracing::error!(error = %e, "save preview");
                                } else {
                                    tracing::info!(path = %path.display(), "saved preview");
                                }
                            }
                        })
                        .ok();
                }
            }
        });

        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Le déclenchement n’envoie que l’aperçu JPEG. Les RAW restent en file — téléchargez-les quand vous voulez.",
            )
            .color(MUTED)
            .small(),
        );

        if !self.pending.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Fichiers en attente").strong());
            let pending = self.pending.clone();
            let download_busy = self.download_busy;
            for obj in pending {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{}  ·  {}{}",
                        obj.name,
                        obj.kind.label(),
                        obj.size_hint
                            .map(|s| format!("  ·  ~{} Mo", s / (1024 * 1024)))
                            .unwrap_or_default()
                    ));
                    let row_busy = download_busy == Some(obj.handle);
                    if ui
                        .add_enabled(
                            download_busy.is_none() && !self.shoot_busy,
                            egui::Button::new("Télécharger"),
                        )
                        .clicked()
                    {
                        self.download_busy = Some(obj.handle);
                        self.download_bytes = None;
                        bridge.download_pending(obj.handle);
                    }
                    if ui
                        .add_enabled(!row_busy && download_busy.is_none(), egui::Button::new("Ignorer"))
                        .clicked()
                    {
                        bridge.dismiss_pending(obj.handle);
                    }
                });
            }
        }

        ui.add_space(8.0);
        egui::Frame::group(ui.style())
            .inner_margin(8.0)
            .show(ui, |ui| {
                let h = (ui.available_height() - 8.0).max(200.0);
                self.capture_view.show(ui, h);
            });
    }

    fn show_identity(&mut self, ui: &mut egui::Ui, bridge: &JobBridge, default_name: &str) {
        if self.identity.is_none() && !self.identity_busy {
            self.identity_busy = true;
            let name = if self.identity_name_edit.is_empty() {
                default_name.to_string()
            } else {
                self.identity_name_edit.clone()
            };
            bridge.load_identity(name);
        }

        ui.label(
            RichText::new("Identité PTP/IP persistante (GUID client + nom affiché sur la caméra).")
                .color(MUTED),
        );
        ui.add_space(8.0);

        if self.identity_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Chargement…");
            });
        }

        if let Some(info) = &self.identity {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Fichier").strong());
                ui.monospace(&info.path);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("GUID").strong());
                ui.monospace(&info.guid_hex);
            });
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("Nom client").strong());
            ui.add(
                egui::TextEdit::singleline(&mut self.identity_name_edit)
                    .desired_width(200.0)
                    .hint_text("dubDSLR"),
            );
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.identity_busy, egui::Button::new("Enregistrer le nom"))
                .clicked()
            {
                self.identity_busy = true;
                bridge.save_identity_name(self.identity_name_edit.clone());
            }
            if ui
                .add_enabled(!self.identity_busy, egui::Button::new("Régénérer le GUID"))
                .clicked()
            {
                self.identity_busy = true;
                let name = if self.identity_name_edit.is_empty() {
                    default_name.to_string()
                } else {
                    self.identity_name_edit.clone()
                };
                bridge.regenerate_identity(name);
            }
        });

    }
}
