//! High-level PTP/IP camera backend (EOS 6D / R fallback).

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use tokio::time::sleep;

use super::opcodes::*;
use super::session::PtpIpSession;
use super::values::{
    format_aperture, format_iso, format_shutter, parse_aperture, parse_iso, parse_shutter,
};
use crate::camera::props::{
    CameraProps, CaptureResult, DownloadedObject, ObjectKind, PendingObject, PropKind,
};
use crate::camera::Camera;
use crate::error::{Error, Result};
use crate::identity::Identity;

pub struct PtpIpBackend {
    host: String,
    identity: Identity,
    session: Option<PtpIpSession>,
    props: HashMap<u32, u32>,
    liveview: bool,
    /// RequestTransfer handles not yet downloaded / dismissed.
    open_transfers: Vec<PendingObject>,
    download_progress: Option<std::sync::mpsc::Sender<usize>>,
}

impl PtpIpBackend {
    pub fn new(host: impl Into<String>, identity: Identity) -> Self {
        Self {
            host: host.into(),
            identity,
            session: None,
            props: HashMap::new(),
            liveview: false,
            open_transfers: Vec::new(),
            download_progress: None,
        }
    }

    fn session(&mut self) -> Result<&mut PtpIpSession> {
        self.session.as_mut().ok_or(Error::NotConnected)
    }

    async fn poll_events(&mut self) -> Result<Vec<EosEvent>> {
        // Canon GetEvent (0x9116) must use Data Phase = No Data (1), then still
        // returns Start_Data + End_Data. Using DATA_PHASE_GET closes the TCP
        // session on bodies like the 6D ("early eof").
        let data = {
            let session = self.session()?;
            session
                .transaction(
                    EOS_OC_GET_EVENT,
                    super::framing::DATA_PHASE_NO,
                    &[],
                    None,
                )
                .await?
                .1
        };
        let events = parse_eos_events(&data);
        for ev in &events {
            if let EosEvent::PropChanged { code, value } = *ev {
                self.props.insert(code, value);
            }
        }
        Ok(events)
    }

