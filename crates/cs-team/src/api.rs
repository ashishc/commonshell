//! Team commands for the app UI, alongside `cs_sync::api`.

use anyhow::{Context, Result};
use iroh::Endpoint;
use serde_json::{Value, json};

use crate::{Link, Role, SyncReport, Teams};

/// Handle `name` if it is a team command; `None` means "not mine".
/// `endpoint` is `None` while the device's endpoint is still starting.
pub async fn dispatch(
    teams: Option<&Teams>,
    endpoint: Option<&Endpoint>,
    name: &str,
    args: &Value,
) -> Option<Result<Value>> {
    if !name.starts_with("teams_") {
        return None;
    }
    let Some(teams) = teams else {
        return Some(Err(anyhow::anyhow!("teams are not available")));
    };
    let s = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .with_context(|| format!("missing argument {k:?}"))
    };
    let online = || endpoint.context("still connecting; try again in a moment");
    Some(
        async {
            Ok(match name {
                "teams_list" => {
                    let auto = cs_memory::Config::load()?.features.on(cs_memory::Feature::AutoShare);
                    json!({"id": teams.id(), "teams": teams.list()?, "auto_share": auto})
                }
                // How many learnings automatic sharing would send this team now.
                "teams_shareable" => json!({"count": teams.shareable(s("team")?)?.share.len()}),
                "teams_auto_share" => {
                    let on = args.get("on").and_then(Value::as_bool).context("missing argument \"on\"")?;
                    let cfg = cs_memory::Config::load()?;
                    cs_memory::features::save(&cfg.env_file, &[(cs_memory::Feature::AutoShare, on)])?;
                    json!({"auto_share": cs_memory::Config::load()?.features.on(cs_memory::Feature::AutoShare)})
                }
                "teams_create" => json!({"team": teams.create(s("name")?, s("member_name")?)?}),
                "teams_invite" => {
                    let role = Role::parse(args.get("role").and_then(Value::as_str).unwrap_or("member"))?;
                    let endpoint = online()?;
                    // Wait briefly for a relay, so the link also works from other networks.
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), endpoint.online()).await;
                    let link = teams.invite(s("team")?, role, endpoint.addr())?;
                    json!({"link": link.encode(), "svg": link.qr_svg()?, "expires_at": link.grant.expires_at, "role": role})
                }
                "teams_join" => {
                    let link = Link::decode(s("link")?)?;
                    let report = teams.join(online()?, &link, s("member_name")?).await?;
                    json!({"team": teams.view(&link.team)?, "report": report})
                }
                "teams_remove" => json!({"team": teams.remove(s("team")?, s("member")?)?}),
                "teams_role" => json!({"team": teams.set_role(s("team")?, s("member")?, Role::parse(s("role")?)?)?}),
                "teams_rename" => json!({"team": teams.rename(s("team")?, s("name")?)?}),
                "teams_leave" => json!({"team": teams.leave(s("team")?)?}),
                "teams_forget" => {
                    teams.forget(s("team")?)?;
                    json!({"forgot": s("team")?})
                }
                "teams_backup_set" => {
                    let team = s("team")?;
                    let dir = args.get("dir").and_then(Value::as_str).filter(|d| !d.trim().is_empty());
                    teams.set_backup(team, dir.map(std::path::Path::new))?;
                    if dir.is_some() {
                        teams.backup(team, true)?;
                    }
                    json!({"team": teams.view(team)?})
                }
                "teams_backup_now" => {
                    let file = teams.backup(s("team")?, true)?;
                    json!({"file": file, "team": teams.view(s("team")?)?})
                }
                "teams_recovery_key" => json!({"key": teams.recovery_key(s("team")?)?}),
                "teams_restore" => {
                    let member_name = args.get("member_name").and_then(Value::as_str).unwrap_or("");
                    let report = teams.restore(std::path::Path::new(s("path")?), s("key")?, member_name)?;
                    json!({"report": report, "team": teams.view(&report.team)?})
                }
                "teams_sync" => {
                    let endpoint = online()?;
                    let results = match args.get("team").and_then(Value::as_str) {
                        Some(t) => teams
                            .sync_team(endpoint, t)
                            .await?
                            .into_iter()
                            .map(|(p, r)| (t.to_string(), p, r))
                            .collect(),
                        None => teams.sync_all(endpoint).await?,
                    };
                    results_json(&results)
                }
                other => anyhow::bail!("unknown command {other:?}"),
            })
        }
        .await,
    )
}

/// JSON for sync results, as the CLI and UI show them.
pub fn results_json(results: &[(String, String, Result<SyncReport>)]) -> Value {
    json!({"results": results
        .iter()
        .map(|(team, peer, r)| match r {
            Ok(rep) => json!({"team": team, "peer": peer, "ok": true, "report": rep}),
            Err(e) => json!({"team": team, "peer": peer, "ok": false, "error": format!("{e:#}")}),
        })
        .collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use cs_memory::{Episode, Kind, Ledger, Space, ledger::Origin};

    #[tokio::test]
    async fn says_how_many_would_be_shared_and_shares_none() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = dir.path().join("ledger.db");
        let teams = Teams::open(dir.path(), ledger.clone()).unwrap();
        let team = teams.create("Shop", "Alice").unwrap().id;
        let e = Episode::new("me", Space::Private, Kind::Worked, Some("shop".into()), "npm test");
        Ledger::open(&ledger).unwrap().insert(&e, Origin::Local, None).unwrap();

        let r = dispatch(Some(&teams), None, "teams_shareable", &json!({"team": team})).await.unwrap().unwrap();
        assert_eq!(r, json!({"count": 1}));
        assert_eq!(Ledger::open(&ledger).unwrap().count(Some(Space::Team)).unwrap(), 0);
        // Which way to switch must be said.
        assert!(dispatch(Some(&teams), None, "teams_auto_share", &json!({})).await.unwrap().is_err());
    }
}
