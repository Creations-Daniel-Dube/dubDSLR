use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use dubdslr::camera::{Camera, PropKind};
use egui::RichText;
use tokio::sync::Mutex;

use super::liveview::JpegView;
use super::session::{IdentityInfo, JobBridge};
use super::theme::{ACCENT, MUTED, OK};
use dubdslr::manager::BackendKind;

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
    pub live_running: Arc<AtomicBool>,
    /// When true, stopping the poller leaves camera EVF on (for still capture).
    pub live_keep_evf: Arc<AtomicBool>,
    pub live_interval_ms: u64,
    pub live_view: JpegView,
    pub capture_view: JpegView,
    pub last_capture: Option<(String, Vec<u8>)>,
    pub identity: Option<IdentityInfo>,
    pub identity_name_edit: String,
    pub identity_busy: bool,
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
            live_running: Arc::new(AtomicBool::new(false)),
            live_keep_evf: Arc::new(AtomicBool::new(false)),
            live_interval_ms: 200,
            live_view: JpegView::default(),
            capture_view: JpegView::default(),
            last_capture: None,
            identity: None,
            identity_name_edit: String::new(),
            identity_busy: false,
        }
    }

    pub fn on_disconnect(&mut self, bridge: &JobBridge) {
        self.live_keep_evf.store(false, Ordering::SeqCst);
        bridge.stop_liveview_flag(&self.live_running);
        self.live_view.clear();
        self.capture_view.clear();
        self.last_capture = None;
        self.props_busy = false;
        self.shoot_busy = false;
    }

    pub fn show_chrome(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        ctx: &egui::Context,
        camera: &Arc<Mutex<Box<dyn Camera>>>,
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
                    self.live_keep_evf.store(false, Ordering::SeqCst);
                    bridge.stop_liveview_flag(&self.live_running);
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
                    if self.tab == Tab::LiveView && tab != Tab::LiveView {
                        // Keep liveview running across tabs unless user stops it —
                        // no auto-stop on tab change for better UX while shooting.
                    }
                    self.tab = tab;
                    if tab == Tab::Exposure && !self.props_busy {
                        self.props_busy = true;
                        bridge.refresh_props(ctx, camera.clone());
                    }
                    if tab == Tab::Identity && self.identity.is_none() && !self.identity_busy {
                        self.identity_busy = true;
                        bridge.load_identity(ctx, self.identity_name_edit.clone());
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
        ctx: &egui::Context,
        camera: &Arc<Mutex<Box<dyn Camera>>>,
        connect_backend: BackendKind,
        connect_name: &str,
    ) {
        match self.tab {
            Tab::LiveView => self.show_liveview(ui, bridge, ctx, camera),
            Tab::Exposure => self.show_exposure(ui, bridge, ctx, camera),
            Tab::Capture => self.show_capture(ui, bridge, ctx, camera),
            Tab::Identity => self.show_identity(ui, bridge, ctx, connect_backend, connect_name),
        }
    }

    fn show_liveview(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        ctx: &egui::Context,
        camera: &Arc<Mutex<Box<dyn Camera>>>,
    ) {
        let running = self.live_running.load(Ordering::SeqCst);
        ui.horizontal(|ui| {
            if !running {
                if ui
                    .add(egui::Button::new("Démarrer").fill(OK))
                    .clicked()
                {
                    self.live_keep_evf.store(false, Ordering::SeqCst);
                    bridge.start_liveview(
                        ctx,
                        camera.clone(),
                        self.live_running.clone(),
                        self.live_keep_evf.clone(),
                        self.live_interval_ms,
                    );
                }
            } else if ui.button("Arrêter").clicked() {
                self.live_keep_evf.store(false, Ordering::SeqCst);
                bridge.stop_liveview_flag(&self.live_running);
            }
            ui.label("Intervalle");
            ui.add(
                egui::DragValue::new(&mut self.live_interval_ms)
                    .range(50..=1000)
                    .suffix(" ms")
                    .speed(5.0),
            );
            if running {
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

    fn show_exposure(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        ctx: &egui::Context,
        camera: &Arc<Mutex<Box<dyn Camera>>>,
    ) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.props_busy, egui::Button::new("Rafraîchir"))
                .clicked()
            {
                self.props_busy = true;
                bridge.refresh_props(ctx, camera.clone());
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
            bridge.set_prop(ctx, camera.clone(), kind, value);
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new("Exemples : 400  ·  f/5.6  ·  1/125  (ou auto / bulb selon le backend)")
                .color(MUTED)
                .small(),
        );
    }

    fn show_capture(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        ctx: &egui::Context,
        camera: &Arc<Mutex<Box<dyn Camera>>>,
    ) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.shoot_busy,
                    egui::Button::new(RichText::new("Déclencher").strong()).fill(ACCENT),
                )
                .clicked()
            {
                // Pause EVF *polling* but keep the camera in live view for the shot.
                if self.live_running.load(Ordering::SeqCst) {
                    self.live_keep_evf.store(true, Ordering::SeqCst);
                    bridge.stop_liveview_flag(&self.live_running);
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
                self.shoot_busy = true;
                bridge.capture(ctx, camera.clone());
            }
            if self.shoot_busy {
                ui.spinner();
                ui.label("Capture…");
            }
            if let Some((name, data)) = &self.last_capture {
                ui.label(
                    RichText::new(format!("{name}  ·  {} Ko", data.len() / 1024)).color(MUTED),
                );
                if ui.button("Enregistrer…").clicked() {
                    let suggested = name.clone();
                    let bytes = data.clone();
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name(&suggested)
                        .add_filter("JPEG", &["jpg", "jpeg"])
                        .save_file()
                    {
                        if let Err(e) = std::fs::write(&path, &bytes) {
                            // surfaced via status in app if needed; keep silent here
                            tracing::error!(error = %e, "save capture");
                        } else {
                            tracing::info!(path = %path.display(), "saved capture");
                        }
                    }
                }
            }
        });
        ui.add_space(8.0);
        egui::Frame::group(ui.style())
            .inner_margin(8.0)
            .show(ui, |ui| {
                let h = (ui.available_height() - 8.0).max(200.0);
                self.capture_view.show(ui, h);
            });
    }

    fn show_identity(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        ctx: &egui::Context,
        _connect_backend: BackendKind,
        default_name: &str,
    ) {
        if self.identity.is_none() && !self.identity_busy {
            self.identity_busy = true;
            let name = if self.identity_name_edit.is_empty() {
                default_name.to_string()
            } else {
                self.identity_name_edit.clone()
            };
            bridge.load_identity(ctx, name);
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
                if let Some(info) = &self.identity {
                    self.identity_busy = true;
                    bridge.save_identity_name(
                        ctx,
                        info.guid_hex.clone(),
                        self.identity_name_edit.clone(),
                    );
                }
            }
            if ui
                .add_enabled(
                    !self.identity_busy,
                    egui::Button::new("Régénérer le GUID"),
                )
                .clicked()
            {
                self.identity_busy = true;
                let name = if self.identity_name_edit.is_empty() {
                    default_name.to_string()
                } else {
                    self.identity_name_edit.clone()
                };
                bridge.regenerate_identity(ctx, name);
            }
        });
    }
}
