//! `pf agent`: pick what Commonshell agent sessions do (see `pf_memory::features`).

use anyhow::Result;
use clap::Subcommand;
use pf_memory::{Config, Feature, features};

#[derive(Subcommand)]
pub enum AgentAction {
    /// Show each feature and whether it is on
    List {
        #[arg(long)]
        json: bool,
    },
    /// Turn features on
    On {
        #[arg(required = true)]
        features: Vec<String>,
    },
    /// Turn features off
    Off {
        #[arg(required = true)]
        features: Vec<String>,
    },
}

pub fn run(action: Option<AgentAction>) -> Result<()> {
    let action = action.unwrap_or(AgentAction::List { json: false });
    let (names, on) = match action {
        AgentAction::List { json } => return list(&Config::load()?, json),
        AgentAction::On { features } => (features, true),
        AgentAction::Off { features } => (features, false),
    };
    let picked = names
        .iter()
        .map(|n| Feature::parse(n))
        .collect::<Result<Vec<_>>>()?;
    let cfg = Config::load()?;
    let changes: Vec<(Feature, bool)> = picked.iter().map(|f| (*f, on)).collect();
    features::save(&cfg.env_file, &changes)?;
    for f in picked {
        if std::env::var_os(f.key()).is_some() {
            eprintln!(
                "note: {} is set in this shell's environment, which overrides the saved setting here",
                f.key()
            );
        }
    }
    list(&Config::load()?, false)
}

fn list(cfg: &Config, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(&cfg.features.to_json())?);
        return Ok(());
    }
    for f in Feature::ALL {
        let state = if cfg.features.on(f) { "on " } else { "off" };
        println!("{state}  {:<13} {}", f.name(), f.describe());
    }
    println!(
        "\nSaved in {}. Change with `pf agent on|off <feature>...`; \
         set PF_AGENT_<FEATURE>=on|off to override for one launch.",
        cfg.env_file.display()
    );
    Ok(())
}
