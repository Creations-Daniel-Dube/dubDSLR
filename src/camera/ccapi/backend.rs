//! Canon Camera Control API (HTTP) backend — EOS R and newer bodies.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;
use tokio::time::sleep;

use crate::camera::props::{CameraProps, CaptureResult, DownloadedObject, PropKind};
use crate::camera::Camera;
use crate::error::{Error, Result};

const DEFAULT_PORT: u16 = 8080;

pub struct CcapiBackend {
    base: String,
    target: String,
    client: Client,
    liveview: bool,
    connected: bool,
}

impl CcapiBackend {
    pub fn new(host: impl AsRef<str>) -> Self {
        let host = host.as_ref().trim();
        let (host_only, port) = parse_host_port(host);
        let target = format!("{host_only}:{port}");
        let base = format!("http://{target}/ccapi");
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        Self {
            base,
            target,
            client,
            liveview: false,
            connected: false,
        }
    }

    pub async fn probe(host: &str) -> bool {
        let backend = Self::new(host);
        backend
            .client
            .get(format!("{}/ver100", backend.base))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
            || backend
                .client
                .get(&backend.base)
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
    }

    fn url(&self, path: &str) -> String {
        if path.starts_with('/') {
            format!("{}{path}", self.base)
        } else {
            format!("{}/{path}", self.base)
        }
    }

    async fn get_json(&self, path: &str) -> Result<Value> {
        let resp = self.client.get(self.url(path)).send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Ccapi(format!("{status}: {text}")));
        }
        if text.trim().is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        serde_json::from_str(&text).map_err(|e| Error::Ccapi(format!("json: {e}; body={text}")))
    }

    async fn put_json(&self, path: &str, body: &Value) -> Result<Value> {
        let resp = self
            .client
            .put(self.url(path))
            .json(body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Ccapi(format!("PUT {path} -> {status}: {text}")));
        }
        if text.trim().is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Object(Default::default())))
    }

    async fn post_json(&self, path: &str, body: &Value) -> Result<Value> {
        let resp = self
            .client
            .post(self.url(path))
            .json(body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Ccapi(format!("POST {path} -> {status}: {text}")));
        }
        if text.trim().is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Object(Default::default())))
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let resp = self.client.delete(self.url(path)).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::Ccapi(format!("DELETE {path} -> {status}: {text}")));
        }
        Ok(())
    }

    fn setting_path(prop: PropKind) -> &'static str {
        match prop {
            PropKind::Iso => "/ver100/shooting/settings/iso",
            PropKind::Aperture => "/ver100/shooting/settings/av",
            PropKind::Shutter => "/ver100/shooting/settings/tv",
        }
    }

    fn read_value_field(v: &Value) -> Option<String> {
        v.get("value")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                // some firmware nests current under "ability"/"value"
                v.as_str().map(|s| s.to_string())
            })
    }

    async fn download_latest_still(&self) -> Result<CaptureResult> {
        // Poll contents for newest JPEG under DCIM-like trees.
        let roots = [
            "/ver100/contents",
            "/ver100/contents/sd",
            "/ver100/contents/card1",
            "/ver100/contents/cf",
        ];
        let mut last_url: Option<String> = None;
        for root in roots {
            if let Ok(v) = self.get_json(root).await {
                if let Some(url) = find_newest_jpeg_url(&v, &self.base) {
                    last_url = Some(url);
                    break;
                }
            }
        }
        // Event polling may expose addedurl
        if last_url.is_none() {
            if let Ok(v) = self
                .get_json("/ver100/event/polling?continue=off")
                .await
            {
                if let Some(arr) = v.get("addedcontents").and_then(|a| a.as_array()) {
                    if let Some(u) = arr.iter().rev().find_map(|x| x.as_str()) {
                        last_url = Some(absolutize(&self.base, u));
                    }
                }
            }
        }

        let url = last_url.ok_or_else(|| {
            Error::Ccapi(
                "capture succeeded but no downloadable still was found on the card".into(),
            )
        })?;
        let resp = self.client.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(Error::Ccapi(format!(
                "download {url} failed: {}",
                resp.status()
            )));
        }
        let data = resp.bytes().await?.to_vec();
        let suggested_name = url
            .rsplit('/')
            .next()
            .unwrap_or("capture.jpg")
            .to_string();
        let preview_jpeg = crate::preview::jpeg_vignette(&data).unwrap_or(data);
        Ok(CaptureResult {
            preview_jpeg,
            suggested_name,
            pending: Vec::new(),
            session_alive: true,
        })
    }
}

