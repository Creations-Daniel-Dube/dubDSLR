mod connect;
mod liveview;
mod panels;
mod session;
mod theme;

use std::sync::mpsc;
use std::sync::Arc;

use anyhow::{Context, Result};
use dubdslr::camera::CameraProps;
use dubdslr::manager::BackendKind;
use eframe::egui;
use tokio::sync::Mutex;

use connect::ConnectScreen;
use panels::ControlPanels;
use session::{IdentityInfo, JobBridge, UiMsg};
use theme::MUTED;

enum Screen {
    Connect,
    Control {
        camera: Arc<Mutex<Box<dyn dubdslr::camera::Camera>>>,
        backend: String,
        target: String,
    },
}

pub struct DubDslrApp {
    bridge: JobBridge,
    rx: mpsc::Receiver<UiMsg>,
    screen: Screen,
    connect: ConnectScreen,
    panels: ControlPanels,
    status: String,
    error: Option<String>,
    disconnecting: bool,
}

impl DubDslrApp {
    fn new(cc: &eframe::CreationContext<'_>, backend: BackendKind, client_name: String) -> Self {
        theme::apply(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);

        let (tx, rx) = mpsc::channel();
        let bridge = JobBridge {
            tx,
            rt: tokio::runtime::Handle::current(),
        };

        // Auto-start discovery on first paint.
        bridge.discover(&cc.egui_ctx, 3);

        Self {
            bridge,
            rx,
            screen: Screen::Connect,
            connect: {
                let mut c = ConnectScreen::new(backend, client_name);
                c.discovering = true;
                c
            },
            panels: ControlPanels::new(),
            status: "Recherche des caméras…".into(),
            error: None,
            disconnecting: false,
        }
    }

    fn poll_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                UiMsg::DiscoverDone(result) => {
                    self.connect.discovering = false;
                    match result {
                        Ok(cams) => {
                            let n = cams.len();
                            self.connect.cameras = cams;
                            if n == 0 {
                                self.status =
                                    "Aucune caméra trouvée via SSDP.".into();
                            } else {
                                self.status = format!("{n} caméra(s) trouvée(s).");
                                self.error = None;
                            }
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.status = "Échec de la découverte.".into();
                        }
                    }
                }
                UiMsg::Connected {
                    camera,
                    backend,
                    target,
                } => {
                    self.connect.connecting = false;
                    self.error = None;
                    self.status = format!("Connecté — {backend} @ {target}");
                    self.panels.identity_name_edit = self.connect.client_name.clone();
                    self.screen = Screen::Control {
                        camera: camera.clone(),
                        backend,
                        target,
                    };
                    // Prefetch exposure props
                    self.panels.props_busy = true;
                    self.bridge.refresh_props(ctx, camera);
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
                            self.status = "Exposition mise à jour.".into();
                            self.error = None;
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.status = "Lecture des propriétés échouée.".into();
                        }
                    }
                }
                UiMsg::PropSet(result) => {
                    self.panels.props_busy = false;
                    match result {
                        Ok(()) => {
                            self.status = "Propriété appliquée.".into();
                            self.error = None;
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.status = "Échec d’écriture.".into();
                        }
                    }
                }
                UiMsg::Captured(result) => {
                    self.panels.shoot_busy = false;
                    match result {
                        Ok(shot) => {
                            self.error = None;
                            let kb = shot.data.len() / 1024;
                            let rawish = !shot.data.starts_with(&[0xFF, 0xD8]);
                            match dubdslr::jpeg_vignette(&shot.data) {
                                Some(jpeg) => {
                                    match self.panels.capture_view.update_from_jpeg(
                                        ctx,
                                        "capture",
                                        &jpeg,
                                    ) {
                                        Ok(()) => {
                                            self.status = if rawish {
                                                format!(
                                                    "Capture OK — {} ({kb} Ko RAW, vignette JPEG {} Ko)",
                                                    shot.suggested_name,
                                                    jpeg.len() / 1024
                                                )
                                            } else {
                                                format!(
                                                    "Capture OK — {} ({kb} Ko)",
                                                    shot.suggested_name
                                                )
                                            };
                                        }
                                        Err(e) => {
                                            self.error = Some(e);
                                            self.status = format!(
                                                "Fichier reçu — {} ({kb} Ko), vignette illisible",
                                                shot.suggested_name
                                            );
                                        }
                                    }
                                }
                                None => {
                                    self.panels.capture_view.clear();
                                    self.status = format!(
                                        "Capture OK — {} ({kb} Ko, aucune vignette JPEG trouvée — Enregistrer)",
                                        shot.suggested_name
                                    );
                                }
                            }
                            self.panels.last_capture =
                                Some((shot.suggested_name, shot.data));
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.status = "Capture échouée.".into();
                        }
                    }
                }
                UiMsg::LiveStarted(result) => match result {
                    Ok(()) => {
                        self.status = "Live view démarré.".into();
                        self.error = None;
                    }
                    Err(e) => {
                        self.panels.live_running.store(false, std::sync::atomic::Ordering::SeqCst);
                        self.error = Some(e);
                        self.status = "Impossible de démarrer le live view.".into();
                    }
                },
                UiMsg::LiveStopped(result) => {
                    if let Err(e) = result {
                        self.error = Some(e);
                    }
                    self.status = "Live view arrêté.".into();
                }
                UiMsg::LiveFrame(jpeg) => {
                    match self.panels.live_view.update_from_jpeg(ctx, "liveview", &jpeg) {
                        Ok(()) => {
                            // A good frame clears transient EVF "not ready" banners.
                            self.error = None;
                        }
                        Err(e) => {
                            self.error = Some(e);
                        }
                    }
                }
                UiMsg::LiveError(e) => {
                    // Soft live-view skips (Canon 0xA102 NotReady) stay out of the red bar.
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
                    self.connect.show(ui, &self.bridge, ctx);
                }
                Screen::Control {
                    camera,
                    backend,
                    target,
                } => {
                    let camera = camera.clone();
                    let backend = backend.clone();
                    let target = target.clone();
                    let want_disconnect = self.panels.show_chrome(
                        ui,
                        &self.bridge,
                        ctx,
                        &camera,
                        &backend,
                        &target,
                        self.disconnecting,
                    );
                    if want_disconnect {
                        self.disconnecting = true;
                        self.status = "Déconnexion…".into();
                        self.bridge.disconnect(ctx, camera.clone());
                    }
                    self.panels.show_tab(
                        ui,
                        &self.bridge,
                        ctx,
                        &camera,
                        self.connect.backend,
                        &self.connect.client_name,
                    );
                }
            }
        });

        // Keep painting while live view or background jobs run.
        if self.connect.discovering
            || self.connect.connecting
            || self.disconnecting
            || self.panels.live_running.load(std::sync::atomic::Ordering::SeqCst)
            || self.panels.props_busy
            || self.panels.shoot_busy
        {
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.bridge
            .stop_liveview_flag(&self.panels.live_running);
        if let Screen::Control { camera, .. } = &self.screen {
            let cam = camera.clone();
            let handle = self.bridge.rt.clone();
            let _ = std::thread::spawn(move || {
                handle.block_on(async move {
                    let mut guard = cam.lock().await;
                    let _ = guard.stop_liveview().await;
                    let _ = guard.disconnect().await;
                });
            })
            .join();
        }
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
    .context("lancement UI")
}
