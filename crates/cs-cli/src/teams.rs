//! `cs team`: share learnings with teammates, peer to peer. A team is a name,
//! your name in it, and an invite link per teammate (see `cs_team`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use cs_core::config::{self, Config};
use cs_sync::Node;
use cs_team::{Link, Role, TeamView, Teams};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::team::CloudAction;

#[derive(Subcommand)]
pub enum TeamAction {
    /// Create a team; you are its first admin
    Create {
        /// The team's name
        name: String,
        /// Your name in the team (default: your git user.name)
        #[arg(long = "as")]
        member_name: Option<String>,
    },
    /// Your teams and their members
    List,
    /// Make an invite link (admins only). Stays online until someone joins.
    Invite {
        #[arg(long)]
        team: Option<String>,
        /// admin or member
        #[arg(long, default_value = "member")]
        role: String,
        /// Print the link and exit (someone in the team must be online for it to work)
        #[arg(long)]
        no_wait: bool,
    },
    /// Join a team with an invite link
    Join {
        link: String,
        /// Your name in the team (default: your git user.name)
        #[arg(long = "as")]
        member_name: Option<String>,
    },
    /// Remove a member (admins only)
    Remove {
        /// Their name or id
        member: String,
        #[arg(long)]
        team: Option<String>,
    },
    /// Make a member an admin, or an admin a member (admins only)
    Role {
        /// Their name or id
        member: String,
        /// admin or member
        role: String,
        #[arg(long)]
        team: Option<String>,
    },
    /// Rename the team (admins only)
    Rename {
        name: String,
        #[arg(long)]
        team: Option<String>,
    },
    /// Leave a team (you keep what you have)
    Leave {
        #[arg(long)]
        team: Option<String>,
    },
    /// Everything learned on a project but not shared yet; personal tasks stay.
    /// Lists it; --yes shares it. With `auto_share` on, sync does this by itself
    Share {
        #[arg(long)]
        team: Option<String>,
        /// Share them now (they can't be taken back)
        #[arg(long)]
        yes: bool,
    },
    /// Sync your teams with every member now
    Sync {
        #[arg(long)]
        team: Option<String>,
    },
    /// Encrypted backup of a team's learnings to a folder (say, one iCloud Drive or Dropbox syncs)
    Backup {
        #[command(subcommand)]
        action: BackupAction,
        #[arg(long, global = true)]
        team: Option<String>,
    },
    /// Bring a team's learnings back from a backup folder with its recovery key
    Restore {
        /// The backup folder (or one .csbackup file)
        path: std::path::PathBuf,
        /// The recovery key (cskey1.…)
        #[arg(long)]
        key: String,
        /// Your name, if the team is started again here (default: your git user.name)
        #[arg(long = "as")]
        member_name: Option<String>,
    },
    /// Stay online so teammates can sync with this device
    Listen {
        /// Also sync with every member this often (seconds)
        #[arg(long, default_value_t = 300)]
        every: u64,
    },
    /// Run one Team-screen command and print its JSON result (for scripts and tests)
    #[command(hide = true)]
    Api {
        name: String,
        #[arg(default_value = "{}")]
        args: String,
    },
    /// The Worker-based team settings the team library uses
    #[command(hide = true)]
    Cloud {
        #[command(subcommand)]
        action: CloudAction,
    },
}

#[derive(Subcommand)]
pub enum BackupAction {
    /// Back up to this folder from now on (written after each change)
    On { dir: std::path::PathBuf },
    /// Stop backing up from this device
    Off,
    /// Write a snapshot now
    Now,
    /// Show the recovery key (keep it somewhere safe, apart from the backup)
    Key,
}

pub fn open_teams() -> Result<Teams> {
    Teams::open(
        &config::data_dir()?,
        cs_memory::Config::load()?.ledger_path(),
    )
}

