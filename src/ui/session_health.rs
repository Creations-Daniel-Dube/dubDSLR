//! Detect PTP/IP session death so the UI never stays "connected" to a dead TCP link.

pub fn is_session_dead(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("early eof")
        || m.contains("10053")
        || m.contains("10054")
        || m.contains("coupée")
        || m.contains("coupee")
        || m.contains("abandonnée")
        || m.contains("abandonnee")
        || m.contains("connexion tcp")
        || m.contains("not connected")
        || m.contains("broken pipe")
        || m.contains("connection reset")
        || m.contains("forcibly closed")
}
