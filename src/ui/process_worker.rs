//! Process pool: parallel JPEG/CR2 decode, never on the UI or PTP threads.
//!
//! Live video uses a "latest wins" slot — lagged frames are dropped so the UI
//! always shows the freshest image at full multi-thread speed.

use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::messages::{ProcessJob, RgbaFrame, UiMsg};
use super::slots::{LatestSlot, SharedLatest};

pub struct ProcessHub {
    pub live_jpeg_in: SharedLatest<Vec<u8>>,
    pub live_rgba_out: SharedLatest<RgbaFrame>,
    pub job_tx: Sender<ProcessJob>,
    _handles: Vec<thread::JoinHandle<()>>,
}

impl ProcessHub {
    pub fn spawn(ui_tx: Sender<UiMsg>) -> Self {
        let live_jpeg_in: SharedLatest<Vec<u8>> = Arc::new(LatestSlot::new());
        let live_rgba_out: SharedLatest<RgbaFrame> = Arc::new(LatestSlot::new());
        let (job_tx, job_rx) = std::sync::mpsc::channel::<ProcessJob>();

        let parallelism = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8))
            .unwrap_or(4);

        let mut handles = Vec::new();

        {
            let jin = live_jpeg_in.clone();
            let jout = live_rgba_out.clone();
            let h = thread::Builder::new()
                .name("dubdslr-live-dec".into())
                .spawn(move || {
                    tracing::info!("live decode worker started");
                    while !jin.is_closed() {
                        if let Some(jpeg) = jin.wait_take(Duration::from_millis(50)) {
                            let jpeg = jin.take().unwrap_or(jpeg);
                            match decode_rgba(&jpeg) {
                                Ok(frame) => jout.push(frame),
                                Err(e) => tracing::debug!(error = %e, "live JPEG decode skipped"),
                            }
                        }
                    }
                    tracing::info!("live decode worker stopped");
                })
                .expect("spawn live decode worker");
            handles.push(h);
        }

        let capture_workers = parallelism.saturating_sub(1).max(2);
        let job_rx = Arc::new(std::sync::Mutex::new(job_rx));
        for i in 0..capture_workers {
            let rx = job_rx.clone();
            let ui = ui_tx.clone();
            let h = thread::Builder::new()
                .name(format!("dubdslr-proc-{i}"))
                .spawn(move || {
                    tracing::info!(worker = i, "capture process worker started");
                    loop {
                        let job = {
                            let guard = rx.lock().unwrap();
                            guard.recv()
                        };
                        let Ok(job) = job else { break };
                        handle_job(job, &ui);
                    }
                    tracing::info!(worker = i, "capture process worker stopped");
                })
                .expect("spawn capture process worker");
            handles.push(h);
        }

        tracing::info!(live_decoders = 1, capture_workers, "process hub ready");

        Self {
            live_jpeg_in,
            live_rgba_out,
            job_tx,
            _handles: handles,
        }
    }

    pub fn take_live_rgba(&self) -> Option<RgbaFrame> {
        self.live_rgba_out.take()
    }

    pub fn shutdown(&self) {
        self.live_jpeg_in.close();
        self.live_rgba_out.close();
    }
}

fn handle_job(job: ProcessJob, ui_tx: &Sender<UiMsg>) {
    match job {
        ProcessJob::CapturePreview {
            preview_jpeg,
            suggested_name,
            pending,
        } => {
            let (preview, error) = match decode_rgba(&preview_jpeg) {
                Ok(frame) => (Some(frame), None),
                Err(e) => (
                    None,
                    Some(format!("Aperçu illisible ({e}).")),
                ),
            };
            let _ = ui_tx.send(UiMsg::Captured {
                name: suggested_name,
                preview_jpeg,
                preview,
                pending,
                error,
            });
        }
        ProcessJob::DownloadedFile {
            data,
            suggested_name,
        } => {
            let jpeg = dubdslr::jpeg_vignette(&data);
            let (preview, error) = match jpeg {
                Some(j) => match decode_rgba(&j) {
                    Ok(frame) => (Some(frame), None),
                    Err(e) => (None, Some(format!("Vignette illisible ({e})."))),
                },
                None => (None, None),
            };
            let _ = ui_tx.send(UiMsg::Downloaded {
                name: suggested_name,
                data,
                preview,
                error,
            });
        }
    }
}

fn decode_rgba(jpeg: &[u8]) -> Result<RgbaFrame, String> {
    let img = image::load_from_memory(jpeg).map_err(|e| format!("décodage JPEG: {e}"))?;
    let rgba = img.to_rgba8();
    let width = rgba.width() as usize;
    let height = rgba.height() as usize;
    let pixels: Arc<[u8]> = Arc::from(rgba.into_raw().into_boxed_slice());
    Ok(RgbaFrame {
        width,
        height,
        pixels,
        source_bytes: jpeg.len(),
    })
}
