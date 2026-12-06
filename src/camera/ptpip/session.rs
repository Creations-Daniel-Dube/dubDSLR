//! Low-level PTP/IP session: command + event TCP channels and PTP transactions.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::time::timeout;

use super::framing::{
    self, decode_utf16_z, encode_utf16_z, ptp_response_name, write_packet, Packet,
    DATA_PHASE_GET, DATA_PHASE_NO, DATA_PHASE_SEND, PKT_CMD_REQUEST, PKT_CMD_RESPONSE,
    PKT_END_DATA, PKT_INIT_COMMAND_ACK, PKT_INIT_COMMAND_REQUEST, PKT_INIT_EVENT_ACK,
    PKT_INIT_EVENT_REQUEST, PKT_INIT_FAIL, PKT_START_DATA, PTPIP_PORT,
};
use super::opcodes::{
    EOS_OC_SET_EVENT_MODE, EOS_OC_SET_REMOTE_MODE, PTP_OC_CLOSE_SESSION, PTP_OC_OPEN_SESSION,
    PTP_RC_OK,
};
use crate::error::{Error, Result};
use crate::identity::Identity;

#[derive(Debug)]
pub struct PtpIpSession {
    pub host: String,
    pub camera_name: String,
    pub camera_guid: [u8; 16],
    pub connection_number: u32,
    transaction_id: u32,
    cmd: TcpStream,
    /// Event channel must stay open for the lifetime of the session.
    #[allow(dead_code)]
    event: TcpStream,
}

impl PtpIpSession {
    pub async fn connect(host: &str, identity: &Identity) -> Result<Self> {
        let addr = parse_host(host)?;
        tracing::info!(%addr, "opening PTP/IP command channel");

        let mut cmd = tcp_connect(addr).await?;
        let guid = identity.guid_bytes()?;
        let init_payload = build_init_command_payload(&guid, &identity.client_name);
        write_packet(
            &mut cmd,
            &Packet::new(PKT_INIT_COMMAND_REQUEST, init_payload),
        )
        .await?;

        let ack = framing::read_packet(&mut cmd).await?;
        if ack.packet_type == PKT_INIT_FAIL {
            return Err(Error::PtpIp(
                "Init_Command_Fail — put the camera in pairing mode (EOS Utility remote) and retry"
                    .into(),
            ));
        }
        if ack.packet_type != PKT_INIT_COMMAND_ACK {
            return Err(Error::PtpIp(format!(
                "expected Init_Command_Ack, got type {}",
                ack.packet_type
            )));
        }
        if ack.payload.len() < 20 {
            return Err(Error::PtpIp("Init_Command_Ack too short".into()));
        }
        let connection_number = u32::from_le_bytes(ack.payload[0..4].try_into().unwrap());
        let mut camera_guid = [0u8; 16];
        camera_guid.copy_from_slice(&ack.payload[4..20]);
        let camera_name = decode_utf16_z(&ack.payload[20..]);

        tracing::info!(
            connection_number,
            camera = %camera_name,
            "command channel ready"
        );

        tracing::info!(%addr, "opening PTP/IP event channel");
        let mut event = tcp_connect(addr).await?;
        let mut ev_payload = Vec::with_capacity(4);
        ev_payload.extend_from_slice(&connection_number.to_le_bytes());
        write_packet(
            &mut event,
            &Packet::new(PKT_INIT_EVENT_REQUEST, ev_payload),
        )
        .await?;
        let ev_ack = framing::read_packet(&mut event).await?;
        if ev_ack.packet_type != PKT_INIT_EVENT_ACK {
            return Err(Error::PtpIp(format!(
                "expected Init_Event_Ack, got type {}",
                ev_ack.packet_type
            )));
        }

        let mut session = Self {
            host: host.to_string(),
            camera_name,
            camera_guid,
            connection_number,
            transaction_id: 0,
            cmd,
            event,
        };

        session
            .transaction(PTP_OC_OPEN_SESSION, DATA_PHASE_NO, &[1], None)
            .await?;
        session
            .transaction(EOS_OC_SET_REMOTE_MODE, DATA_PHASE_NO, &[1], None)
            .await?;
        session
            .transaction(EOS_OC_SET_EVENT_MODE, DATA_PHASE_NO, &[1], None)
            .await?;

        tracing::info!("PTP session open (remote + event mode)");
        Ok(session)
    }

    pub async fn close(mut self) -> Result<()> {
        let _ = self
            .transaction(PTP_OC_CLOSE_SESSION, DATA_PHASE_NO, &[], None)
            .await;
        Ok(())
    }

    fn next_transaction_id(&mut self) -> u32 {
        let id = self.transaction_id;
        self.transaction_id = self.transaction_id.wrapping_add(1);
        id
    }