/// This device's endpoint with the team protocol on it.
pub async fn start(teams: &Arc<Teams>) -> Result<Node> {
    let handler = teams.handler();
    let store = Arc::new(Mutex::new(crate::open_store()?));
    Node::start_with(
        store,
        &config::data_dir()?,
        &Config::load()?.sync,
        move |router, _| cs_sync::accept_compat(router, cs_team::ALPN, handler),
    )
    .await
}

/// The team once it has more than `before` members and the new one has been
/// sent everything: they are in the log before they have the learnings.
async fn joined(teams: &Teams, team: &str, before: usize) -> Result<Option<TeamView>> {
    let now = teams.view(team)?;
    if now.members.len() <= before {
        return Ok(None);
    }
    teams.finish_answering().await;
    Ok(Some(now))
}

pub async fn run(action: TeamAction) -> Result<()> {
    if let TeamAction::Cloud { action } = action {
        return crate::team::cloud(action).await;
    }
    let teams = Arc::new(open_teams()?);
    match action {
        TeamAction::Create { name, member_name } => {
            let t = teams.create(&name, &member_name_or_default(member_name)?)?;
            println!("Created {} ({}). You are its admin.", t.name, t.id);
            println!("Invite teammates with `cs team invite`.");
        }
        TeamAction::List => {
            let list = teams.list()?;
            if list.is_empty() {
                println!(
                    "You're not in a team. Create one with `cs team create <name>`, or join with a link."
                );
            }
            for t in list {
                print_team(&t);
            }
        }
        TeamAction::Invite {
            team,
            role,
            no_wait,
        } => {
            let t = pick(&teams, team.as_deref())?;
            let role = Role::parse(&role)?;
            let node = start(&teams).await?;
            let _ = tokio::time::timeout(Duration::from_secs(5), node.endpoint().online()).await;
            let link = teams.invite(&t.id, role, node.endpoint().addr())?;
            println!(
                "Invite to {} as {} (works once, for {} days):\n",
                t.name,
                role.as_str(),
                cs_team::INVITE_DAYS
            );
            println!("  {}\n", link.encode());
            println!(
                "They paste it in Commonshell → Settings → Team, or run `cs team join <link>`."
            );
            if !no_wait {
                println!(
                    "Waiting for them to join (Ctrl-C to stop; the link keeps working while a teammate is online)…"
                );
                let before = t.members.len();
                let deadline = Instant::now() + Duration::from_secs(30 * 60);
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        _ = tokio::signal::ctrl_c() => break,
                    }
                    if let Some(now) = joined(&teams, &t.id, before).await? {
                        let new = now
                            .members
                            .last()
                            .map(|m| m.name.clone())
                            .unwrap_or_default();
                        println!("✓ {new} joined {}.", now.name);
                        break;
                    }
                    if Instant::now() > deadline {
                        break;
                    }
                }
            }
            node.shutdown().await;
        }
        TeamAction::Join { link, member_name } => {
            let link = Link::decode(&link)?;
            let node = start(&teams).await?;
            let r = teams
                .join(
                    node.endpoint(),
                    &link,
                    &member_name_or_default(member_name)?,
                )
                .await;
            node.shutdown().await;
            let r = r?;
            println!(
                "✓ Joined {}: {} learning(s) received.",
                link.name, r.received
            );
        }
        TeamAction::Remove { member, team } => {
            let t = pick(&teams, team.as_deref())?;
            let m = member_id(&t, &member)?;
            print_team(&teams.remove(&t.id, &m)?);
            println!(
                "Removed. Teammates stop syncing with them as they hear of it; they keep what they already had."
            );
        }
        TeamAction::Role { member, role, team } => {
            let t = pick(&teams, team.as_deref())?;
            let m = member_id(&t, &member)?;
            print_team(&teams.set_role(&t.id, &m, Role::parse(&role)?)?);
        }
        TeamAction::Rename { name, team } => {
            let t = pick(&teams, team.as_deref())?;
            print_team(&teams.rename(&t.id, &name)?);
        }
        TeamAction::Leave { team } => {
            let t = pick(&teams, team.as_deref())?;
            teams.leave(&t.id)?;
            println!(
                "You left {}. Teammates learn of it when they next sync.",
                t.name
            );
        }
        TeamAction::Share { team, yes } => {
            let t = pick(&teams, team.as_deref())?;
            let plan = teams.shareable(&t.id)?;
            if !yes {
                for (_, e) in &plan.share {
                    println!("[{}] {}: {}", e.kind.as_str(), e.project.as_deref().unwrap_or("-"), e.full_text());
                }
            }
            for (why, n) in &plan.keep {
                println!("{n:>5} stay private: {why}");
            }
            if yes {
                println!("{:>5} shared with {}; they go out with the next sync.", teams.share(&t.id)?, t.name);
            } else {
                println!("{:>5} to share with {}: with --yes (they can't be taken back), or by themselves while `auto_share` is on.", plan.share.len(), t.name);
            }
        }
        TeamAction::Sync { team } => {
            let node = start(&teams).await?;
            let results = match team {
                Some(w) => {
                    let t = pick(&teams, Some(&w))?;
                    teams
                        .sync_team(node.endpoint(), &t.id)
                        .await?
                        .into_iter()
                        .map(|(p, r)| (t.id.clone(), p, r))
                        .collect()
                }
                None => teams.sync_all(node.endpoint()).await?,
            };
            node.shutdown().await;
            if results.is_empty() {
                println!("No teammates to sync with yet.");
            }
            for (team, peer, r) in results {
                let v = teams.view(&team)?;
                let who = v
                    .members
                    .iter()
                    .find(|m| m.id == peer)
                    .map_or(peer.clone(), |m| m.name.clone());
                match r {
                    Ok(r) => println!(
                        "✓ {who} ({}): {} received, {} sent",
                        v.name, r.received, r.sent
                    ),
                    Err(e) => println!("✗ {who} ({}): {e:#}", v.name),
                }
            }
        }
        TeamAction::Backup { action, team } => {
            let t = pick(&teams, team.as_deref())?;
            match action {
                BackupAction::On { dir } => {
                    teams.set_backup(&t.id, Some(&dir))?;
                    let file = teams.backup(&t.id, true)?;
                    println!(
                        "Backing up {} to {} (encrypted on this Mac).",
                        t.name,
                        dir.display()
                    );
                    if let Some(f) = file {
                        println!("First snapshot: {}", f.display());
                    }
                    println!("Keep the recovery key apart from the backup: `cs team backup key`.");
                }
                BackupAction::Off => {
                    teams.set_backup(&t.id, None)?;
                    println!(
                        "Backup is off for {} on this device; snapshots already written stay.",
                        t.name
                    );
                }
                BackupAction::Now => match teams.backup(&t.id, true)? {
                    Some(f) => println!("Wrote {}", f.display()),
                    None => println!("Nothing to write."),
                },
                BackupAction::Key => println!("{}", teams.recovery_key(&t.id)?),
            }
        }
        TeamAction::Restore {
            path,
            key,
            member_name,
        } => {
            let name = member_name_or_default(member_name)?;
            let r = teams.restore(&path, &key, &name)?;
            let v = teams.view(&r.team)?;
            if r.new_team {
                println!(
                    "Restored {} learning(s) into a new team {} with you as its admin. Invite your teammates again.",
                    r.learnings, v.name
                );
            } else {
                println!("Restored {} learning(s) into {}.", r.learnings, v.name);
            }
        }
        TeamAction::Listen { every } => {
            let node = start(&teams).await?;
            println!("Listening for teammates as {}. Ctrl-C to stop.", teams.id());
            let _auto =
                teams.spawn_auto_sync(node.endpoint().clone(), Duration::from_secs(every.max(10)));
            tokio::signal::ctrl_c().await?;
            node.shutdown().await;
        }
        TeamAction::Api { name, args } => {
            let args: Value = serde_json::from_str(&args).context("args must be JSON")?;
            if name.starts_with("teams_") {
                // Only these reach other devices.
                let node = match name.as_str() {
                    "teams_invite" | "teams_join" | "teams_sync" => Some(start(&teams).await?),
                    _ => None,
                };
                let r = cs_team::api::dispatch(
                    Some(&teams),
                    node.as_ref().map(Node::endpoint),
                    &name,
                    &args,
                )
                .await
                .context("not a team command")?;
                if let Some(node) = node {
                    node.shutdown().await;
                }
                println!("{}", r?);
            } else {
                // The Worker-based commands.
                let v =
                    tokio::task::spawn_blocking(move || cs_library::api::dispatch(&name, &args))
                        .await??;
                println!("{v}");
            }
        }
        TeamAction::Cloud { .. } => unreachable!("handled above"),
    }
    Ok(())
}

