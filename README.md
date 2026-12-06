# dubDSLR

Pure-Rust Canon EOS Wi-Fi remote control for Windows (and other platforms):

- **PTP/IP** (TCP port `15740`) — EOS 6D and R fallback (EOS Utility remote mode)
- **CCAPI** (HTTP `:8080/ccapi`) — EOS R / newer bodies when Camera Control API is enabled

No `libgphoto2` / native DLLs — ship a single `dubDSLR.exe`.

## Build

```powershell
cargo build --release
```

Binary: `target\release\dubDSLR.exe`

## Camera setup

### PTP/IP (6D, or R in EOS Utility mode)

1. Wi-Fi → **Remote control (EOS Utility)**
2. Camera access point **or** infrastructure (same LAN as the PC)
3. First time: leave the camera on the **pairing** screen
4. Run `dubDSLR pair --host <camera-ip>` — the client GUID/name is stored under `%APPDATA%\dubDSLR\identity.toml`
5. Later sessions reuse that identity (no USB pairing required for this client)

### CCAPI (R and compatible)

1. Enable Wi-Fi remote / **Camera Control API** on the body (firmware-dependent menu)
2. Join the same network (or camera AP)
3. `dubDSLR connect --host <camera-ip> --backend ccapi`

`--backend auto` (default) probes CCAPI first, then falls back to PTP/IP.

## UI

Sans sous-commande, une interface egui s’ouvre :

```powershell
dubDSLR
# ou
cargo run --release
```

Au lancement : recherche SSDP automatique, sélection d’une caméra (ou IP manuelle), connexion, puis onglets **Prise de vue** (live + exposition + déclenchement) et **Identité**. Les sous-commandes CLI restent disponibles.

## CLI

```powershell
# Find cameras (SSDP)
dubDSLR discover

# Show / regenerate PTP identity
dubDSLR identity
dubDSLR identity --regenerate

# Session smoke test
dubDSLR pair --host 192.168.1.40
dubDSLR connect --host 192.168.1.40

# Exposure
dubDSLR get --host 192.168.1.40
dubDSLR set iso 400 --host 192.168.1.40
dubDSLR set aperture f/5.6 --host 192.168.1.40
dubDSLR set shutter 1/125 --host 192.168.1.40

# Capture + download
dubDSLR shoot --host 192.168.1.40 -o shot.jpg

# Live view frames
dubDSLR liveview --host 192.168.1.40 -o lv --frames 30 --interval-ms 200
```

Logging: `RUST_LOG=debug`

## Architecture

| Module | Role |
|--------|------|
| `camera::ptpip` | PTP/IP framing, session, EOS opcodes |
| `camera::ccapi` | HTTP CCAPI client |
| `discovery` | SSDP M-SEARCH for Canon UPnP |
| `identity` | Persistent GUID + client name |
| `manager` | Auto backend selection |

Both backends implement the same `Camera` trait: connect, props, capture, live view.
