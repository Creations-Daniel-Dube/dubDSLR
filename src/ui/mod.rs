mod comm_worker;
mod connect;
mod liveview;
mod messages;
mod panels;
mod process_worker;
mod session;
mod session_health;
mod slots;
mod theme;

use std::sync::mpsc;
use std::thread::JoinHandle;

use anyhow::{Context, Result};
use dubdslr::camera::CameraProps;
use dubdslr::manager::BackendKind;
use eframe::egui;

use connect::ConnectScreen;
use messages::UiMsg;
use panels::ControlPanels;
use process_worker::ProcessHub;
use session::{IdentityInfo, JobBridge};
use theme::MUTED;

enum Screen {
    Connect,
    Control { backend: String, target: String },
}

pub struct DubDslrApp {
    bridge: JobBridge,
    rx: mpsc::Receiver<UiMsg>,
    process: ProcessHub,
    screen: Screen,
    connect: ConnectScreen,
    panels: ControlPanels,
    status: String,
    error: Option<String>,
    disconnecting: bool,
    _comm_thread: JoinHandle<()>,
}

impl DubDslrApp {
    fn new(cc: &eframe::CreationContext<'_>, backend: BackendKind, client_name: String) -> Self {
        // Theme only — no network / disk / decode on the UI thread at startup.
        theme::apply(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);

        let (ui_tx, ui_rx) = mpsc::channel::<UiMsg>();
        let process = ProcessHub::spawn(ui_tx.clone());
        let (comm_tx, comm_rx) = comm_worker::command_channel();

        let comm_thread = comm_worker::spawn(
            comm_rx,
            ui_tx,
            process.live_jpeg_in.clone(),
            process.job_tx.clone(),
        );

        let bridge = JobBridge { comm: comm_tx };
        // Fire-and-forget discovery — never blocks first paint.
        bridge.discover(3);

        cc.egui_ctx.request_repaint();

        Self {
            bridge,
            rx: ui_rx,
            process,
            screen: Screen::Connect,
            connect: {
                let mut c = ConnectScreen::new(backend, client_name);
                c.discovering = true;
                c
            },
            panels: ControlPanels::new(),
            status: "Démarrage multi-thread… recherche SSDP".into(),
            error: None,
            disconnecting: false,
            _comm_thread: comm_thread,
        }
    }

