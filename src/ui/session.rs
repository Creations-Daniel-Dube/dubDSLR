//! UI → Comm bridge (commands only; no camera I/O on the UI thread).

use dubdslr::camera::PropKind;
use dubdslr::manager::BackendKind;

use super::comm_worker::CommTx;
use super::messages::CommCmd;

#[derive(Debug, Clone)]
pub struct IdentityInfo {
    pub path: String,
    pub guid_hex: String,
    pub client_name: String,
}

#[derive(Clone)]
pub struct JobBridge {
    pub comm: CommTx,
}

impl JobBridge {
    pub fn discover(&self, seconds: u64) {
        let _ = self.comm.send(CommCmd::Discover { seconds });
    }

    pub fn connect(&self, host: String, backend: BackendKind, name: String) {
        let _ = self.comm.send(CommCmd::Connect {
            host,
            backend,
            name,
        });
    }

    pub fn disconnect(&self) {
        let _ = self.comm.send(CommCmd::Disconnect);
    }

    pub fn refresh_props(&self) {
        let _ = self.comm.send(CommCmd::RefreshProps);
    }

    pub fn set_prop(&self, kind: PropKind, value: String) {
        let _ = self.comm.send(CommCmd::SetProp { kind, value });
    }

    pub fn capture(&self) {
        let _ = self.comm.send(CommCmd::Capture);
    }

    pub fn download_pending(&self, handle: u32) {
        let _ = self.comm.send(CommCmd::DownloadPending { handle });
    }

    pub fn dismiss_pending(&self, handle: u32) {
        let _ = self.comm.send(CommCmd::DismissPending { handle });
    }

    pub fn start_liveview(&self, interval_ms: u64) {
        let _ = self.comm.send(CommCmd::StartLive { interval_ms });
    }

    pub fn stop_liveview(&self, keep_evf: bool) {
        let _ = self.comm.send(CommCmd::StopLive { keep_evf });
    }

    pub fn load_identity(&self, name: String) {
        let _ = self.comm.send(CommCmd::LoadIdentity { name });
    }

    pub fn save_identity(&self, name: String) {
        let _ = self.comm.send(CommCmd::SaveIdentity { name });
    }

    /// Persist a new display name (keeps existing GUID via load_or_create + overwrite name).
    pub fn save_identity_name(&self, name: String) {
        self.save_identity(name);
    }

    pub fn regenerate_identity(&self, name: String) {
        let _ = self.comm.send(CommCmd::RegenerateIdentity { name });
    }

    pub fn shutdown(&self) {
        let _ = self.comm.send(CommCmd::Shutdown);
    }
}

pub fn backend_label(kind: BackendKind) -> &'static str {
    match kind {
        BackendKind::Auto => "Auto",
        BackendKind::Ptpip => "PTP/IP",
        BackendKind::Ccapi => "CCAPI",
    }
}
