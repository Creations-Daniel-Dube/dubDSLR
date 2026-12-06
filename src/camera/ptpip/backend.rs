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
use crate::camera::props::{CameraProps, CaptureResult, PropKind};
use crate::camera::Camera;
use crate::error::{Error, Result};
use crate::identity::Identity;

pub struct PtpIpBackend {
    host: String,
    identity: Identity,
    session: Option<PtpIpSession>,
    props: HashMap<u32, u32>,
    liveview: bool,
}

impl PtpIpBackend {
    pub fn new(host: impl Into<String>, identity: Identity) -> Self {
        Self {
            host: host.into(),
            identity,
            session: None,
            props: HashMap::new(),
            liveview: false,
        }
    }

    fn session(&mut self) -> Result<&mut PtpIpSession> {
        self.session.as_mut().ok_or(Error::NotConnected)
    }

    async fn poll_events(&mut self) -> Result<Vec<EosEvent>> {
        let data = {
            let session = self.session()?;
            // Canon often accepts NO data-phase hint and still returns a payload.
            match session.get_data(EOS_OC_GET_EVENT, &[]).await {
                Ok(d) => d,
                Err(_) => {
                    session
                        .transaction(
                            EOS_OC_GET_EVENT,
                            super::framing::DATA_PHASE_NO,
                            &[],
                            None,
                        )
                        .await?
                        .1
                }
            }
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
        for _ in 0..5 {
            let _ = self.poll_events().await?;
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

    async fn wait_object_added(&mut self, attempts: usize) -> Result<u32> {
        for _ in 0..attempts {
            let events = self.poll_events().await?;
            for ev in events {
                if let EosEvent::ObjectAdded { handle } = ev {
                    return Ok(handle);
                }
            }
            sleep(Duration::from_millis(100)).await;
        }
        Err(Error::PtpIp(
            "timed out waiting for ObjectAdded after capture".into(),
        ))
    }

    fn extract_jpeg(data: &[u8]) -> Result<Vec<u8>> {
        // Live view payload is segmented; image segment id = 0x1.
        let mut i = 0;
        while i + 8 <= data.len() {
            let seg_len = u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
            let seg_id = u32::from_le_bytes(data[i + 4..i + 8].try_into().unwrap());
            if seg_len < 8 || i + seg_len > data.len() {
                break;
            }
            if seg_id == 0x1 {
                let jpeg = &data[i + 8..i + seg_len];
                if jpeg.starts_with(&[0xFF, 0xD8]) {
                    return Ok(jpeg.to_vec());
                }
            }
            i += seg_len;
        }
        // Fallback: raw JPEG in buffer
        if let Some(start) = find_jpeg_start(data) {
            if let Some(end) = find_jpeg_end(&data[start..]) {
                return Ok(data[start..start + end].to_vec());
            }
        }
        Err(Error::PtpIp(
            "live view payload did not contain a JPEG frame".into(),
        ))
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
        self.refresh_props().await?;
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
        self.refresh_props().await?;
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
        // Prefer host+card so we can download immediately.
        let _ = self
            .set_device_prop(EOS_DPC_CAPTURE_DEST, CAPTURE_DEST_BOTH)
            .await;

        // Full press with AF (param1=2, param2=0)
        self.session()?
            .no_data(EOS_OC_REMOTE_RELEASE_ON, &[2, 0])
            .await?;
        sleep(Duration::from_millis(50)).await;
        let _ = self
            .session()?
            .no_data(EOS_OC_REMOTE_RELEASE_OFF, &[2])
            .await;

        let handle = match self.wait_object_added(50).await {
            Ok(h) => h,
            Err(_) => {
                // Fallback: single Capture opcode
                self.session()?.no_data(EOS_OC_CAPTURE, &[]).await?;
                self.wait_object_added(50).await?
            }
        };

        let data = match self.session()?.get_data(EOS_OC_GET_OBJECT, &[handle]).await {
            Ok(d) if !d.is_empty() => d,
            _ => {
                self.session()?
                    .get_data(PTP_OC_GET_OBJECT, &[handle])
                    .await?
            }
        };

        let _ = self
            .session()?
            .no_data(EOS_OC_TRANSFER_COMPLETE, &[handle])
            .await;

        let suggested_name = if data.starts_with(&[0xFF, 0xD8]) {
            format!("IMG_{handle:08X}.JPG")
        } else {
            format!("IMG_{handle:08X}.BIN")
        };

        Ok(CaptureResult {
            data,
            suggested_name,
        })
    }

    async fn start_liveview(&mut self) -> Result<()> {
        self.set_device_prop(EOS_DPC_LIVE_VIEW, LV_OUTPUT_BOTH)
            .await?;
        sleep(Duration::from_millis(200)).await;
        self.liveview = true;
        Ok(())
    }

    async fn stop_liveview(&mut self) -> Result<()> {
        let _ = self.set_device_prop(EOS_DPC_LIVE_VIEW, LV_OUTPUT_NONE).await;
        self.liveview = false;
        Ok(())
    }

    async fn next_frame(&mut self) -> Result<Vec<u8>> {
        if !self.liveview {
            self.start_liveview().await?;
        }
        let data = {
            let session = self.session()?;
            match session
                .transaction(
                    EOS_OC_GET_VIEWFINDER_DATA,
                    super::framing::DATA_PHASE_NO,
                    &[0x0020_0000, 0, 0],
                    None,
                )
                .await
            {
                Ok((_, d)) if !d.is_empty() => d,
                _ => {
                    session
                        .get_data(EOS_OC_GET_VIEWFINDER_DATA, &[0x0020_0000, 0, 0])
                        .await?
                }
            }
        };
        Self::extract_jpeg(&data)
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
    ObjectAdded { handle: u32 },
    PropChanged { code: u32, value: u32 },
    Other,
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
            // end marker variants
            break;
        }
        match ev_type {
            EOS_EVENT_OBJECT_ADDED if seg_len >= 12 => {
                let handle = u32::from_le_bytes(data[i + 8..i + 12].try_into().unwrap());
                out.push(EosEvent::ObjectAdded { handle });
            }
            EOS_EVENT_PROP_CHANGED if seg_len >= 16 => {
                let code = u32::from_le_bytes(data[i + 8..i + 12].try_into().unwrap());
                let value = u32::from_le_bytes(data[i + 12..i + 16].try_into().unwrap());
                out.push(EosEvent::PropChanged { code, value });
            }
            0 => break,
            _ => out.push(EosEvent::Other),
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
