//! Sync commands for the app UI, alongside `cs_core::api`.

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::{Invite, Node, results_json};

/// Handle `name` if it is a sync command; `None` means "not mine".
pub async fn dispatch(node: Option<&Node>, name: &str, args: &Value) -> Option<Result<Value>> {
    if !name.starts_with("sync_") {
        return None;
    }
    let Some(node) = node else {
        return Some(Err(anyhow::anyhow!("sync is not running")));
    };
    let s = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .with_context(|| format!("missing argument {k:?}"))
    };
    Some(
        async {
            Ok(match name {
                "sync_status" => {
                    json!({"id": node.id(), "name": node.name(), "devices": node.devices().await?})
                }
                "sync_invite" => {
                    let invite = node.invite().await?;
                    // With the phone web app's address, the QR code is a link to it.
                    match args.get("web").and_then(Value::as_str).filter(|w| !w.trim().is_empty()) {
                        Some(web) => json!({"code": invite.encode(), "link": invite.link(web), "svg": invite.link_qr_svg(web)?}),
                        None => json!({"code": invite.encode(), "svg": invite.qr_svg()?}),
                    }
                }
                "sync_join" => json!({"report": node.join(&Invite::decode(s("code")?)?).await?}),
                "sync_now" => json!({"results": results_json(&node.sync_all().await?)}),
                "sync_revoke" => {
                    node.revoke(s("id")?).await?;
                    json!({"revoked": s("id")?})
                }
                other => anyhow::bail!("unknown command {other:?}"),
            })
        }
        .await,
    )
}
