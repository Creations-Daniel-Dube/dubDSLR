mod ui;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use dubdslr::camera::PropKind;
use dubdslr::discovery::{self, guid_hint_from_usn};
use dubdslr::identity::{self, Identity};
use dubdslr::manager::{open_camera, require_host, BackendKind};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "dubDSLR",
    version,
    about = "Canon EOS Wi-Fi remote (PTP/IP + CCAPI)",
    subcommand_required = false,
    arg_required_else_help = false
)]
struct Cli {
    /// Camera IP or host:port
    #[arg(global = true, long, short = 'H')]
    host: Option<String>,

    /// Protocol backend
    #[arg(global = true, long, value_enum, default_value_t = BackendKind::Auto)]
    backend: BackendKind,

    /// Client display name used for PTP/IP pairing
    #[arg(global = true, long, default_value = "dubDSLR")]
    name: String,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// SSDP discovery of Canon cameras on the LAN
    Discover {
        #[arg(long, default_value_t = 3)]
        seconds: u64,
    },
    /// Create/show local PTP/IP identity (GUID + name)
    Identity {
        #[arg(long)]
        regenerate: bool,
    },
    /// Pair / open a session (camera must be in EOS Utility pairing or already paired)
    Pair,
    /// Open a session and print backend status
    Connect,
    /// Read ISO / aperture / shutter
    Get {
        /// Property: iso | aperture | shutter | all
        #[arg(default_value = "all")]
        prop: String,
    },
    /// Set a property (e.g. set iso 400)
    Set {
        prop: String,
        value: String,
    },
    /// Trigger shutter and download the image
    Shoot {
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Capture live-view JPEG frames to a directory
    Liveview {
        #[arg(long, short, default_value = "liveview")]
        output: PathBuf,
        #[arg(long, default_value_t = 30)]
        frames: u32,
        #[arg(long, default_value_t = 200)]
        interval_ms: u64,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();

    let Some(command) = cli.command else {
        return ui::run(cli.backend, cli.name);
    };

    match command {
        Commands::Discover { seconds } => {
            let cams = discovery::discover(Duration::from_secs(seconds))
                .await
                .context("SSDP discovery")?;
            if cams.is_empty() {
                println!("No Canon cameras found via SSDP.");
                println!("Tips: enable Wi-Fi → Remote control (EOS Utility), same LAN, or pass --host.");
                return Ok(());
            }
            for cam in cams {
                println!("ip={}", cam.ip);
                if let Some(loc) = &cam.location {
                    println!("  location={loc}");
                }
                if let Some(usn) = &cam.usn {
                    println!("  usn={usn}");
                    if let Some(g) = guid_hint_from_usn(usn) {
                        println!("  guid_hint={}", hex::encode(g));
                    }
                }
                if let Some(server) = &cam.server {
                    println!("  server={server}");
                }
            }
        }
        Commands::Identity { regenerate } => {
            if regenerate {
                let id = Identity::new_random(&cli.name);
                identity::save(&id)?;
                println!("regenerated {}", identity::identity_path()?.display());
                println!("guid_hex={}", id.guid_hex);
                println!("client_name={}", id.client_name);
            } else {
                let id = identity::load_or_create(&cli.name)?;
                println!("path={}", identity::identity_path()?.display());
                println!("guid_hex={}", id.guid_hex);
                println!("client_name={}", id.client_name);
            }
        }
        Commands::Pair | Commands::Connect => {
            let host = require_host(cli.host.as_deref())?;
            let id = identity::load_or_create(&cli.name)?;
            let cam = open_camera(&host, cli.backend, id).await?;
            let guard = cam.lock().await;
            println!(
                "connected backend={} target={}",
                guard.backend_name(),
                guard.target()
            );
            drop(guard);
            cam.lock().await.disconnect().await?;
        }
        Commands::Get { prop } => {
            let host = require_host(cli.host.as_deref())?;
            let id = identity::load_or_create(&cli.name)?;
            let cam = open_camera(&host, cli.backend, id).await?;
            let mut guard = cam.lock().await;
            let props = guard.get_props().await?;
            match prop.to_ascii_lowercase().as_str() {
                "all" => {
                    println!("iso={}", props.iso.as_deref().unwrap_or("?"));
                    println!("aperture={}", props.aperture.as_deref().unwrap_or("?"));
                    println!("shutter={}", props.shutter.as_deref().unwrap_or("?"));
                }
                other => {
                    let kind = PropKind::parse(other)
                        .with_context(|| format!("unknown property '{other}'"))?;
                    let val = match kind {
                        PropKind::Iso => props.iso,
                        PropKind::Aperture => props.aperture,
                        PropKind::Shutter => props.shutter,
                    };
                    println!("{kind}={}", val.as_deref().unwrap_or("?"));
                }
            }
            guard.disconnect().await?;
        }
        Commands::Set { prop, value } => {
            let host = require_host(cli.host.as_deref())?;
            let kind = PropKind::parse(&prop).with_context(|| format!("unknown property '{prop}'"))?;
            let id = identity::load_or_create(&cli.name)?;
            let cam = open_camera(&host, cli.backend, id).await?;
            let mut guard = cam.lock().await;
            guard.set_prop(kind, &value).await?;
            println!("set {kind}={value}");
            guard.disconnect().await?;
        }
        Commands::Shoot { output } => {
            let host = require_host(cli.host.as_deref())?;
            let id = identity::load_or_create(&cli.name)?;
            let cam = open_camera(&host, cli.backend, id).await?;
            let mut guard = cam.lock().await;
            let shot = guard.capture().await?;
            let path = output.unwrap_or_else(|| PathBuf::from(&shot.suggested_name));
            std::fs::write(&path, &shot.preview_jpeg)
                .with_context(|| format!("write {}", path.display()))?;
            println!(
                "saved preview {} ({} bytes)",
                path.display(),
                shot.preview_jpeg.len()
            );
            for pending in shot.pending {
                println!(
                    "downloading pending {} ({})…",
                    pending.name,
                    pending.kind.label()
                );
                let file = guard.download_pending(pending.handle).await?;
                let raw_path = path.with_file_name(&file.suggested_name);
                std::fs::write(&raw_path, &file.data)
                    .with_context(|| format!("write {}", raw_path.display()))?;
                println!(
                    "saved {} ({} bytes)",
                    raw_path.display(),
                    file.data.len()
                );
            }
            guard.disconnect().await?;
        }
        Commands::Liveview {
            output,
            frames,
            interval_ms,
        } => {
            let host = require_host(cli.host.as_deref())?;
            if frames == 0 {
                bail!("--frames must be > 0");
            }
            std::fs::create_dir_all(&output)
                .with_context(|| format!("create {}", output.display()))?;
            let id = identity::load_or_create(&cli.name)?;
            let cam = open_camera(&host, cli.backend, id).await?;
            let mut guard = cam.lock().await;
            guard.start_liveview().await?;
            for i in 0..frames {
                match guard.next_frame().await {
                    Ok(jpeg) => {
                        let path = output.join(format!("frame_{i:05}.jpg"));
                        std::fs::write(&path, &jpeg)?;
                        tracing::info!(frame = i, bytes = jpeg.len(), path = %path.display(), "frame");
                    }
                    Err(e) => {
                        tracing::warn!(frame = i, error = %e, "live view frame failed");
                    }
                }
                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
            }
            guard.stop_liveview().await?;
            guard.disconnect().await?;
            println!("wrote up to {frames} frames under {}", output.display());
        }
    }

    Ok(())
}