    /// Run a PTP operation. Returns (response_params, optional data phase payload).
    pub async fn transaction(
        &mut self,
        opcode: u16,
        data_phase: u32,
        params: &[u32],
        send_data: Option<&[u8]>,
    ) -> Result<(Vec<u32>, Vec<u8>)> {
        let tid = self.next_transaction_id();
        let mut payload = Vec::with_capacity(10 + params.len() * 4);
        payload.extend_from_slice(&data_phase.to_le_bytes());
        payload.extend_from_slice(&opcode.to_le_bytes());
        payload.extend_from_slice(&tid.to_le_bytes());
        for p in params {
            payload.extend_from_slice(&p.to_le_bytes());
        }
        write_packet(&mut self.cmd, &Packet::new(PKT_CMD_REQUEST, payload)).await?;

        let mut received = Vec::new();

        if data_phase == DATA_PHASE_SEND {
            let data = send_data.unwrap_or(&[]);
            // Start_Data: transaction_id (u32) + total length (u64, CIPA)
            let mut start = Vec::with_capacity(12);
            start.extend_from_slice(&tid.to_le_bytes());
            start.extend_from_slice(&(data.len() as u64).to_le_bytes());
            write_packet(&mut self.cmd, &Packet::new(PKT_START_DATA, start)).await?;

            let mut end = Vec::with_capacity(4 + data.len());
            end.extend_from_slice(&tid.to_le_bytes());
            end.extend_from_slice(data);
            write_packet(&mut self.cmd, &Packet::new(PKT_END_DATA, end)).await?;
        }

        // Read response / data packets until Cmd_Response for this transaction.
        loop {
            let pkt = framing::read_packet(&mut self.cmd).await?;
            match pkt.packet_type {
                PKT_START_DATA => {
                    // tid + total size; payload follows in DATA / END_DATA
                    if pkt.payload.len() < 4 {
                        return Err(Error::PtpIp("Start_Data too short".into()));
                    }
                }
                framing::PKT_DATA => {
                    if pkt.payload.len() >= 4 {
                        received.extend_from_slice(&pkt.payload[4..]);
                    }
                }
                PKT_END_DATA => {
                    if pkt.payload.len() >= 4 {
                        received.extend_from_slice(&pkt.payload[4..]);
                    }
                }
                PKT_CMD_RESPONSE => {
                    if pkt.payload.len() < 6 {
                        return Err(Error::PtpIp("Cmd_Response too short".into()));
                    }
                    let code = u16::from_le_bytes(pkt.payload[0..2].try_into().unwrap());
                    let resp_tid = u32::from_le_bytes(pkt.payload[2..6].try_into().unwrap());
                    if resp_tid != tid {
                        return Err(Error::PtpIp(format!(
                            "transaction id mismatch: expected {tid}, got {resp_tid}"
                        )));
                    }
                    if code != PTP_RC_OK {
                        return Err(Error::PtpResponse {
                            code,
                            message: ptp_response_name(code).into(),
                        });
                    }
                    let mut resp_params = Vec::new();
                    let mut i = 6;
                    while i + 4 <= pkt.payload.len() {
                        resp_params.push(u32::from_le_bytes(
                            pkt.payload[i..i + 4].try_into().unwrap(),
                        ));
                        i += 4;
                    }
                    return Ok((resp_params, received));
                }
                other => {
                    return Err(Error::PtpIp(format!(
                        "unexpected packet type {other} during transaction 0x{opcode:04x}"
                    )));
                }
            }
        }
    }

    pub async fn get_data(&mut self, opcode: u16, params: &[u32]) -> Result<Vec<u8>> {
        let (_params, data) = self
            .transaction(opcode, DATA_PHASE_GET, params, None)
            .await?;
        Ok(data)
    }

    pub async fn send_data(&mut self, opcode: u16, params: &[u32], data: &[u8]) -> Result<()> {
        let _ = self
            .transaction(opcode, DATA_PHASE_SEND, params, Some(data))
            .await?;
        Ok(())
    }

    pub async fn no_data(&mut self, opcode: u16, params: &[u32]) -> Result<Vec<u32>> {
        let (params, _) = self
            .transaction(opcode, DATA_PHASE_NO, params, None)
            .await?;
        Ok(params)
    }
}

fn build_init_command_payload(guid: &[u8; 16], name: &str) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(guid);
    payload.extend_from_slice(&encode_utf16_z(name));
    // PTP version 1.0
    payload.extend_from_slice(&0x00010000u32.to_le_bytes());
    payload
}

fn parse_host(host: &str) -> Result<SocketAddr> {
    if let Ok(addr) = host.parse::<SocketAddr>() {
        return Ok(addr);
    }
    let ip: std::net::IpAddr = host
        .parse()
        .map_err(|e| Error::PtpIp(format!("invalid host '{host}': {e}")))?;
    Ok(SocketAddr::new(ip, PTPIP_PORT))
}

async fn tcp_connect(addr: SocketAddr) -> Result<TcpStream> {
    match timeout(Duration::from_secs(10), TcpStream::connect(addr)).await {
        Ok(Ok(s)) => {
            let _ = s.set_nodelay(true);
            Ok(s)
        }
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err(Error::PtpIp(format!("connect timeout to {addr}"))),
    }
}