    fn poll_messages(&mut self, ctx: &egui::Context) {
        // Pull the newest decoded live frame (drop backlog automatically via slot).
        if let Some(frame) = self.process.take_live_rgba() {
            if let Err(e) = self
                .panels
                .live_view
                .update_from_rgba(ctx, "liveview", &frame)
            {
                self.error = Some(e);
            }
            ctx.request_repaint();
        }

        let mut got = false;
        while let Ok(msg) = self.rx.try_recv() {
            got = true;
            match msg {
                UiMsg::DiscoverDone(result) => {
                    self.connect.discovering = false;
                    match result {
                        Ok(cams) => {
                            let n = cams.len();
                            self.connect.cameras = cams;
                            self.status = if n == 0 {
                                "Aucune caméra trouvée via SSDP.".into()
                            } else {
                                format!("{n} caméra(s) trouvée(s).")
                            };
                            if n > 0 {
                                self.error = None;
                            }
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.status = "Échec de la découverte.".into();
                        }
                    }
                }
                UiMsg::Connected { backend, target } => {
                    self.connect.connecting = false;
                    self.error = None;
                    self.status = format!("Connecté — {backend} @ {target}");
                    self.panels.identity_name_edit = self.connect.client_name.clone();
                    self.screen = Screen::Control { backend, target };
                    self.panels.props_busy = true;
                    self.bridge.refresh_props();
                }
                UiMsg::ConnectFailed(e) => {
                    self.connect.connecting = false;
                    self.error = Some(e);
                    self.status = "Connexion échouée.".into();
                }
                UiMsg::Disconnected => {
                    self.disconnecting = false;
                    self.panels.on_disconnect(&self.bridge);
                    self.screen = Screen::Connect;
                    self.status = "Déconnecté.".into();
                    self.error = None;
                }
                UiMsg::DisconnectFailed(e) => {
                    self.disconnecting = false;
                    self.panels.on_disconnect(&self.bridge);
                    self.screen = Screen::Connect;
                    self.error = Some(e);
                    self.status = "Déconnexion avec erreur — session locale fermée.".into();
                }
                UiMsg::Props(result) => {
                    self.panels.props_busy = false;
                    match result {
                        Ok(props) => {
                            apply_props(&mut self.panels, &props);
                            self.error = None;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                UiMsg::PropSet(result) => {
                    self.panels.props_busy = false;
                    if let Err(e) = result {
                        self.error = Some(e);
                    }
                }
                UiMsg::Captured {
                    name,
                    preview_jpeg,
                    preview,
                    pending,
                    error,
                } => {
                    self.panels.shoot_busy = false;
                    self.panels.download_bytes = None;
                    self.panels.live_running = false;
                    let kb = preview_jpeg.len() / 1024;
                    let n_pending = pending.len();
                    self.panels.pending = pending;
                    if let Some(frame) = preview {
                        if let Err(e) =
                            self.panels
                                .capture_view
                                .update_from_rgba(ctx, "capture", &frame)
                        {
                            self.error = Some(e);
                        } else {
                            self.error = error;
                        }
                    } else {
                        self.panels.capture_view.clear();
                        self.error = error;
                    }
                    self.status = if n_pending > 0 {
                        format!(
                            "Aperçu OK — {name} ({kb} Ko) · {n_pending} fichier(s) en attente"
                        )
                    } else {
                        format!("Aperçu OK — {name} ({kb} Ko)")
                    };
                    self.panels.last_preview = Some((name, preview_jpeg));
                }
                UiMsg::CaptureFailed(e) => {
                    self.panels.shoot_busy = false;
                    self.panels.download_bytes = None;
                    self.error = Some(e);
                    self.status = "Capture échouée.".into();
                }
                UiMsg::Downloaded {
                    name,
                    data,
                    preview,
                    error,
                } => {
                    self.panels.download_busy = None;
                    self.panels.download_bytes = None;
                    self.panels.pending.retain(|p| p.name != name);
                    let kb = data.len() / 1024;
                    if let Some(frame) = preview {
                        let _ = self
                            .panels
                            .capture_view
                            .update_from_rgba(ctx, "capture", &frame);
                    }
                    self.error = error;
                    self.status = format!("Téléchargé — {name} ({kb} Ko)");
                    let suggested = name.clone();
                    std::thread::Builder::new()
                        .name("dubdslr-save-full".into())
                        .spawn(move || {
                            let mut dlg = rfd::FileDialog::new().set_file_name(&suggested);
                            if suggested.to_ascii_lowercase().ends_with(".cr2") {
                                dlg = dlg.add_filter("Canon RAW", &["cr2"]);
                            }
                            dlg = dlg.add_filter("JPEG", &["jpg", "jpeg"]);
                            if let Some(path) = dlg.save_file() {
                                if let Err(e) = std::fs::write(&path, &data) {
                                    tracing::error!(error = %e, "save download");
                                } else {
                                    tracing::info!(path = %path.display(), "saved download");
                                }
                            }
                        })
                        .ok();
                }
                UiMsg::DownloadFailed(e) => {
                    self.panels.download_busy = None;
                    self.panels.download_bytes = None;
                    self.error = Some(e);
                    self.status = "Téléchargement échoué.".into();
                }
                UiMsg::PendingDismissed(handle) => {
                    self.panels.pending.retain(|p| p.handle != handle);
                    if self.panels.download_busy == Some(handle) {
                        self.panels.download_busy = None;
                    }
                }
                UiMsg::SessionLost(e) => {
                    self.disconnecting = false;
                    self.connect.connecting = false;
                    self.panels.shoot_busy = false;
                    self.panels.download_busy = None;
                    self.panels.download_bytes = None;
                    self.panels.on_disconnect(&self.bridge);
                    self.screen = Screen::Connect;
                    self.error = Some(e);
                    self.status =
                        "Session caméra perdue — reconnectez (Wi-Fi / Remote).".into();
                }
                UiMsg::DownloadProgress { received } => {
                    self.panels.download_bytes = Some(received);
                    self.status = format!("Téléchargement… {} Ko", received / 1024);
                }
                UiMsg::LiveStarted(result) => match result {
                    Ok(()) => {
                        self.panels.live_running = true;
                        self.status = "Live view démarré.".into();
                        self.error = None;
                    }
                    Err(e) => {
                        self.panels.live_running = false;
                        self.error = Some(e);
                        self.status = "Impossible de démarrer le live view.".into();
                    }
                },
                UiMsg::LiveStopped(result) => {
                    self.panels.live_running = false;
                    if let Err(e) = result {
                        self.error = Some(e);
                    }
                    self.status = "Live view arrêté.".into();
                }
                UiMsg::LivePaused => {
                    self.panels.live_running = false;
                }
                UiMsg::LiveError(e) => {
                    let soft = e.contains("not ready")
                        || e.contains("frame skipped")
                        || e.contains("CanonNotReady")
                        || e.contains("0xa102")
                        || e.contains("0xA102");
                    if !soft {
                        self.error = Some(e);
                    }
                }
                UiMsg::IdentityLoaded(result) | UiMsg::IdentitySaved(result) => {
                    self.panels.identity_busy = false;
                    match result {
                        Ok(info) => {
                            apply_identity(&mut self.panels, info);
                            self.status = "Identité à jour.".into();
                            self.error = None;
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.status = "Identité — erreur.".into();
                        }
                    }
                }
                UiMsg::Status(s) => {
                    self.status = s;
                }
            }
        }
        if got {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for DubDslrApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_messages(ctx);

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(err) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 90), format!("⚠ {err}"));
                } else {
                    ui.label(egui::RichText::new(&self.status).color(MUTED));
                }
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            match &self.screen {
                Screen::Connect => {
                    self.connect.show(ui, &self.bridge);
                }
                Screen::Control { backend, target } => {
                    let backend = backend.clone();
                    let target = target.clone();
                    let want_disconnect = self.panels.show_chrome(
                        ui,
                        &self.bridge,
                        &backend,
                        &target,
                        self.disconnecting,
                    );
                    if want_disconnect {
                        self.disconnecting = true;
                        self.status = "Déconnexion…".into();
                        self.bridge.disconnect();
                    }
                    self.panels
                        .show_tab(ui, &self.bridge, &self.connect.client_name);
                }
            }
        });

