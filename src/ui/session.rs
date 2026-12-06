use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use dubdslr::camera::{Camera, CameraProps, CaptureResult, PropKind};
use dubdslr::discovery::{self, DiscoveredCamera};
use dubdslr::identity::{self, Identity};
use dubdslr::manager::{open_camera, BackendKind};
use tokio::sync::Mutex;

/// Messages from background tokio tasks into the egui thread.
pub enum UiMsg {
    DiscoverDone(Result<Vec<DiscoveredCamera>, String>),
    Connected {
        camera: Arc<Mutex<Box<dyn Camera>>>,
        backend: String,
        target: String,
    },
    ConnectFailed(String),
    Disconnected,
    DisconnectFailed(String),
    Props(Result<CameraProps, String>),
    PropSet(Result<(), String>),
    Captured(Result<CaptureResult, String>),
    LiveStarted(Result<(), String>),
    LiveStopped(Result<(), String>),
    LiveFrame(Vec<u8>),
    LiveError(String),
    IdentityLoaded(Result<IdentityInfo, String>),
    IdentitySaved(Result<IdentityInfo, String>),
    Status(String),
}

#[derive(Debug, Clone)]
pub struct IdentityInfo {
    pub path: String,
    pub guid_hex: String,
    pub client_name: String,
}

#[derive(Clone)]
pub struct JobBridge {
    pub tx: mpsc::Sender<UiMsg>,
    pub rt: tokio::runtime::Handle,
}