    async fn set_device_prop(&mut self, prop: u32, value: u32) -> Result<()> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&12u32.to_le_bytes());
        payload.extend_from_slice(&prop.to_le_bytes());
        payload.extend_from_slice(&value.to_le_bytes());
        self.session()?
            .send_data(EOS_OC_SET_DEVICE_PROP_VALUE, &[], &payload)
            .await?;
        self.props.insert(prop, value);
        Ok(())
    }

    async fn refresh_props(&mut self) -> Result<()> {
        // First GetEvent dumps the full property state; keep polling briefly.
        for i in 0..5 {
            match self.poll_events().await {
                Ok(_) => {}
                Err(e) if i == 0 => return Err(e),
                Err(e) => {
                    tracing::warn!(error = %e, attempt = i, "GetEvent poll failed");
                    break;
                }
            }
            sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    fn prop_code(kind: PropKind) -> u32 {
        match kind {
            PropKind::Iso => EOS_DPC_ISO,
            PropKind::Aperture => EOS_DPC_APERTURE,
            PropKind::Shutter => EOS_DPC_SHUTTER,
        }
    }

    fn format_prop(kind: PropKind, code: u32) -> String {
        match kind {
            PropKind::Iso => format_iso(code),
            PropKind::Aperture => format_aperture(code),
            PropKind::Shutter => format_shutter(code),
        }
    }

    fn parse_prop(kind: PropKind, value: &str) -> Result<u32> {
        match kind {
            PropKind::Iso => parse_iso(value),
            PropKind::Aperture => parse_aperture(value),
            PropKind::Shutter => parse_shutter(value),
        }
    }

    fn drop_session(&mut self) {
        self.session = None;
        self.liveview = false;
        self.open_transfers.clear();
    }

    fn is_fatal_transport(err: &Error) -> bool {
        let msg = err.to_string().to_ascii_lowercase();
        msg.contains("early eof")
            || msg.contains("10053")
            || msg.contains("10054")
            || msg.contains("coupée")
            || msg.contains("coupee")
            || msg.contains("abandonnée")
            || msg.contains("abandonnee")
            || msg.contains("connexion tcp")
            || msg.contains("broken pipe")
            || msg.contains("connection reset")
            || msg.contains("forcibly closed")
            || matches!(err, Error::NotConnected)
    }

    async fn wait_capture_objects(
        &mut self,
        attempts: usize,
    ) -> Result<Vec<(u32, Option<u16>)>> {
        let mut candidates: Vec<(u32, Option<u16>)> = Vec::new();
        let mut found_at: Option<usize> = None;
        for i in 0..attempts {
            match self.poll_events().await {
                Ok(events) => {
                    for ev in &events {
                        if let EosEvent::ObjectAdded { handle, format } = *ev {
                            tracing::info!(
                                handle,
                                format = format.map(|f| format!("0x{f:04x}")),
                                attempt = i,
                                "object ready for transfer"
                            );
                            if !candidates.iter().any(|(h, _)| *h == handle) {
                                candidates.push((handle, format));
                            }
                            if found_at.is_none() {
                                found_at = Some(i);
                            }
                        }
                        if let EosEvent::Other { code } = *ev {
                            tracing::debug!(
                                attempt = i,
                                code = format!("0x{code:04x}"),
                                "EOS event while waiting for object"
                            );
                        }
                    }
                }
                Err(e) if Self::is_fatal_transport(&e) => {
                    tracing::error!(error = %e, "session died while waiting for object");
                    self.drop_session();
                    return Err(e);
                }
                Err(e) => tracing::warn!(error = %e, attempt = i, "GetEvent during capture wait"),
            }
            // After first object, briefly linger for a JPEG sibling (RAW+JPEG).
            if let Some(start) = found_at {
                let has_jpeg = candidates
                    .iter()
                    .any(|(_, f)| ObjectKind::from_ptp_format(*f) == ObjectKind::Jpeg);
                let waited = i.saturating_sub(start);
                if has_jpeg && waited >= 3 {
                    break;
                }
                // RAW-only bodies: don't wait long — vignette peek is enough.
                if waited >= 5 {
                    break;
                }
            }
            sleep(Duration::from_millis(80)).await;
        }
        if candidates.is_empty() {
            return Err(Error::PtpIp(
                "timed out waiting for ObjectAdded/RequestTransfer after capture".into(),
            ));
        }
        Ok(candidates)
    }

    async fn transfer_complete_soft(&mut self, handle: u32) -> Result<bool> {
        match self
            .session()?
            .no_data(EOS_OC_TRANSFER_COMPLETE, &[handle])
            .await
        {
            Ok(_) => Ok(true),
            Err(e) if Self::is_fatal_transport(&e) => {
                tracing::warn!(error = %e, handle, "TransferComplete killed the session");
                self.drop_session();
                Ok(false)
            }
            Err(e) => {
                tracing::debug!(error = %e, handle, "TransferComplete ignored");
                Ok(true)
            }
        }
    }

    async fn dismiss_open_transfers(&mut self) -> Result<()> {
        let pending: Vec<u32> = self.open_transfers.iter().map(|p| p.handle).collect();
        self.open_transfers.clear();
        for handle in pending {
            if self.session.is_none() {
                break;
            }
            let _ = self.transfer_complete_soft(handle).await?;
        }
        Ok(())
    }

    fn object_label(handle: u32, format: Option<u16>) -> String {
        format!(
            "IMG_{handle:08X}.{}",
            ObjectKind::extension_for_format(format)
        )
    }

    /// PTP format codes are unreliable on some bodies (EOS R CR3 → 0xB103).
    /// Prefer file-magic when the first bytes are available.
    async fn object_label_sniffed(&mut self, handle: u32, format: Option<u16>) -> String {
        let ext = match format {
            Some(0x3801) | Some(0x3804) => "JPG",
            Some(0xB108) | Some(0xB10A) => "CR3",
            // 0xB103 and unknown: sniff — EOS R often mislabels CR3 as CR2.
            _ => match self.get_partial(handle, 0, 64).await {
                Ok(head) => crate::preview::sniff_extension(&head)
                    .unwrap_or_else(|| ObjectKind::extension_for_format(format)),
                Err(_) => ObjectKind::extension_for_format(format),
            },
        };
        format!("IMG_{handle:08X}.{ext}")
    }

    async fn get_thumb_jpeg(&mut self, handle: u32) -> Result<Option<Vec<u8>>> {
        for opcode in [PTP_OC_GET_THUMB, EOS_OC_GET_THUMB_EX] {
            match self
                .session()?
                .transaction(opcode, super::framing::DATA_PHASE_NO, &[handle], None)
                .await
            {
                Ok((_, blob)) if blob.len() >= 40 * 1024 && blob.starts_with(&[0xFF, 0xD8]) => {
                    tracing::info!(handle, opcode = format!("0x{opcode:04x}"), bytes = blob.len(), "thumb OK");
                    return Ok(Some(blob));
                }
                Ok((_, blob)) if !blob.is_empty() => {
                    if let Some(j) = crate::preview::jpeg_vignette(&blob) {
                        if j.len() >= 40 * 1024 {
                            return Ok(Some(j));
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(error = %e, opcode = format!("0x{opcode:04x}"), "GetThumb skipped"),
            }
        }
        Ok(None)
    }

    /// Progressive peek — stop when a usable (≥40 Ko) JPEG / CR3 PRVW is found.
    async fn peek_preview(&mut self, handle: u32, format: Option<u16>) -> Result<Option<Vec<u8>>> {
        // Prefer camera thumbnail when available (fast, good quality).
        if let Ok(Some(thumb)) = self.get_thumb_jpeg(handle).await {
            return Ok(Some(thumb));
        }

        let mut data = Vec::new();
        // EOS R CR3: PRVW JPEG ≈255 Ko starts ~94 Ko in → need ≥360 Ko in the first read.
        // First chunk 256 Ko was too short and left only the 12 Ko EXIF thumb.
        let _ = format;
        let chunks: &[u32] = &[512 * 1024, 512 * 1024, 1024 * 1024, 1024 * 1024];
        for &want in chunks {
            let chunk = self.get_partial(handle, data.len() as u32, want).await?;
            if chunk.is_empty() {
                break;
            }
            let n = chunk.len();
            data.extend_from_slice(&chunk);
            if let Some(jpeg) = crate::preview::jpeg_vignette(&data) {
                if jpeg.len() >= 40 * 1024 {
                    tracing::info!(
                        handle,
                        peeked = data.len(),
                        jpeg = jpeg.len(),
                        "vignette found"
                    );
                    return Ok(Some(jpeg));
                }
                tracing::debug!(
                    handle,
                    peeked = data.len(),
                    jpeg = jpeg.len(),
                    "vignette still too small — peek more"
                );
            }
            if (n as u32) < want {
                break;
            }
            // Cap peek so we don't pull a whole CR3 for preview.
            if data.len() >= 4 * 1024 * 1024 {
                break;
            }
        }
        // Last resort: accept whatever we have (may be the tiny EXIF thumb).
        Ok(crate::preview::jpeg_vignette(&data).or_else(|| {
            // Force fallback scan even after Incomplete PRVW miss at EOF of peek.
            crate::preview::jpeg_vignette_allow_small(&data)
        }))
    }

    async fn set_device_prop_retry(&mut self, prop: u32, value: u32, tries: usize) -> Result<()> {
        let mut last = None;
        for i in 0..tries {
            match self.set_device_prop(prop, value).await {
                Ok(()) => return Ok(()),
                Err(Error::PtpResponse { code: 0x2019, .. }) => {
                    tracing::debug!(attempt = i, prop = format!("0x{prop:x}"), "DeviceBusy set_prop");
                    let _ = self.poll_events().await;
                    sleep(Duration::from_millis(200 + i as u64 * 100)).await;
                    last = Some(Error::PtpResponse {
                        code: 0x2019,
                        message: "DeviceBusy".into(),
                    });
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| Error::PtpIp("set_device_prop_retry failed".into())))
    }

    async fn no_data_retry(&mut self, opcode: u16, params: &[u32], tries: usize) -> Result<()> {
        let mut last = None;
        for i in 0..tries {
            match self.session()?.no_data(opcode, params).await {
                Ok(_) => return Ok(()),
                Err(Error::PtpResponse { code: 0x2019, .. })
                | Err(Error::PtpResponse { code: 0xA102, .. }) => {
                    tracing::debug!(
                        attempt = i,
                        opcode = format!("0x{opcode:04x}"),
                        "busy/not-ready"
                    );
                    let _ = self.poll_events().await;
                    sleep(Duration::from_millis(250 + i as u64 * 100)).await;
                    last = Some(Error::PtpIp(format!("opcode 0x{opcode:04x} busy")));
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| Error::PtpIp("no_data_retry failed".into())))
    }

    async fn settle_after_liveview(&mut self) -> Result<()> {
        // Mirror-down on a 6D can take >1s; keep draining events until props succeed.
        sleep(Duration::from_millis(800)).await;
        for i in 0..15 {
            let _ = self.poll_events().await;
            let _ = self
                .session()?
                .no_data(EOS_OC_KEEP_DEVICE_ON, &[])
                .await;
            // Probe readiness with a harmless capture-dest read via set of current/host.
            match self
                .set_device_prop_retry(EOS_DPC_CAPTURE_DEST, CAPTURE_DEST_HOST, 1)
                .await
            {
                Ok(()) => {
                    tracing::info!(attempt = i, "camera ready after live view");
                    return Ok(());
                }
                Err(_) => sleep(Duration::from_millis(200)).await,
            }
        }
        tracing::warn!("camera still busy after live view settle — continuing anyway");
        Ok(())
    }

    async fn get_partial(&mut self, handle: u32, offset: u32, max_size: u32) -> Result<Vec<u8>> {
        self.session()?
            .transaction(
                EOS_OC_GET_PARTIAL_OBJECT,
                super::framing::DATA_PHASE_NO,
                &[handle, offset, max_size],
                None,
            )
            .await
            .map(|(_, d)| d)
    }

    /// Chunked download (Wi-Fi friendly) + early JPEG vignette from the first megabytes.
    async fn download_object(&mut self, handle: u32) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
        // Keep chunks ≤1 MiB — larger GetPartialObject bursts make Canon Wi-Fi drop TCP.
        const CHUNK: u32 = 256 * 1024;

        let mut data = Vec::new();
        let mut offset: u32 = 0;
        let mut preview = None;
        let mut last_err = None;
        let mut chunks_since_keepalive = 0u32;

        loop {
            match self.get_partial(handle, offset, CHUNK).await {
                Ok(chunk) if chunk.is_empty() => break,
                Ok(chunk) => {
                    let n = chunk.len() as u32;
                    data.extend_from_slice(&chunk);
                    offset = offset.saturating_add(n);
                    tracing::info!(
                        handle,
                        offset,
                        chunk = n,
                        total = data.len(),
                        "download progress"
                    );
                    if let Some(tx) = &self.download_progress {
                        let _ = tx.send(data.len());
                    }
                    if preview.is_none() && data.len() >= 512 * 1024 {
                        preview = crate::preview::jpeg_vignette(&data);
                        if preview.is_some() {
                            tracing::info!(
                                bytes = preview.as_ref().map(|p| p.len()),
                                "vignette JPEG extracted during download"
                            );
                        }
                    }
                    // Short read ⇒ end of object.
                    if n < CHUNK {
                        break;
                    }
                    // Safety cap (60 MiB) — avoids infinite loops on weird firmware.
                    if data.len() > 60 * 1024 * 1024 {
                        break;
                    }
                    chunks_since_keepalive += 1;
                    if chunks_since_keepalive >= 8 {
                        chunks_since_keepalive = 0;
                        let _ = self.session()?.no_data(EOS_OC_KEEP_DEVICE_ON, &[]).await;
                    }
                    // Tiny yield — reduces 6D Wi-Fi stack overload on long RAW pulls.
                    sleep(Duration::from_millis(3)).await;
                }
                Err(e) => {
                    last_err = Some(e);
                    break;
                }
            }
        }

        if !data.is_empty() {
            if preview.is_none() {
                preview = crate::preview::jpeg_vignette(&data);
            }
            tracing::info!(handle, bytes = data.len(), "object downloaded (chunked)");
            return Ok((data, preview));
        }

        // Fallback: single-shot GetObject / EOS GetObject
        let attempts: &[(u16, Vec<u32>)] = &[
            (PTP_OC_GET_OBJECT, vec![handle]),
            (EOS_OC_GET_OBJECT, vec![handle]),
            (
                EOS_OC_GET_PARTIAL_OBJECT,
                vec![handle, 0, 0xFFFF_FFFF],
            ),
        ];
        for (opcode, params) in attempts {
            match self
                .session()?
                .transaction(*opcode, super::framing::DATA_PHASE_NO, params, None)
                .await
            {
                Ok((_, blob)) if !blob.is_empty() => {
                    let preview = crate::preview::jpeg_vignette(&blob);
                    tracing::info!(
                        opcode = format!("0x{opcode:04x}"),
                        bytes = blob.len(),
                        handle,
                        "object downloaded"
                    );
                    return Ok((blob, preview));
                }
                Ok(_) => {}
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| Error::PtpIp("download failed".into())))
    }

    fn extract_jpeg(data: &[u8]) -> Result<Vec<u8>> {
        // Live view payload is segmented: [len:u32][type:u32][payload…]
        // On 6D, JPEG may be type 1 (still), 9 (movie), or 11.
        const JPEG_TYPES: &[u32] = &[0x1, 0x9, 0xB];
        let mut i = 0;
        while i + 8 <= data.len() {
            let seg_len = u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
            let seg_id = u32::from_le_bytes(data[i + 4..i + 8].try_into().unwrap());
            if seg_len < 8 || i + seg_len > data.len() {
                break;
            }
            if JPEG_TYPES.contains(&seg_id) {
                let jpeg = &data[i + 8..i + seg_len];
                if jpeg.starts_with(&[0xFF, 0xD8]) {
                    return Ok(jpeg.to_vec());
                }
                // Some firmware put a tiny header before SOI inside the segment.
                if let Some(start) = find_jpeg_start(jpeg) {
                    if let Some(end) = find_jpeg_end(&jpeg[start..]) {
                        return Ok(jpeg[start..start + end].to_vec());
                    }
                }
            }
            i += seg_len;
        }
        // Fallback: raw JPEG anywhere in the buffer
        if let Some(start) = find_jpeg_start(data) {
            if let Some(end) = find_jpeg_end(&data[start..]) {
                return Ok(data[start..start + end].to_vec());
            }
        }
        Err(Error::PtpIp(format!(
            "live view payload ({} bytes) did not contain a JPEG frame",
            data.len()
        )))
    }

    async fn capture_inner(&mut self) -> Result<CaptureResult> {
        // Free previous undeclared transfers so the body accepts a new shot.
        let _ = self.dismiss_open_transfers().await;

        let _ = self.session()?.no_data(EOS_OC_KEEP_DEVICE_ON, &[]).await;

        // 6D + EVF: BOTH almost always returns DeviceBusy and burns ~5s of retries.
        // HOST is fast and still delivers RequestTransfer for the preview/RAW queue.
        if self.liveview {
            self.set_device_prop_retry(EOS_DPC_CAPTURE_DEST, CAPTURE_DEST_HOST, 3)
                .await?;
        } else if let Err(e) = self
            .set_device_prop_retry(EOS_DPC_CAPTURE_DEST, CAPTURE_DEST_BOTH, 2)
            .await
        {
            tracing::warn!(error = %e, "capture dest BOTH failed; trying HOST");
            self.set_device_prop_retry(EOS_DPC_CAPTURE_DEST, CAPTURE_DEST_HOST, 3)
                .await?;
        }
        let _ = self.poll_events().await;

        let _ = self
            .no_data_retry(EOS_OC_REMOTE_RELEASE_ON, &[1, 0], 3)
            .await;
        sleep(Duration::from_millis(120)).await;
        if let Err(e) = self
            .no_data_retry(EOS_OC_REMOTE_RELEASE_ON, &[2, 0], 3)
            .await
        {
            tracing::warn!(error = %e, "full press with AF failed; trying without AF");
            self.no_data_retry(EOS_OC_REMOTE_RELEASE_ON, &[2, 1], 3)
                .await?;
        }
        sleep(Duration::from_millis(200)).await;
        let _ = self
            .no_data_retry(EOS_OC_REMOTE_RELEASE_OFF, &[2], 2)
            .await;
        let _ = self
            .no_data_retry(EOS_OC_REMOTE_RELEASE_OFF, &[1], 2)
            .await;

        let objects = match self.wait_capture_objects(80).await {
            Ok(o) => o,
            Err(wait_err) if Self::is_fatal_transport(&wait_err) => return Err(wait_err),
            Err(wait_err) => {
                tracing::warn!(error = %wait_err, "no transfer event; trying EOS Capture opcode");
                match self.no_data_retry(EOS_OC_CAPTURE, &[], 5).await {
                    Ok(()) => {}
                    Err(e) if Self::is_fatal_transport(&e) => return Err(e),
                    Err(e) => {
                        return Err(Error::PtpIp(format!(
                            "capture failed ({wait_err}); fallback also failed ({e})"
                        )));
                    }
                }
                self.wait_capture_objects(60).await.map_err(|e| {
                    if Self::is_fatal_transport(&e) {
                        e
                    } else {
                        Error::PtpIp(format!(
                            "capture failed ({wait_err}); fallback also failed ({e})"
                        ))
                    }
                })?
            }
        };

        let mut session_alive = true;
        let mut preview_jpeg: Option<Vec<u8>> = None;
        let mut suggested_name = String::from("capture.JPG");
        let mut pending: Vec<PendingObject> = Vec::new();

        // 1) Pull JPEG fully (small) for instant UI preview.
        if let Some(&(handle, format)) = objects.iter().find(|(_, f)| {
            ObjectKind::from_ptp_format(*f) == ObjectKind::Jpeg
        }) {
            tracing::info!(handle, "downloading JPEG preview only");
            match self.download_object(handle).await {
                Ok((data, embedded)) => {
                    preview_jpeg = if data.starts_with(&[0xFF, 0xD8]) {
                        Some(data)
                    } else {
                        embedded
                    };
                    suggested_name = Self::object_label(handle, format);
                }
                Err(e) if Self::is_fatal_transport(&e) => return Err(e),
                Err(e) => tracing::warn!(error = %e, "JPEG download failed"),
            }
            if !self.transfer_complete_soft(handle).await? {
                session_alive = false;
            }
        }

        // 2) Queue RAW (and other) for later — do NOT full-download now.
        for &(handle, format) in &objects {
            let kind = ObjectKind::from_ptp_format(format);
            if kind == ObjectKind::Jpeg {
                continue;
            }
            if preview_jpeg.is_none() && session_alive {
                tracing::info!(handle, "peeking RAW for embedded JPEG vignette");
                match self.peek_preview(handle, format).await {
                    Ok(Some(jpeg)) => {
                        preview_jpeg = Some(jpeg);
                        suggested_name =
                            format!("IMG_{handle:08X}_preview.JPG");
                    }
                    Ok(None) => {}
                    Err(e) if Self::is_fatal_transport(&e) => {
                        self.drop_session();
                        session_alive = false;
                    }
                    Err(e) => tracing::warn!(error = %e, "RAW peek failed"),
                }
            }
            let name = if session_alive {
                self.object_label_sniffed(handle, format).await
            } else {
                Self::object_label(handle, format)
            };
            let kind = match name.rsplit_once('.') {
                Some((_, "CR3")) | Some((_, "CR2")) => ObjectKind::Raw,
                Some((_, "JPG")) => ObjectKind::Jpeg,
                _ => kind,
            };
            let obj = PendingObject {
                handle,
                format,
                kind,
                name,
                size_hint: None,
            };
            tracing::info!(
                handle,
                kind = obj.kind.label(),
                name = %obj.name,
                "queued for on-demand download"
            );
            pending.push(obj.clone());
            self.open_transfers.push(obj);
        }

        let preview_jpeg = preview_jpeg.ok_or_else(|| {
            Error::PtpIp(
                "capture OK but no JPEG preview (mettez la caméra en RAW+JPEG ou JPEG)"
                    .into(),
            )
        })?;

        if session_alive {
            match self.session()?.no_data(EOS_OC_KEEP_DEVICE_ON, &[]).await {
                Ok(_) => {
                    // Keep EVF flag so a following StartLive just resumes polling.
                }
                Err(e) if Self::is_fatal_transport(&e) => {
                    self.drop_session();
                    session_alive = false;
                }
                Err(_) => {}
            }
        }

        Ok(CaptureResult {
            preview_jpeg,
            suggested_name,
            pending,
            session_alive,
        })
    }
}

#[async_trait]
impl Camera for PtpIpBackend {
    async fn connect(&mut self) -> Result<()> {
        if self.session.is_some() {
            return Ok(());
        }
        let session = PtpIpSession::connect(&self.host, &self.identity).await?;
        self.session = Some(session);
        // Prop sync is useful but must not abort an otherwise good session.
        if let Err(e) = self.refresh_props().await {
            tracing::warn!(
                error = %e,
                "session open but initial GetEvent/prop sync failed — continuing"
            );
        } else {
            tracing::info!(
                iso = ?self.props.get(&EOS_DPC_ISO).map(|v| format_iso(*v)),
                aperture = ?self.props.get(&EOS_DPC_APERTURE).map(|v| format_aperture(*v)),
                shutter = ?self.props.get(&EOS_DPC_SHUTTER).map(|v| format_shutter(*v)),
                "initial EOS properties loaded"
            );
        }
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<()> {
        if self.liveview {
            let _ = self.stop_liveview().await;
        }
        if let Some(session) = self.session.take() {
            session.close().await?;
        }
        Ok(())
    }

    async fn get_props(&mut self) -> Result<CameraProps> {
        if let Err(e) = self.refresh_props().await {
            if Self::is_fatal_transport(&e) {
                tracing::error!(error = %e, "session dead during refresh_props");
                self.drop_session();
                return Err(e);
            }
            // Keep last-known values if a later poll fails transiently.
            tracing::warn!(error = %e, "refresh_props failed; returning cached values");
        }
        Ok(CameraProps {
            iso: self.props.get(&EOS_DPC_ISO).map(|v| format_iso(*v)),
            aperture: self
                .props
                .get(&EOS_DPC_APERTURE)
                .map(|v| format_aperture(*v)),
            shutter: self
                .props
                .get(&EOS_DPC_SHUTTER)
                .map(|v| format_shutter(*v)),
        })
    }

    async fn set_prop(&mut self, prop: PropKind, value: &str) -> Result<()> {
        let code = Self::prop_code(prop);
        let raw = Self::parse_prop(prop, value)?;
        self.set_device_prop(code, raw).await?;
        // Confirm via event poll
        let _ = self.poll_events().await;
        tracing::info!(%prop, value, raw = format!("0x{raw:x}"), "property set");
        let _ = Self::format_prop(prop, raw);
        Ok(())
    }

    async fn capture(&mut self) -> Result<CaptureResult> {
        // 6D Wi-Fi: shooting *while* EVF is up is the reliable path.
        // Leaving LV and shooting immediately hits DeviceBusy / no ObjectAdded.
        if self.liveview {
            tracing::info!("capturing while live view is active");
        } else {
            tracing::info!("enabling EVF for capture (6D Wi-Fi reliability)");
            match self.start_liveview().await {
                Ok(()) => sleep(Duration::from_millis(400)).await,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "could not re-enable EVF — settling then shooting anyway"
                    );
                    self.settle_after_liveview().await?;
                }
            }
        }

        let capture_result = self.capture_inner().await;
        if let Err(ref e) = capture_result {
            if Self::is_fatal_transport(e) {
                self.drop_session();
            } else if self.session.is_some() {
                let _ = self
                    .session()?
                    .no_data(EOS_OC_REMOTE_RELEASE_OFF, &[2])
                    .await;
                let _ = self
                    .session()?
                    .no_data(EOS_OC_REMOTE_RELEASE_OFF, &[1])
                    .await;
                let _ = self.poll_events().await;
            }
        }
        capture_result
    }

    async fn download_pending(&mut self, handle: u32) -> Result<DownloadedObject> {
        let meta = self
            .open_transfers
            .iter()
            .find(|p| p.handle == handle)
            .cloned()
            .ok_or_else(|| Error::PtpIp(format!("no pending transfer for handle {handle}")))?;

        tracing::info!(
            handle,
            name = %meta.name,
            kind = meta.kind.label(),
            "on-demand download starting"
        );
        let (data, _) = self.download_object(handle).await?;
        self.open_transfers.retain(|p| p.handle != handle);

        // PTP ObjectFormat is often wrong / missing over Wi-Fi (EOS R CR3 reported as CR2).
        // Sniff magic so the Save dialog offers IMG_….CR3.
        let suggested_name = crate::preview::correct_filename(&meta.name, &data);
        if suggested_name != meta.name {
            tracing::info!(
                from = %meta.name,
                to = %suggested_name,
                "corrected extension from file magic"
            );
        }

        // Skip TransferComplete after a full Wi-Fi RAW pull — on the 6D it frequently
        // tears down TCP right after the last byte. The object is already fully fetched.
        let mut session_alive = true;
        if self.session.is_some() {
            match self.session()?.no_data(EOS_OC_KEEP_DEVICE_ON, &[]).await {
                Ok(_) => {
                    tracing::info!(handle, "download done — session still alive");
                }
                Err(e) if Self::is_fatal_transport(&e) => {
                    tracing::warn!(
                        error = %e,
                        "session died at end of download — data is complete, will reconnect"
                    );
                    self.drop_session();
                    session_alive = false;
                }
                Err(e) => tracing::debug!(error = %e, "post-download keepalive soft fail"),
            }
        } else {
            session_alive = false;
        }

        Ok(DownloadedObject {
            data,
            suggested_name,
            session_alive,
        })
    }

    async fn dismiss_pending(&mut self, handle: u32) -> Result<()> {
        if !self.open_transfers.iter().any(|p| p.handle == handle) {
            return Ok(());
        }
        let _ = self.transfer_complete_soft(handle).await?;
        self.open_transfers.retain(|p| p.handle != handle);
        tracing::info!(handle, "pending transfer dismissed");
        Ok(())
    }

    async fn start_liveview(&mut self) -> Result<()> {
        // Mirrorless (R / R5…): enable EvfMode first; harmless if unsupported.
        match self.set_device_prop_retry(EOS_DPC_EVF_MODE, 1, 3).await {
            Ok(()) => tracing::info!("EvfMode=on"),
            Err(e) => tracing::debug!(error = %e, "EvfMode set skipped"),
        }
        let _ = self.poll_events().await;

        // Critical for EOS R over PTP/IP: PC-only (2) often returns 0xa102 forever.
        // TFT+PC (3) is what gphoto2 confirmed working on R / R5 Wi-Fi.
        // 6D also accepts BOTH for live view.
        if let Err(e) = self
            .set_device_prop_retry(EOS_DPC_LIVE_VIEW, LV_OUTPUT_BOTH, 5)
            .await
        {
            tracing::warn!(error = %e, "EVF TFT+PC failed; trying PC-only");
            self.set_device_prop_retry(EOS_DPC_LIVE_VIEW, LV_OUTPUT_HOST, 5)
                .await?;
        } else {
            tracing::info!("EVF output = TFT+PC (required on many R bodies over Wi-Fi)");
        }
        let _ = self.poll_events().await;
        sleep(Duration::from_millis(300)).await;

        // InitiateViewfinder: optional; 6D Wi-Fi often returns 0x2005.
        match self
            .session()?
            .no_data(EOS_OC_INITIATE_VIEWFINDER, &[])
            .await
        {
            Ok(_) => tracing::info!("InitiateViewfinder OK"),
            Err(Error::PtpResponse { code: 0x2005, .. }) => {
                tracing::info!(
                    "InitiateViewfinder not supported on this link — using EVF property only"
                );
            }
            Err(e) => tracing::warn!(error = %e, "InitiateViewfinder failed (continuing)"),
        }
        sleep(Duration::from_millis(500)).await;
        let _ = self.poll_events().await;
        let _ = self.session()?.no_data(EOS_OC_KEEP_DEVICE_ON, &[]).await;
        self.liveview = true;
        tracing::info!("live view started");
        Ok(())
    }

    async fn stop_liveview(&mut self) -> Result<()> {
        if let Ok(session) = self.session() {
            match session.no_data(EOS_OC_TERMINATE_VIEWFINDER, &[]).await {
                Ok(_) => {}
                Err(Error::PtpResponse { code: 0x2005, .. }) => {}
                Err(e) => tracing::debug!(error = %e, "TerminateViewfinder ignored"),
            }
        }
        let _ = self.set_device_prop(EOS_DPC_LIVE_VIEW, LV_OUTPUT_NONE).await;
        self.liveview = false;
        tracing::info!("live view stopped");
        Ok(())
    }

    async fn next_frame(&mut self) -> Result<Vec<u8>> {
        if !self.liveview {
            self.start_liveview().await?;
        }
        // Same Canon quirk as GetEvent: Data Phase must be No Data (1).
        // Never fall back to DATA_PHASE_GET — it aborts the TCP session on the 6D.
        // R bodies over Wi-Fi often need ~1s per frame; allow more settle attempts.
        for attempt in 0..12 {
            let data = self
                .session()?
                .transaction(
                    EOS_OC_GET_VIEWFINDER_DATA,
                    super::framing::DATA_PHASE_NO,
                    &[0x0020_0000, 0, 0],
                    None,
                )
                .await
                .map(|(_, d)| d);

            match data {
                Ok(d) if !d.is_empty() => match Self::extract_jpeg(&d) {
                    Ok(jpeg) => return Ok(jpeg),
                    Err(e) => {
                        tracing::debug!(
                            attempt,
                            bytes = d.len(),
                            error = %e,
                            "live view payload without JPEG yet"
                        );
                    }
                },
                Ok(_) => {
                    tracing::trace!(attempt, "GetViewFinderData empty payload");
                }
                Err(Error::PtpResponse { code: 0x2019, .. })
                | Err(Error::PtpResponse { code: 0xA102, .. }) => {
                    // DeviceBusy / CanonNotReady — common until EVF output is correct.
                    if attempt == 0 || attempt == 5 {
                        tracing::debug!(attempt, "live view frame not ready (0x2019/0xa102)");
                    }
                }
                Err(e) => return Err(e),
            }
            sleep(Duration::from_millis(100)).await;
        }
        // Soft signal for the UI loop: do not treat as a red-banner failure.
        Err(Error::PtpIp("live view: frame skipped (camera not ready)".into()))
    }

    async fn keepalive(&mut self) -> Result<()> {
        if self.session.is_none() {
            return Err(Error::NotConnected);
        }
        // KeepDeviceOn + light GetEvent — stops 6D Wi-Fi auto-sleep while idle.
        match self.session()?.no_data(EOS_OC_KEEP_DEVICE_ON, &[]).await {
            Ok(_) => {}
            Err(e) if Self::is_fatal_transport(&e) => {
                self.drop_session();
                return Err(e);
            }
            Err(e) => {
                tracing::debug!(error = %e, "KeepDeviceOn soft fail");
            }
        }
        match self.poll_events().await {
            Ok(_) => Ok(()),
            Err(e) if Self::is_fatal_transport(&e) => {
                self.drop_session();
                Err(e)
            }
            Err(e) => {
                tracing::debug!(error = %e, "keepalive GetEvent soft fail");
                Ok(())
            }
        }
    }

    fn set_download_progress(&mut self, sink: Option<std::sync::mpsc::Sender<usize>>) {
        self.download_progress = sink;
    }

    fn backend_name(&self) -> &'static str {
        "ptpip"
    }

    fn target(&self) -> &str {
        &self.host
    }
}

#[derive(Debug, Clone)]
enum EosEvent {
    ObjectAdded { handle: u32, format: Option<u16> },
    PropChanged { code: u32, value: u32 },
    Other { code: u32 },
}

fn parse_eos_events(data: &[u8]) -> Vec<EosEvent> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 <= data.len() {
        let seg_len = u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        if seg_len < 8 || i + seg_len > data.len() {
            break;
        }
        let ev_type = u32::from_le_bytes(data[i + 4..i + 8].try_into().unwrap());
        if seg_len == 8 && ev_type == 0 {
            break;
        }
        match ev_type {
            EOS_EVENT_OBJECT_ADDED
            | EOS_EVENT_OBJECT_ADDED_64
            | EOS_EVENT_REQUEST_TRANSFER
            | EOS_EVENT_REQUEST_TRANSFER_DT
            | EOS_EVENT_REQUEST_TRANSFER_64
                if seg_len >= 12 =>
            {
                // Handle at +8; ObjectFormat (u16) at +0x10 for ObjectAddedEx.
                let handle = u32::from_le_bytes(data[i + 8..i + 12].try_into().unwrap());
                let format = if seg_len >= 0x12 {
                    Some(u16::from_le_bytes(data[i + 0x10..i + 0x12].try_into().unwrap()))
                } else {
                    None
                };
                if handle != 0 {
                    out.push(EosEvent::ObjectAdded { handle, format });
                }
            }
            EOS_EVENT_PROP_CHANGED if seg_len >= 16 => {
                let code = u32::from_le_bytes(data[i + 8..i + 12].try_into().unwrap());
                let value = u32::from_le_bytes(data[i + 12..i + 16].try_into().unwrap());
                out.push(EosEvent::PropChanged { code, value });
            }
            0 => break,
            code => out.push(EosEvent::Other { code }),
        }
        i += seg_len;
    }
    out
}

fn find_jpeg_start(data: &[u8]) -> Option<usize> {
    data.windows(2).position(|w| w == [0xFF, 0xD8])
}

fn find_jpeg_end(data: &[u8]) -> Option<usize> {
    data.windows(2)
        .position(|w| w == [0xFF, 0xD9])
        .map(|p| p + 2)
}