        if self.connect.discovering
            || self.connect.connecting
            || self.disconnecting
            || self.panels.live_running
            || self.panels.props_busy
            || self.panels.shoot_busy
            || self.panels.download_busy.is_some()
        {
            ctx.request_repaint();
        } else {
            // Idle: still poll workers a few times per second.
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.process.shutdown();
        self.bridge.stop_liveview(false);
        self.bridge.disconnect();
        self.bridge.shutdown();
    }
}

fn apply_props(panels: &mut ControlPanels, props: &CameraProps) {
    if let Some(v) = &props.iso {
        panels.iso = v.clone();
    }
    if let Some(v) = &props.aperture {
        panels.aperture = v.clone();
    }
    if let Some(v) = &props.shutter {
        panels.shutter = v.clone();
    }
}

fn apply_identity(panels: &mut ControlPanels, info: IdentityInfo) {
    panels.identity_name_edit = info.client_name.clone();
    panels.identity = Some(info);
}

/// Launch the egui desktop UI (blocks until the window closes).
pub fn run(backend: BackendKind, client_name: String) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 740.0])
            .with_min_inner_size([800.0, 560.0])
            .with_title("dubDSLR"),
        ..Default::default()
    };

    eframe::run_native(
        "dubDSLR",
        options,
        Box::new(move |cc| Ok(Box::new(DubDslrApp::new(cc, backend, client_name)))),
    )
    .map_err(|e| anyhow::anyhow!("eframe: {e}"))
    .context("lancement UI")?;

    Ok(())
}