/// Let `cs_library` fetch files from teammates: on first need, this device's
/// endpoint starts, asks the members who have the file, and stops. Library
/// calls run on blocking threads (`spawn_blocking`), so waiting here is fine.
pub fn install_library_fetcher() {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    cs_library::Library::set_fetcher(move |sha| {
        let sha = sha.to_string();
        handle.block_on(async move {
            let teams = Arc::new(open_teams()?);
            let node = start(&teams).await?;
            let r = teams.fetch_blob(node.endpoint(), &sha).await;
            node.shutdown().await;
            r
        })
    });
}

/// A team name or id as the id, for commands that take `--team`.
pub fn team_id(which: Option<&str>) -> Result<Option<String>> {
    match which {
        Some(w) => open_teams()?.team_for_learning(Some(w)),
        None => Ok(None),
    }
}

/// For a learning being recorded in `space`: the team it goes to (`which`,
/// or the only team you're in), and what to tell the user about sharing.
pub fn team_for_learning(
    space: cs_memory::Space,
    which: Option<&str>,
) -> Result<(Option<String>, String)> {
    if space != cs_memory::Space::Team {
        return Ok((None, "private: stays on this machine".into()));
    }
    let teams = open_teams()?;
    Ok(match teams.team_for_learning(which)? {
        Some(id) => {
            let name = teams.view(&id)?.name;
            (
                Some(id),
                format!(
                    "shared with {name}, peer to peer, when this device next syncs with a teammate"
                ),
            )
        }
        None => (
            None,
            "kept for your team: shared once you create or join one".into(),
        ),
    })
}

