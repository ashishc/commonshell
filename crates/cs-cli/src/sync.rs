//! `cs sync`: pair devices and sync with them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Subcommand;
use cs_core::config::{self, Config};
use cs_core::store::Store;
use cs_sync::{Invite, Node, SharedStore};
use tokio::sync::Mutex;

#[derive(Subcommand)]
pub enum SyncAction {
    /// Show a pairing code (QR) for another device, and wait for it to join
    Pair,
    /// Pair with a device that is showing a pairing code
    Join { code: String },
    /// Sync with every paired device now
    Now,
    /// List paired devices
    Devices,
    /// Stop trusting a device (it keeps what it already has)
    Revoke { id: String },
    /// Stay online so other devices can sync with this one
    Listen {
        /// Also sync with paired devices every this many seconds
        #[arg(long, default_value_t = 300)]
        every: u64,
    },
}

pub async fn start(store: SharedStore) -> Result<Node> {
    Node::start(store, &config::data_dir()?, &Config::load()?.sync).await
}

pub async fn run(store: Store, action: SyncAction) -> Result<()> {
    let node = Arc::new(start(Arc::new(Mutex::new(store))).await?);
    match action {
        SyncAction::Pair => {
            let invite = node.invite().await?;
            println!("{}", invite.qr_text()?);
            println!("Scan this in the Commonshell app on your other device, or run there:\n");
            println!("  cs sync join {}\n", invite.encode());
            println!("Waiting for it to join (the code works once, for 10 minutes)…");
            let known: Vec<String> = node.devices().await?.into_iter().map(|d| d.id).collect();
            let deadline = Instant::now() + Duration::from_secs(10 * 60);
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if let Some(d) =
                    node.devices().await?.into_iter().find(|d| {
                        !d.this_device && !known.contains(&d.id) && d.last_sync_at.is_some()
                    })
                {
                    println!("✓ Paired with {} and synced.", d.name);
                    break;
                }
                if Instant::now() > deadline {
                    bail!("the pairing code expired");
                }
            }
        }
        SyncAction::Join { code } => {
            let r = node.join(&Invite::decode(&code)?).await?;
            println!(
                "✓ Paired and synced ({} rows updated, {} removed).",
                r.stats.upserted, r.stats.deleted
            );
        }
        SyncAction::Now => {
            let results = node.sync_all().await?;
            if results.is_empty() {
                println!("No paired devices. Pair one with `cs sync pair`.");
            }
            let devices = node.devices().await?;
            let name = |id: &str| {
                devices
                    .iter()
                    .find(|d| d.id == id)
                    .map_or(id.to_string(), |d| d.name.clone())
            };
            for (peer, r) in &results {
                match r {
                    Ok(_) => println!("✓ {}", name(peer)),
                    Err(e) => println!("✗ {}: {e:#}", name(peer)),
                }
            }
        }
        SyncAction::Devices => {
            for d in node.devices().await? {
                let status = match (&d.revoked_at, &d.last_sync_at, d.this_device) {
                    (Some(at), _, _) => format!("revoked {}", short_time(at)),
                    (_, _, true) => "this device".to_string(),
                    (_, Some(at), _) => format!("synced {}", short_time(at)),
                    _ => "never synced".to_string(),
                };
                println!("{:<20} {:<24} {}", d.name, status, d.id);
                if let Some(e) = d.last_error.filter(|_| d.revoked_at.is_none()) {
                    println!("{:<20} last error: {e}", "");
                }
            }
        }
        SyncAction::Revoke { id } => {
            node.revoke(&id).await?;
            println!("Revoked. Your other devices will learn of it when they next sync.");
        }
        SyncAction::Listen { every } => {
            println!(
                "Listening as {} ({}). Ctrl-C to stop.",
                node.name(),
                node.id()
            );
            let _auto = node.spawn_auto_sync(Duration::from_secs(every.max(10)));
            tokio::signal::ctrl_c().await?;
        }
    }
    node.shutdown().await;
    Ok(())
}

fn short_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| rfc3339.to_string())
}
