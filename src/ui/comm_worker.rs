//! Communications thread: owns the tokio runtime + camera PTP/IP / CCAPI session.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver as StdReceiver, Sender as StdSender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use dubdslr::camera::Camera;
use dubdslr::discovery;
use dubdslr::identity;
use dubdslr::manager::open_camera;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use super::messages::{CommCmd, ProcessJob, UiMsg};
use super::session::IdentityInfo;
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
                let live_running = Arc::new(AtomicBool::new(false));
                let mut live_task: Option<JoinHandle<()>> = None;

                while let Some(cmd) = cmd_rx.recv().await {
                    match cmd {
                        CommCmd::Shutdown => {
                            live_running.store(false, Ordering::SeqCst);
                            if let Some(t) = live_task.take() {
                                t.abort();
                            }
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
                            let _ = ui_tx
                                .send(UiMsg::Status(format!("Connexion à {host}…")));
                            // Disk I/O on blocking pool; TCP stays async. UI thread is unaffected.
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
                            live_running.store(false, Ordering::SeqCst);
                            if let Some(t) = live_task.take() {
                                t.abort();
                            }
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
                                tokio::spawn(async move {
                                    let result = {
                                        let mut g = cam.lock().await;
                                        g.get_props().await.map_err(|e| e.to_string())
                                    };
                                    let _ = ui.send(UiMsg::Props(result));
                                });
                            }
                        }
                        CommCmd::SetProp { kind, value } => {
                            if let Some(cam) = &camera {
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                tokio::spawn(async move {
                                    let result = {
                                        let mut g = cam.lock().await;
                                        g.set_prop(kind, &value)
                                            .await
                                            .map_err(|e| e.to_string())
                                    };
                                    let ok = result.is_ok();
                                    let _ = ui.send(UiMsg::PropSet(result));
                                    if ok {
                                        let props = {
                                            let mut g = cam.lock().await;
                                            g.get_props().await.map_err(|e| e.to_string())
                                        };
                                        let _ = ui.send(UiMsg::Props(props));
                                    }
                                });
                            }
                        }
                        CommCmd::Capture => {
                            if let Some(cam) = &camera {
                                // Pause live poller but keep EVF on for 6D reliability.
                                live_running.store(false, Ordering::SeqCst);
                                if let Some(t) = live_task.take() {
                                    t.abort();
                                }
                                let _ = ui_tx.send(UiMsg::LivePaused);
                                let _ = ui_tx.send(UiMsg::Status(
                                    "Capture… (RAW ~20 Mo ≈ 30–90 s en Wi-Fi)".into(),
                                ));
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                let jobs = capture_job_tx.clone();
                                tokio::spawn(async move {
                                    // Small yield so aborted live task releases the mutex.
                                    tokio::time::sleep(Duration::from_millis(50)).await;
                                    let result = {
                                        let mut g = cam.lock().await;
                                        g.capture().await.map_err(|e| e.to_string())
                                    };
                                    match result {
                                        Ok(shot) => {
                                            let _ = ui.send(UiMsg::Status(format!(
                                                "Traitement vignette — {} ({} Ko)…",
                                                shot.suggested_name,
                                                shot.data.len() / 1024
                                            )));
                                            let _ = jobs.send(ProcessJob::CaptureDone {
                                                data: shot.data,
                                                suggested_name: shot.suggested_name,
                                                preview_jpeg: shot.preview_jpeg,
                                            });
                                        }
                                        Err(e) => {
                                            let _ = ui.send(UiMsg::CaptureFailed(e));
                                        }
                                    }
                                });
                            }
                        }
                        CommCmd::StartLive { interval_ms } => {
                            if let Some(cam) = &camera {
                                live_running.store(false, Ordering::SeqCst);
                                if let Some(t) = live_task.take() {
                                    t.abort();
                                }
                                live_running.store(true, Ordering::SeqCst);
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                let live_in = live_jpeg_in.clone();
                                let running = live_running.clone();
                                let handle = tokio::spawn(async move {
                                    {
                                        let mut g = cam.lock().await;
                                        if let Err(e) = g.start_liveview().await {
                                            running.store(false, Ordering::SeqCst);
                                            let _ = ui
                                                .send(UiMsg::LiveStarted(Err(e.to_string())));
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
                                                // Latest-wins slot: never queue behind the decoder.
                                                live_in.push(jpeg);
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
                                                    || msg.contains("not connected");
                                                if !soft {
                                                    let _ = ui.send(UiMsg::LiveError(msg));
                                                }
                                                if fatal {
                                                    running.store(false, Ordering::SeqCst);
                                                    break;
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
                            live_running.store(false, Ordering::SeqCst);
                            if let Some(t) = live_task.take() {
                                t.abort();
                            }
                            if keep_evf {
                                let _ = ui_tx.send(UiMsg::LivePaused);
                                let _ = ui_tx.send(UiMsg::Status(
                                    "Live view en pause (EVF actif pour la capture)…".into(),
                                ));
                            } else if let Some(cam) = &camera {
                                let cam = cam.clone();
                                let ui = ui_tx.clone();
                                tokio::spawn(async move {
                                    let stop = {
                                        let mut g = cam.lock().await;
                                        g.stop_liveview().await.map_err(|e| e.to_string())
                                    };
                                    let _ = ui.send(UiMsg::LiveStopped(stop));
                                });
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

/// Helper so callers can build the command channel pair easily.
pub fn command_channel() -> (
    mpsc::UnboundedSender<CommCmd>,
    mpsc::UnboundedReceiver<CommCmd>,
) {
    mpsc::unbounded_channel()
}

pub type CommTx = mpsc::UnboundedSender<CommCmd>;

/// Drain unused std Receiver type export for documentation clarity.
#[allow(dead_code)]
type _StdRx = StdReceiver<()>;
