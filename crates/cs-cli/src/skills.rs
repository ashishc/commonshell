//! `cs skills`: Commonshell's Agent Skills (testing from a spec, web,
//! Selenium IDE, Appium), installed where coding agents read skills. The
//! app does this at start-up; this is for using them without the app.

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Subcommand;
use cs_core::bundled_skills;

#[derive(Subcommand)]
pub enum SkillsAction {
    /// Install or update the skills in ~/.claude/skills, ~/.kiro/skills and ~/.agents/skills
    Install {
        /// Install into this skills folder only
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Also replace copies you edited and skills of the same name Commonshell didn't write
        #[arg(long)]
        force: bool,
    },
    /// The skills, and their state in each agent's skills folder
    List {
        /// Show the state in this skills folder only
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn dirs(dir: Option<PathBuf>) -> Result<Vec<PathBuf>> {
    Ok(match dir {
        Some(d) => vec![d],
        None => bundled_skills::agent_dirs(&bundled_skills::home()?),
    })
}

pub fn run(action: SkillsAction) -> Result<()> {
    match action {
        SkillsAction::Install { dir, force } => {
            let mut failed = false;
            for d in dirs(dir)? {
                match bundled_skills::install_in(&d, force) {
                    Ok(outcomes) => outcomes.iter().for_each(|o| println!("{}", o.describe())),
                    Err(e) => {
                        eprintln!("{}: {e:#}", d.display());
                        failed = true;
                    }
                }
            }
            if failed {
                bail!("some skills folders couldn't be written");
            }
        }
        SkillsAction::List { dir } => {
            let dirs = dirs(dir)?;
            for s in bundled_skills::skills() {
                println!("{} (version {})\n  {}", s.name, s.version, s.description);
                for d in &dirs {
                    let state = match bundled_skills::state(d, &s) {
                        Ok(state) => state.as_str().to_string(),
                        Err(e) => format!("can't read it: {e:#}"),
                    };
                    println!("  {}: {state}", d.join(s.name).display());
                }
            }
        }
    }
    Ok(())
}