#[async_trait]
impl Camera for CcapiBackend {
    async fn connect(&mut self) -> Result<()> {
        // Touch API root / version table
        let ok = self
            .client
            .get(self.url("/ver100"))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
            || self
                .client
                .get(&self.base)
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
        if !ok {
            return Err(Error::Ccapi(format!(
                "no CCAPI at {} — enable Camera Control API / Wi-Fi remote on the body",
                self.base
            )));
        }
        self.connected = true;
        tracing::info!(base = %self.base, "CCAPI connected");
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<()> {
        if self.liveview {
            let _ = self.stop_liveview().await;
        }
        self.connected = false;
        Ok(())
    }

    async fn get_props(&mut self) -> Result<CameraProps> {
        if !self.connected {
            return Err(Error::NotConnected);
        }
        let mut props = CameraProps::default();
        if let Ok(v) = self.get_json(Self::setting_path(PropKind::Iso)).await {
            props.iso = Self::read_value_field(&v);
        }
        if let Ok(v) = self.get_json(Self::setting_path(PropKind::Aperture)).await {
            props.aperture = Self::read_value_field(&v);
        }
        if let Ok(v) = self.get_json(Self::setting_path(PropKind::Shutter)).await {
            props.shutter = Self::read_value_field(&v);
        }
        // Fallback: aggregate settings document
        if props.iso.is_none() || props.aperture.is_none() || props.shutter.is_none() {
            if let Ok(all) = self.get_json("/ver100/shooting/settings").await {
                if props.iso.is_none() {
                    props.iso = all
                        .pointer("/iso/value")
                        .and_then(|x| x.as_str())
                        .map(str::to_string);
                }
                if props.aperture.is_none() {
                    props.aperture = all
                        .pointer("/av/value")
                        .and_then(|x| x.as_str())
                        .map(str::to_string);
                }
                if props.shutter.is_none() {
                    props.shutter = all
                        .pointer("/tv/value")
                        .and_then(|x| x.as_str())
                        .map(str::to_string);
                }
            }
        }
        Ok(props)
    }

    async fn set_prop(&mut self, prop: PropKind, value: &str) -> Result<()> {
        if !self.connected {
            return Err(Error::NotConnected);
        }
        let body = serde_json::json!({ "value": value });
        self.put_json(Self::setting_path(prop), &body).await?;
        tracing::info!(%prop, value, "CCAPI property set");
        Ok(())
    }

    async fn capture(&mut self) -> Result<CaptureResult> {
        if !self.connected {
            return Err(Error::NotConnected);
        }
        let body = serde_json::json!({ "af": true });
        self.post_json("/ver100/shooting/control/shutterbutton", &body)
            .await?;
        // Allow write to card / event to surface
        sleep(Duration::from_millis(800)).await;
        self.download_latest_still().await
    }

    async fn download_pending(&mut self, handle: u32) -> Result<DownloadedObject> {
        let _ = handle;
        Err(Error::Ccapi(
            "téléchargement différé non supporté via CCAPI dans cette version".into(),
        ))
    }

    async fn dismiss_pending(&mut self, handle: u32) -> Result<()> {
        let _ = handle;
        Ok(())
    }

    async fn start_liveview(&mut self) -> Result<()> {
        if !self.connected {
            return Err(Error::NotConnected);
        }
        // Canon variants: POST with size, or plain POST
        let body = serde_json::json!({
            "liveviewsize": "medium",
            "cameradisplay": "on"
        });
        match self.post_json("/ver100/shooting/liveview", &body).await {
            Ok(_) => {}
            Err(_) => {
                // Older/minimal: empty POST
                let _ = self
                    .post_json("/ver100/shooting/liveview", &serde_json::json!({}))
                    .await;
            }
        }
        self.liveview = true;
        Ok(())
    }

    async fn stop_liveview(&mut self) -> Result<()> {
        if self.liveview {
            let _ = self.delete("/ver100/shooting/liveview").await;
            // Some bodies want POST off
            let _ = self
                .post_json(
                    "/ver100/shooting/liveview",
                    &serde_json::json!({ "liveviewsize": "off" }),
                )
                .await;
        }
        self.liveview = false;
        Ok(())
    }

    async fn next_frame(&mut self) -> Result<Vec<u8>> {
        if !self.connected {
            return Err(Error::NotConnected);
        }
        if !self.liveview {
            self.start_liveview().await?;
        }
        // Prefer flip scroll endpoint, then get liveview image
        let paths = [
            "/ver100/shooting/liveview/flip",
            "/ver100/shooting/liveview/flipdetail",
            "/ver100/shooting/liveview",
        ];
        for path in paths {
            let resp = self.client.get(self.url(path)).send().await?;
            if resp.status().is_success() {
                let bytes = resp.bytes().await?.to_vec();
                if bytes.starts_with(&[0xFF, 0xD8]) || bytes.len() > 1000 {
                    // May be multipart; extract JPEG if needed
                    if bytes.starts_with(&[0xFF, 0xD8]) {
                        return Ok(bytes);
                    }
                    if let Some(jpeg) = extract_jpeg_from_bytes(&bytes) {
                        return Ok(jpeg);
                    }
                }
            }
        }
        Err(Error::Ccapi(
            "failed to fetch a live view JPEG frame".into(),
        ))
    }

    async fn keepalive(&mut self) -> Result<()> {
        if !self.connected {
            return Err(Error::NotConnected);
        }
        // Cheap ping so the HTTP session / camera Wi-Fi stay awake.
        let _ = self.get_json("/ver100").await;
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "ccapi"
    }

    fn target(&self) -> &str {
        &self.target
    }
}

fn parse_host_port(host: &str) -> (String, u16) {
    if let Some((h, p)) = host.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            // avoid treating IPv6 as host:port naively; simple case for IPv4 / hostname
            if !h.contains('[') && h.chars().filter(|c| *c == ':').count() == 0 {
                return (h.to_string(), port);
            }
        }
    }
    (host.to_string(), DEFAULT_PORT)
}

