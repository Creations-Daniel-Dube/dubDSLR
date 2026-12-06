//! PTP/IP packet framing (little-endian length-prefixed packets on TCP).

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{Error, Result};

pub const PTPIP_PORT: u16 = 15740;

pub const PKT_INIT_COMMAND_REQUEST: u32 = 1;
pub const PKT_INIT_COMMAND_ACK: u32 = 2;
pub const PKT_INIT_EVENT_REQUEST: u32 = 3;
pub const PKT_INIT_EVENT_ACK: u32 = 4;
pub const PKT_INIT_FAIL: u32 = 5;
pub const PKT_CMD_REQUEST: u32 = 6;
pub const PKT_CMD_RESPONSE: u32 = 7;
pub const PKT_EVENT: u32 = 8;
pub const PKT_START_DATA: u32 = 9;
pub const PKT_DATA: u32 = 10;
pub const PKT_CANCEL: u32 = 11;
pub const PKT_END_DATA: u32 = 12;

pub const DATA_PHASE_NO: u32 = 1;
pub const DATA_PHASE_SEND: u32 = 2;
pub const DATA_PHASE_GET: u32 = 3;

#[derive(Debug, Clone)]
pub struct Packet {
    pub packet_type: u32,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn new(packet_type: u32, payload: Vec<u8>) -> Self {
        Self {
            packet_type,
            payload,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let len = (8 + self.payload.len()) as u32;
        let mut buf = Vec::with_capacity(len as usize);
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(&self.packet_type.to_le_bytes());
        buf.extend_from_slice(&self.payload);
        buf
    }
}

pub async fn write_packet(stream: &mut TcpStream, packet: &Packet) -> Result<()> {
    let data = packet.encode();
    stream.write_all(&data).await?;
    Ok(())
}

pub async fn read_packet(stream: &mut TcpStream) -> Result<Packet> {
    let mut hdr = [0u8; 8];
    stream.read_exact(&mut hdr).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            Error::PtpIp(
                "connexion TCP coupée par la caméra (early eof) pendant la lecture PTP/IP"
                    .into(),
            )
        } else {
            Error::Io(e)
        }
    })?;
    let len = u32::from_le_bytes(hdr[0..4].try_into().unwrap()) as usize;
    let packet_type = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
    if len < 8 {
        return Err(Error::PtpIp(format!("invalid packet length {len}")));
    }
    if len > 64 * 1024 * 1024 {
        return Err(Error::PtpIp(format!(
            "packet length trop grande ({len}) — flux PTP/IP corrompu"
        )));
    }
    let mut payload = vec![0u8; len - 8];
    if !payload.is_empty() {
        stream.read_exact(&mut payload).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                Error::PtpIp(format!(
                    "early eof en lisant payload type={packet_type} len={len}"
                ))
            } else {
                Error::Io(e)
            }
        })?;
    }
    Ok(Packet {
        packet_type,
        payload,
    })
}

pub fn encode_utf16_z(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() + 1) * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub fn decode_utf16_z(data: &[u8]) -> String {
    let mut units = Vec::new();
    let mut i = 0;
    while i + 1 < data.len() {
        let u = u16::from_le_bytes([data[i], data[i + 1]]);
        i += 2;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

pub fn ptp_response_name(code: u16) -> &'static str {
    match code {
        0x2001 => "OK",
        0x2002 => "GeneralError",
        0x2003 => "SessionNotOpen",
        0x2004 => "InvalidTransactionID",
        0x2005 => "OperationNotSupported",
        0x2006 => "ParameterNotSupported",
        0x2019 => "DeviceBusy",
        0x201D => "InvalidDevicePropValue",
        0x201E => "InvalidParameter",
        0xA001 => "UnknownVendor",
        0xA102 => "CanonNotReady",
        _ => "Unknown",
    }
}
