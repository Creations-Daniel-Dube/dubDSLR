//! Communications thread: owns the tokio runtime + camera PTP/IP / CCAPI session.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver as StdReceiver, Sender as StdSender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use dubdslr::camera::Camera;
use dubdslr::discovery;
use dubdslr::identity;
use dubdslr::manager::{open_camera, BackendKind};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

#[derive(Clone)]
struct LastConn {
    host: String,
    backend: BackendKind,
    name: String,
}

use super::messages::{CommCmd, ProcessJob, UiMsg};
use super::session::IdentityInfo;
use super::session_health::is_session_dead;
use super::slots::SharedLatest;

pub fn spawn(
    mut cmd_rx: mpsc::UnboundedReceiver<CommCmd>,
    ui_tx: StdSender<UiMsg>,
    live_jpeg_in: SharedLatest<Vec<u8>>,
    capture_job_tx: StdSender<ProcessJob>,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("dubdslr-comm".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("dubdslr-comm-rt")
                .worker_threads(4)
                .build()
                .expect("tokio runtime for comm worker");

            rt.block_on(async move {
                tracing::info!("comm worker started");
                let mut camera: Option<Arc<Mutex<Box<dyn Camera>>>> = None;
                let mut last_conn: Option<LastConn> = None;
                let live_running = Arc::new(AtomicBool::new(false));
                let session_dead = Arc::new(AtomicBool::new(false));
                let mut live_task: Option<JoinHandle<()>> = None;

                while let Some(cmd) = cmd_rx.recv().await {
                    // Live poller may have reported a dead TCP link — drop the handle.
                    if session_dead.swap(false, Ordering::SeqCst) {
                        pause_live_poller(&live_running, &mut live_task).await;
                        camera = None;
                    }
                    match cmd {
                        CommCmd::Shutdown => {
                            pause_live_poller(&live_running, &mut live_task).await;
                            if let Some(cam) = camera.take() {
                                let mut g = cam.lock().await;
                                let _ = g.stop_liveview().await;
                                let _ = g.disconnect().await;
                            }
                            break;
                        }
                        CommCmd::Discover { seconds } => {
                            let ui = ui_tx.clone();
                            tokio::spawn(async move {
                                let result =
                                    discovery::discover(Duration::from_secs(seconds))
                                        .await
                                        .map_err(|e| e.to_string());
                                let _ = ui.send(UiMsg::DiscoverDone(result));
                            });
                        }
                        CommCmd::Connect {
                            host,
                            backend,
                            name,
                        } => {
                            pause_live_poller(&live_running, &mut live_task).await;
                            if let Some(old) = camera.take() {
                                let mut g = old.lock().await;
                                let _ = g.stop_liveview().await;
                                let _ = g.disconnect().await;
                            }
                            session_dead.store(false, Ordering::SeqCst);
                            let _ = ui_tx
                                .send(UiMsg::Status(format!("Connexion à {host}…")));
                            let id = match tokio::task::spawn_blocking({
                                let name = name.clone();
                                move || identity::load_or_create(&name)
                            })
                            .await
                            {
                                Ok(Ok(id)) => id,
                                Ok(Err(e)) => {
                                    let _ = ui_tx.send(UiMsg::ConnectFailed(e.to_string()));
                                    continue;
                                }
                                Err(e) => {
                                    let _ = ui_tx.send(UiMsg::ConnectFailed(e.to_string()));
                                    continue;
                                }
                            };
                            match open_camera(&host, backend, id).await {
                                Ok(cam) => {
                                    let (backend_name, target) = {
                                        let g = cam.lock().await;
                                        (g.backend_name().to_string(), g.target().to_string())
                                    };
                                    last_conn = Some(LastConn {
                                        host: host.clone(),
                                        backend,
                                        name: name.clone(),
                                    });
                                    camera = Some(cam);
                                    let _ = ui_tx.send(UiMsg::Connected {
                                        backend: backend_name,
                                        target,
                                    });
                                }
                                Err(e) => {
                                    let _ = ui_tx.send(UiMsg::ConnectFailed(e.to_string()));
                                }
                            }
                        }
                        CommCmd::Disconnect => {
                            pause_live_poller(&live_running, &mut live_task).await;
                            if let Some(cam) = camera.take() {
                                let mut g = cam.lock().await;
                                let _ = g.stop_liveview().await;
                                match g.disconnect().await {
                                    Ok(()) => {
                                        let _ = ui_tx.send(UiMsg::Disconnected);
                                    }
                                    Err(e) => {
                                        let _ =
                                            ui_tx.send(UiMsg::DisconnectFailed(e.to_string()));
                                    }
                                }
                            } else {
                                let _ = ui_tx.send(UiMsg::Disconnected);
                            }
                        }
                        CommCmd::RefreshProps => {
                            if let Some(cam) = &camera {
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                // Result checked on main loop via message — also drop session if dead.
                                let result = {
                                    let mut g = cam.lock().await;
                                    g.get_props().await.map_err(|e| e.to_string())
                                };
                                if let Err(ref e) = result {
                                    if is_session_dead(e) {
                                        camera = None;
                                        live_running.store(false, Ordering::SeqCst);
                                        let _ = ui.send(UiMsg::SessionLost(e.clone()));
                                        continue;
                                    }
                                }
                                let _ = ui.send(UiMsg::Props(result));
                            }
                        }
                        CommCmd::SetProp { kind, value } => {
                            if let Some(cam) = &camera {
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                let result = {
                                    let mut g = cam.lock().await;
                                    g.set_prop(kind, &value)
                                        .await
                                        .map_err(|e| e.to_string())
                                };
                                if let Err(ref e) = result {
                                    if is_session_dead(e) {
                                        camera = None;
                                        live_running.store(false, Ordering::SeqCst);
                                        let _ = ui.send(UiMsg::SessionLost(e.clone()));
                                        continue;
                                    }
                                }
                                let ok = result.is_ok();
                                let _ = ui.send(UiMsg::PropSet(result));
                                if ok {
                                    let props = {
                                        let mut g = cam.lock().await;
                                        g.get_props().await.map_err(|e| e.to_string())
                                    };
                                    if let Err(ref e) = props {
                                        if is_session_dead(e) {
                                            camera = None;
                                            live_running.store(false, Ordering::SeqCst);
                                            let _ = ui.send(UiMsg::SessionLost(e.clone()));
                                            continue;
                                        }
                                    }
                                    let _ = ui.send(UiMsg::Props(props));
                                }
                            }
                        }
                        CommCmd::Capture => {
                            if camera.is_none() {
                                continue;
                            }
                            // CRITICAL: never abort mid-PTP — wait for the poller to release
                            // the mutex between frames. Aborting mid-transaction kills TCP.
                            pause_live_poller(&live_running, &mut live_task).await;
                            let _ = ui_tx.send(UiMsg::LivePaused);
                            let _ = ui_tx.send(UiMsg::Status(
                                "Capture… aperçu JPEG (RAW en attente)".into(),
                            ));
                            tracing::info!("live view poller paused — EVF left on for capture");

                            let cam = camera.as_ref().unwrap().clone();
                            let result = {
                                let mut g = cam.lock().await;
                                g.capture().await.map_err(|e| e.to_string())
                            };
                            match result {
                                Ok(shot) => {
                                    let need_reconnect = !shot.session_alive;
                                    let n_pending = shot.pending.len();
                                    let _ = ui_tx.send(UiMsg::Status(format!(
                                        "Aperçu {} ({} Ko){}…",
                                        shot.suggested_name,
                                        shot.preview_jpeg.len() / 1024,
                                        if n_pending > 0 {
                                            format!(" — {n_pending} fichier(s) à télécharger")
                                        } else {
                                            String::new()
                                        }
                                    )));
                                    let _ = capture_job_tx.send(ProcessJob::CapturePreview {
                                        preview_jpeg: shot.preview_jpeg,
                                        suggested_name: shot.suggested_name,
                                        pending: shot.pending,
                                    });
                                    if need_reconnect {
                                        // Pending RAW handles die with the session — drop them.
                                        camera = None;
                                        if let Some(conn) = last_conn.clone() {
                                            let _ = ui_tx.send(UiMsg::Status(
                                                "Aperçu OK — reconnexion Wi-Fi…".into(),
                                            ));
                                            match try_reconnect(&conn).await {
                                                Ok(cam) => {
                                                    camera = Some(cam);
                                                    let _ = ui_tx.send(UiMsg::Status(
                                                        "Reconnecté (fichiers RAW en attente perdus — re-déclencher ou carte SD)."
                                                            .into(),
                                                    ));
                                                }
                                                Err(e) => {
                                                    let _ = ui_tx.send(UiMsg::SessionLost(
                                                        format!(
                                                            "Aperçu OK, Wi-Fi coupé ({e}). Reconnectez."
                                                        ),
                                                    ));
                                                }
                                            }
                                        } else {
                                            let _ = ui_tx.send(UiMsg::SessionLost(
                                                "Aperçu OK, session Wi-Fi coupée. Reconnectez."
                                                    .into(),
                                            ));
                                        }
                                    }
                                }
                                Err(e) => {
                                    let dead = is_session_dead(&e);
                                    let _ = ui_tx.send(UiMsg::CaptureFailed(e.clone()));
                                    if dead {
                                        camera = None;
                                        if let Some(conn) = last_conn.clone() {
                                            match try_reconnect(&conn).await {
                                                Ok(cam) => {
                                                    camera = Some(cam);
                                                    let _ = ui_tx.send(UiMsg::Status(
                                                        "Reconnecté après erreur de capture.".into(),
                                                    ));
                                                }
                                                Err(re) => {
                                                    let _ = ui_tx.send(UiMsg::SessionLost(
                                                        format!("{e} (reconnexion: {re})"),
                                                    ));
                                                }
                                            }
                                        } else {
                                            let _ = ui_tx.send(UiMsg::SessionLost(e));
                                        }
                                    }
                                }
                            }
                        }
                        CommCmd::DownloadPending { handle } => {
                            if let Some(cam) = &camera {
                                pause_live_poller(&live_running, &mut live_task).await;
                                let _ = ui_tx.send(UiMsg::Status(
                                    "Téléchargement fichier complet (RAW peut prendre 30–90 s)…"
                                        .into(),
                                ));
                                let cam = cam.clone();
                                let result = {
                                    let mut g = cam.lock().await;
                                    g.download_pending(handle)
                                        .await
                                        .map_err(|e| e.to_string())
                                };
                                match result {
                                    Ok(file) => {
                                        let need_reconnect = !file.session_alive;
                                        let _ = capture_job_tx.send(ProcessJob::DownloadedFile {
                                            data: file.data,
                                            suggested_name: file.suggested_name,
                                        });
                                        if need_reconnect {
                                            camera = None;
                                            if let Some(conn) = last_conn.clone() {
                                                let _ = ui_tx.send(UiMsg::Status(
                                                    "Fichier OK — reconnexion…".into(),
                                                ));
                                                match try_reconnect(&conn).await {
                                                    Ok(cam) => {
                                                        camera = Some(cam);
                                                        let _ = ui_tx.send(UiMsg::Status(
                                                            "Reconnecté après téléchargement.".into(),
                                                        ));
                                                    }
                                                    Err(e) => {
                                                        let _ = ui_tx.send(UiMsg::SessionLost(
                                                            format!(
                                                                "Fichier OK, Wi-Fi coupé ({e}). Reconnectez."
                                                            ),
                                                        ));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let dead = is_session_dead(&e);
                                        let _ = ui_tx.send(UiMsg::DownloadFailed(e.clone()));
                                        if dead {
                                            camera = None;
                                            let _ = ui_tx.send(UiMsg::SessionLost(e));
                                        }
                                    }
                                }
                            }
                        }
                        CommCmd::DismissPending { handle } => {
                            if let Some(cam) = &camera {
                                let result = {
                                    let mut g = cam.lock().await;
                                    g.dismiss_pending(handle)
                                        .await
                                        .map_err(|e| e.to_string())
                                };
                                match result {
                                    Ok(()) => {
                                        let _ = ui_tx.send(UiMsg::PendingDismissed(handle));
                                        let _ = ui_tx.send(UiMsg::Status(
                                            "Fichier ignoré (reste sur la carte si BOTH)."
                                                .into(),
                                        ));
                                    }
                                    Err(e) => {
                                        let _ = ui_tx.send(UiMsg::DownloadFailed(e));
                                    }
                                }
                            }
                        }
                        CommCmd::StartLive { interval_ms } => {
                            if let Some(cam) = &camera {
                                pause_live_poller(&live_running, &mut live_task).await;
                                live_running.store(true, Ordering::SeqCst);
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                let live_in = live_jpeg_in.clone();
                                let running = live_running.clone();
                                let dead_flag = session_dead.clone();
                                let handle = tokio::spawn(async move {
                                    {
                                        let mut g = cam.lock().await;
                                        if let Err(e) = g.start_liveview().await {
                                            running.store(false, Ordering::SeqCst);
                                            let msg = e.to_string();
                                            if is_session_dead(&msg) {
                                                dead_flag.store(true, Ordering::SeqCst);
                                                let _ = ui.send(UiMsg::SessionLost(msg));
                                            } else {
                                                let _ = ui.send(UiMsg::LiveStarted(Err(msg)));
                                            }
                                            return;
                                        }
                                    }
                                    let _ = ui.send(UiMsg::LiveStarted(Ok(())));

                                    while running.load(Ordering::SeqCst) {
                                        let frame = {
                                            let mut g = cam.lock().await;
                                            g.next_frame().await
                                        };
                                        match frame {
                                            Ok(jpeg) => {
                                                live_in.push(jpeg);
                                            }
                                            Err(e) => {
                                                let msg = e.to_string();
                                                let soft = msg.contains("not ready")
                                                    || msg.contains("frame skipped")
                                                    || msg.contains("CanonNotReady")
                                                    || msg.contains("0xa102")
                                                    || msg.contains("0xA102");
                                                if is_session_dead(&msg) {
                                                    running.store(false, Ordering::SeqCst);
                                                    dead_flag.store(true, Ordering::SeqCst);
                                                    let _ = ui.send(UiMsg::SessionLost(msg));
                                                    break;
                                                }
                                                if !soft {
                                                    let _ = ui.send(UiMsg::LiveError(msg));
                                                }
                                            }
                                        }
                                        tokio::time::sleep(Duration::from_millis(
                                            interval_ms.max(50),
                                        ))
                                        .await;
                                    }
                                });
                                live_task = Some(handle);
                            }
                        }
                        CommCmd::StopLive { keep_evf } => {
                            pause_live_poller(&live_running, &mut live_task).await;
                            if keep_evf {
                                let _ = ui_tx.send(UiMsg::LivePaused);
                                let _ = ui_tx.send(UiMsg::Status(
                                    "Live view en pause (EVF actif pour la capture)…".into(),
                                ));
                            } else if let Some(cam) = &camera {
                                let stop = {
                                    let mut g = cam.lock().await;
                                    g.stop_liveview().await.map_err(|e| e.to_string())
                                };
                                if let Err(ref e) = stop {
                                    if is_session_dead(e) {
                                        camera = None;
                                        let _ = ui_tx.send(UiMsg::SessionLost(e.clone()));
                                        continue;
                                    }
                                }
                                let _ = ui_tx.send(UiMsg::LiveStopped(stop));
                            } else {
                                let _ = ui_tx.send(UiMsg::LiveStopped(Ok(())));
                            }
                        }
                        CommCmd::LoadIdentity { name } => {
                            let ui = ui_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result = (|| {
                                    let id = identity::load_or_create(&name)?;
                                    Ok(IdentityInfo {
                                        path: identity::identity_path()?
                                            .display()
                                            .to_string(),
                                        guid_hex: id.guid_hex,
                                        client_name: id.client_name,
                                    })
                                })()
                                .map_err(|e: dubdslr::Error| e.to_string());
                                let _ = ui.send(UiMsg::IdentityLoaded(result));
                            });
                        }
                        CommCmd::SaveIdentity { name } => {
                            let ui = ui_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result = (|| {
                                    let mut id = identity::load_or_create(&name)?;
                                    id.client_name = name;
                                    identity::save(&id)?;
                                    Ok(IdentityInfo {
                                        path: identity::identity_path()?
                                            .display()
                                            .to_string(),
                                        guid_hex: id.guid_hex,
                                        client_name: id.client_name,
                                    })
                                })()
                                .map_err(|e: dubdslr::Error| e.to_string());
                                let _ = ui.send(UiMsg::IdentitySaved(result));
                            });
                        }
                        CommCmd::RegenerateIdentity { name } => {
                            let ui = ui_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result = (|| {
                                    let id = identity::Identity::new_random(&name);
                                    identity::save(&id)?;
                                    Ok(IdentityInfo {
                                        path: identity::identity_path()?
                                            .display()
                                            .to_string(),
                                        guid_hex: id.guid_hex,
                                        client_name: id.client_name,
                                    })
                                })()
                                .map_err(|e: dubdslr::Error| e.to_string());
                                let _ = ui.send(UiMsg::IdentitySaved(result));
                            });
                        }
                    }
                }
                tracing::info!("comm worker stopped");
            });
        })
        .expect("spawn comm worker")
}