fn absolutize(base: &str, url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else if url.starts_with('/') {
        // base is http://ip:port/ccapi — contents URLs are often absolute on host
        if let Some(idx) = base.find("/ccapi") {
            format!("{}{url}", &base[..idx])
        } else {
            format!("{base}{url}")
        }
    } else {
        format!("{base}/{url}")
    }
}

fn find_newest_jpeg_url(v: &Value, base: &str) -> Option<String> {
    let mut found: Vec<String> = Vec::new();
    walk_urls(v, &mut found);
    found
        .into_iter()
        .filter(|u| {
            let l = u.to_ascii_lowercase();
            l.ends_with(".jpg") || l.ends_with(".jpeg")
        })
        .next_back()
        .map(|u| absolutize(base, &u))
}

fn walk_urls(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            if s.contains('/') {
                out.push(s.clone());
            }
        }
        Value::Array(arr) => {
            for x in arr {
                walk_urls(x, out);
            }
        }
        Value::Object(map) => {
            for (k, x) in map {
                if k == "path" || k == "url" || k == "content" || k.ends_with("url") {
                    if let Some(s) = x.as_str() {
                        out.push(s.to_string());
                    }
                }
                walk_urls(x, out);
            }
        }
        _ => {}
    }
}

fn extract_jpeg_from_bytes(data: &[u8]) -> Option<Vec<u8>> {
    let start = data.windows(2).position(|w| w == [0xFF, 0xD8])?;
    let end_rel = data[start..]
        .windows(2)
        .position(|w| w == [0xFF, 0xD9])?;
    Some(data[start..start + end_rel + 2].to_vec())
}