impl JobBridge {
    pub fn discover(&self, ctx: &egui::Context, seconds: u64) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = discovery::discover(std::time::Duration::from_secs(seconds))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(UiMsg::DiscoverDone(result));
            ctx.request_repaint();
        });
    }

    pub fn connect(
        &self,
        ctx: &egui::Context,
        host: String,
        backend: BackendKind,
        client_name: String,
    ) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let _ = tx.send(UiMsg::Status(format!("Connexion à {host}…")));
            ctx.request_repaint();

            let identity = match identity::load_or_create(&client_name) {
                Ok(id) => id,
                Err(e) => {
                    let _ = tx.send(UiMsg::ConnectFailed(e.to_string()));
                    ctx.request_repaint();
                    return;
                }
            };

            match open_camera(&host, backend, identity).await {
                Ok(camera) => {
                    let (backend_name, target) = {
                        let guard = camera.lock().await;
                        (guard.backend_name().to_string(), guard.target().to_string())
                    };
                    let _ = tx.send(UiMsg::Connected {
                        camera,
                        backend: backend_name,
                        target,
                    });
                }
                Err(e) => {
                    let _ = tx.send(UiMsg::ConnectFailed(e.to_string()));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn disconnect(&self, ctx: &egui::Context, camera: Arc<Mutex<Box<dyn Camera>>>) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let mut guard = camera.lock().await;
            let _ = guard.stop_liveview().await;
            match guard.disconnect().await {
                Ok(()) => {
                    let _ = tx.send(UiMsg::Disconnected);
                }
                Err(e) => {
                    let _ = tx.send(UiMsg::DisconnectFailed(e.to_string()));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn refresh_props(&self, ctx: &egui::Context, camera: Arc<Mutex<Box<dyn Camera>>>) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = {
                let mut guard = camera.lock().await;
                guard.get_props().await.map_err(|e| e.to_string())
            };
            let _ = tx.send(UiMsg::Props(result));
            ctx.request_repaint();
        });
    }

    pub fn set_prop(
        &self,
        ctx: &egui::Context,
        camera: Arc<Mutex<Box<dyn Camera>>>,
        kind: PropKind,
        value: String,
    ) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = {
                let mut guard = camera.lock().await;
                guard
                    .set_prop(kind, &value)
                    .await
                    .map_err(|e| e.to_string())
            };
            let ok = result.is_ok();
            let _ = tx.send(UiMsg::PropSet(result));
            if ok {
                let props = {
                    let mut guard = camera.lock().await;
                    guard.get_props().await.map_err(|e| e.to_string())
                };
                let _ = tx.send(UiMsg::Props(props));
            }
            ctx.request_repaint();
        });
    }

    pub fn capture(&self, ctx: &egui::Context, camera: Arc<Mutex<Box<dyn Camera>>>) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let _ = tx.send(UiMsg::Status("Capture en cours…".into()));
            ctx.request_repaint();
            let result = {
                let mut guard = camera.lock().await;
                guard.capture().await.map_err(|e| e.to_string())
            };
            let _ = tx.send(UiMsg::Captured(result));
            ctx.request_repaint();
        });
    }

    pub fn start_liveview(
        &self,
        ctx: &egui::Context,
        camera: Arc<Mutex<Box<dyn Camera>>>,
        running: Arc<AtomicBool>,
        keep_evf: Arc<AtomicBool>,
        interval_ms: u64,
    ) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        running.store(true, Ordering::SeqCst);
        self.rt.spawn(async move {
            {
                let mut guard = camera.lock().await;
                if let Err(e) = guard.start_liveview().await {
                    running.store(false, Ordering::SeqCst);
                    let _ = tx.send(UiMsg::LiveStarted(Err(e.to_string())));
                    ctx.request_repaint();
                    return;
                }
            }
            let _ = tx.send(UiMsg::LiveStarted(Ok(())));
            ctx.request_repaint();

            while running.load(Ordering::SeqCst) {
                let frame = {
                    let mut guard = camera.lock().await;
                    guard.next_frame().await
                };
                match frame {
                    Ok(jpeg) => {
                        let _ = tx.send(UiMsg::LiveFrame(jpeg));
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        let soft = msg.contains("not ready")
                            || msg.contains("frame skipped")
                            || msg.contains("CanonNotReady")
                            || msg.contains("0xa102")
                            || msg.contains("0xA102");
                        let fatal = msg.contains("early eof")
                            || msg.contains("10053")
                            || msg.contains("10054")
                            || msg.contains("coupée")
                            || msg.contains("abandonnée")
                            || msg.contains("not connected")
                            || msg.contains("NotConnected");
                        if !soft {
                            let _ = tx.send(UiMsg::LiveError(msg));
                            ctx.request_repaint();
                        }
                        if fatal {
                            running.store(false, Ordering::SeqCst);
                            break;
                        }
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(interval_ms.max(50))).await;
            }

            let keep = keep_evf.swap(false, Ordering::SeqCst);
            if keep {
                tracing::info!("live view poller paused — EVF left on for capture");
                let _ = tx.send(UiMsg::Status(
                    "Live view en pause (EVF actif pour la capture)…".into(),
                ));
            } else {
                let stop = {
                    let mut guard = camera.lock().await;
                    guard.stop_liveview().await.map_err(|e| e.to_string())
                };
                let _ = tx.send(UiMsg::LiveStopped(stop));
            }
            ctx.request_repaint();
        });
    }

    pub fn stop_liveview_flag(&self, running: &Arc<AtomicBool>) {
        running.store(false, Ordering::SeqCst);
    }

    pub fn load_identity(&self, ctx: &egui::Context, default_name: String) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn_blocking(move || {
            let result = (|| {
                let id = identity::load_or_create(&default_name)?;
                let path = identity::identity_path()?;
                Ok::<_, dubdslr::Error>(IdentityInfo {
                    path: path.display().to_string(),
                    guid_hex: id.guid_hex,
                    client_name: id.client_name,
                })
            })()
            .map_err(|e| e.to_string());
            let _ = tx.send(UiMsg::IdentityLoaded(result));
            ctx.request_repaint();
        });
    }

    pub fn regenerate_identity(&self, ctx: &egui::Context, client_name: String) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn_blocking(move || {
            let result = (|| {
                let id = Identity::new_random(&client_name);
                identity::save(&id)?;
                let path = identity::identity_path()?;
                Ok::<_, dubdslr::Error>(IdentityInfo {
                    path: path.display().to_string(),
                    guid_hex: id.guid_hex,
                    client_name: id.client_name,
                })
            })()
            .map_err(|e| e.to_string());
            let _ = tx.send(UiMsg::IdentitySaved(result));
            ctx.request_repaint();
        });
    }

    pub fn save_identity_name(&self, ctx: &egui::Context, guid_hex: String, client_name: String) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn_blocking(move || {
            let result = (|| {
                let id = Identity {
                    guid_hex: guid_hex.clone(),
                    client_name: client_name.clone(),
                };
                identity::save(&id)?;
                let path = identity::identity_path()?;
                Ok::<_, dubdslr::Error>(IdentityInfo {
                    path: path.display().to_string(),
                    guid_hex,
                    client_name,
                })
            })()
            .map_err(|e| e.to_string());
            let _ = tx.send(UiMsg::IdentitySaved(result));
            ctx.request_repaint();
        });
    }
}

pub fn backend_label(kind: BackendKind) -> &'static str {
    match kind {
        BackendKind::Auto => "Auto",
        BackendKind::Ptpip => "PTP/IP",
        BackendKind::Ccapi => "CCAPI",
    }
}