async fn try_reconnect(
    conn: &LastConn,
) -> Result<Arc<Mutex<Box<dyn Camera>>>, String> {
    // Brief pause — 6D Wi-Fi needs a moment after closing the previous TCP.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let id = tokio::task::spawn_blocking({
        let name = conn.name.clone();
        move || identity::load_or_create(&name)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    open_camera(&conn.host, conn.backend, id)
        .await
        .map_err(|e| e.to_string())
}

/// Stop the live poller without aborting mid-PTP transaction.
async fn pause_live_poller(live_running: &AtomicBool, live_task: &mut Option<JoinHandle<()>>) {
    live_running.store(false, Ordering::SeqCst);
    let Some(t) = live_task.take() else {
        return;
    };
    let mut waited_ms = 0u64;
    while !t.is_finished() && waited_ms < 3000 {
        tokio::time::sleep(Duration::from_millis(40)).await;
        waited_ms += 40;
    }
    if !t.is_finished() {
        tracing::warn!(
            waited_ms,
            "live poller stuck mid-PTP — aborting (session may need reconnect)"
        );
        t.abort();
    }
    let _ = t.await;
}

/// Helper so callers can build the command channel pair easily.
pub fn command_channel() -> (
    mpsc::UnboundedSender<CommCmd>,
    mpsc::UnboundedReceiver<CommCmd>,
) {
    mpsc::unbounded_channel()
}

pub type CommTx = mpsc::UnboundedSender<CommCmd>;

#[allow(dead_code)]
type _StdRx = StdReceiver<()>;
