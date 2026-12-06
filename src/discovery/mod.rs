//! SSDP discovery for Canon EOS Wi-Fi cameras.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::time::timeout;

use crate::error::{Error, Result};

const SSDP_ADDR: &str = "239.255.255.250:1900";
const CANON_ST: &str = "urn:schemas-canon-com:service:ICPO-WFTEOSSystemService:1";

#[derive(Debug, Clone)]
pub struct DiscoveredCamera {
    pub ip: String,
    pub location: Option<String>,
    pub usn: Option<String>,
    pub server: Option<String>,
}

/// Broadcast an SSDP M-SEARCH and collect Canon camera responses for `duration`.
pub async fn discover(duration: Duration) -> Result<Vec<DiscoveredCamera>> {
    let sock = UdpSocket::bind("0.0.0.0:0").await?;
    sock.set_broadcast(true)?;
    // Join multicast group when possible (best-effort on Windows).
    let _ = sock.join_multicast_v4(Ipv4Addr::new(239, 255, 255, 250), Ipv4Addr::UNSPECIFIED);

    let search = format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: 239.255.255.250:1900\r\n\
         MAN: \"ssdp:discover\"\r\n\
         MX: 2\r\n\
         ST: {CANON_ST}\r\n\
         \r\n"
    );

    let dest: SocketAddr = SSDP_ADDR
        .parse()
        .map_err(|e| Error::Discovery(format!("SSDP addr: {e}")))?;
    sock.send_to(search.as_bytes(), dest).await?;

    // Also try ssdp:all for bodies that ignore the Canon ST.
    let search_all = search.replace(CANON_ST, "ssdp:all");
    let _ = sock.send_to(search_all.as_bytes(), dest).await;

    let mut found: Vec<DiscoveredCamera> = Vec::new();
    let deadline = Instant::now() + duration;

    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut buf = [0u8; 4096];
        match timeout(remaining, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, from))) => {
                let text = String::from_utf8_lossy(&buf[..n]);
                if let Some(cam) = parse_response(&text, from) {
                    if !found.iter().any(|c| c.ip == cam.ip) {
                        tracing::info!(ip = %cam.ip, location = ?cam.location, "discovered camera");
                        found.push(cam);
                    }
                }
            }
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => break,
        }
    }

    Ok(found)
}

fn parse_response(text: &str, from: SocketAddr) -> Option<DiscoveredCamera> {
    let upper = text.to_ascii_uppercase();
    let is_canon = upper.contains("CANON")
        || upper.contains("ICPO-WFTEOS")
        || upper.contains("CAMERA OS");
    if !is_canon && !upper.contains("LOCATION:") {
        return None;
    }
    // Prefer Canon; still accept if Location points at CameraDevDesc
    let location = header_value(text, "LOCATION");
    if !is_canon {
        let loc = location.as_deref().unwrap_or("");
        if !loc.to_ascii_lowercase().contains("cameradevdesc")
            && !loc.to_ascii_lowercase().contains("canon")
        {
            return None;
        }
    }

    let ip = location
        .as_ref()
        .and_then(|l| url_host(l))
        .unwrap_or_else(|| from.ip().to_string());

    Some(DiscoveredCamera {
        ip,
        location,
        usn: header_value(text, "USN"),
        server: header_value(text, "SERVER"),
    })
}

fn header_value(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn url_host(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let hostport = rest.split('/').next()?;
    let host = hostport.split(':').next()?;
    Some(host.to_string())
}

/// Best-effort decode of the paired client GUID from a Canon USN / SSDP blob.
/// Daniel Mende ("Paparazzi over IP") documented that the GUID appears obfuscated
/// in UPnP announcements; this recovers the common uuid: hex form when present.
pub fn guid_hint_from_usn(usn: &str) -> Option<[u8; 16]> {
    // uuid:00000000-0000-0000-0001-60128B7CC240::urn:...
    let uuid = usn
        .split("uuid:")
        .nth(1)?
        .split("::")
        .next()?
        .trim();
    let hex: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 32 {
        return None;
    }
    let bytes = hex::decode(hex).ok()?;
    let mut out = [0u8; 16];
    out.copy_from_slice(&bytes);
    Some(out)
}