/// Before recording a learning: the space it goes in, its team, and a line on
/// where it goes. `space` is `None` when whoever records it didn't say: it is
/// private, and team sync shares it only with `auto_share` on, unless it is from a personal task. One said to be private never is.
pub fn route(
    cfg: &cs_memory::Config,
    ledger: &cs_memory::Ledger,
    space: Option<cs_memory::Space>,
    team: Option<&str>,
    text: &str,
) -> Result<(cs_memory::Space, Option<String>, String)> {
    if let Ok(cwd) = std::env::current_dir() {
        cs_memory::projects::saw(ledger, &cwd)?;
    }
    let to = space.unwrap_or(cs_memory::Space::Private);
    if space == Some(cs_memory::Space::Private) {
        cs_memory::share::keep_private(ledger, text)?;
    }
    let (team, mut sync) = team_for_learning(to, team)?;
    if space.is_none() && cfg.features.on(cs_memory::Feature::AutoShare) {
        sync = "syncs with your team, unless it is from a personal task (home folder or agent task) or you are in no team".into();
    }
    Ok((to, team, sync))
}

/// The team a command is about: `which` (a name or id), or the only one.
fn pick(teams: &Teams, which: Option<&str>) -> Result<TeamView> {
    match teams.team_for_learning(which)? {
        Some(id) => teams.view(&id),
        None => bail!(
            "you're not in a team. Create one with `cs team create <name>`, or join with a link."
        ),
    }
}

fn member_id(team: &TeamView, who: &str) -> Result<String> {
    let found: Vec<_> = team
        .members
        .iter()
        .filter(|m| m.id == who || m.name.eq_ignore_ascii_case(who))
        .collect();
    match found.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => bail!("no member called {who} in {}", team.name),
        _ => bail!("several members are called {who}; use their id (see `cs team list`)"),
    }
}

/// `--as`, or your git name, or your login name.
fn member_name_or_default(given: Option<String>) -> Result<String> {
    if let Some(n) = given.filter(|n| !n.trim().is_empty()) {
        return Ok(n);
    }
    let git = cs_core::platform::no_window(&mut std::process::Command::new("git"))
        .args(["config", "--global", "user.name"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    git.or_else(|| std::env::var("USER").ok())
        .context("say what your teammates should call you with --as <name>")
}

fn print_team(t: &TeamView) {
    let me = match t.role {
        Some(r) => r.as_str(),
        None => "you left or were removed",
    };
    println!("{} ({me})  {}", t.name, t.id);
    for m in &t.members {
        let status = if m.this_device {
            "you".to_string()
        } else if let Some(e) = &m.last_error {
            format!("last sync failed: {e}")
        } else {
            m.last_sync_at
                .as_deref()
                .map_or("never synced".into(), |at| format!("synced {at}"))
        };
        println!("  {:<20} {:<7} {}", m.name, m.role.as_str(), status);
    }
}

#[cfg(test)]
mod tests {
    use cs_core::config::SyncConfig;
    use cs_core::store::Store;
    use cs_memory::{Feature, Ledger, Space};
    use cs_sync::{connect_compat, read_frame, write_frame};

    use super::*;

    async fn device(home: &std::path::Path) -> (Arc<Teams>, Node) {
        let teams = Arc::new(Teams::open(home, home.join("ledger.db")).unwrap());
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let cfg = SyncConfig {
            relay: false,
            ..Default::default()
        };
        let handler = teams.handler();
        let node = Node::start_with(store, home, &cfg, move |router, _| {
            cs_sync::accept_compat(router, cs_team::ALPN, handler)
        })
        .await
        .unwrap();
        (teams, node)
    }

    /// `cs team invite` exits once someone has joined, so `joined` must not
    /// say so while they are still being sent the learnings.
    #[tokio::test(flavor = "multi_thread")]
    async fn joined_waits_until_the_new_member_has_been_answered() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (alice, alice_node) = device(a.path()).await;
        let (bob, bob_node) = device(b.path()).await;
        let t = alice.create("Payments", "Alice").unwrap().id;
        assert!(joined(&alice, &t, 1).await.unwrap().is_none(), "only Alice");
        let link = alice
            .invite(&t, Role::Member, alice_node.endpoint().addr())
            .unwrap();
        bob.join(bob_node.endpoint(), &link, "Bob").await.unwrap();

        // Bob is in the log, and in the middle of a session.
        let conn = connect_compat(
            bob_node.endpoint(),
            alice_node.endpoint().addr(),
            cs_team::ALPN,
        )
        .await
        .unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let ask = serde_json::json!({ "team": t }).to_string();
        write_frame(&mut send, ask.as_bytes()).await.unwrap();
        read_frame(&mut recv).await.unwrap();
        let wait = Duration::from_millis(300);
        assert!(
            tokio::time::timeout(wait, joined(&alice, &t, 1))
                .await
                .is_err(),
            "still answering Bob"
        );

        conn.close(0u32.into(), b"done");
        let now = tokio::time::timeout(Duration::from_secs(20), joined(&alice, &t, 1))
            .await
            .expect("nobody left to answer")
            .unwrap()
            .unwrap();
        assert_eq!(now.members.last().unwrap().name, "Bob");
    }

    #[test]
    fn a_learning_without_a_space_stays_private_and_says_when_it_syncs() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        let mut cfg = cs_memory::Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let (space, team, sync) = route(&cfg, &ledger, None, None, "x").unwrap();
        assert_eq!((space, team), (Space::Private, None));
        assert!(!sync.contains("syncs with your team"), "{sync}");

        cfg.features.set(Feature::AutoShare, true);
        let (space, _, sync) = route(&cfg, &ledger, None, None, "x").unwrap();
        assert_eq!(space, Space::Private);
        assert!(sync.contains("syncs with your team"), "{sync}");
    }
}
