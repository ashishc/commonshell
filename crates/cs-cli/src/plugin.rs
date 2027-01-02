//! `cs plugin`: optional add-ons for the desktop app (Tools → Plugins), such
//! as the Video Editor. None is installed by default.

use anyhow::Result;
use clap::Subcommand;
use cs_core::plugins;

#[derive(Subcommand)]
pub enum PluginAction {
    /// Plugins in the catalog and the ones installed
    List,
    /// Install a plugin from the catalog by id, or from a folder with a plugin.json
    Install {
        /// A catalog id (e.g. commonshell-video-editor) or a folder
        source: String,
    },
    /// Work on a plugin: install it from its folder, then again each time a file there
    /// changes. An open Video Editor (or any plugin) reloads in the app by itself.
    Dev {
        /// The plugin's folder (with its plugin.json)
        folder: String,
    },
    /// Uninstall a plugin (what it saved is kept unless --purge)
    Remove {
        id: String,
        /// Also delete what the plugin saved
        #[arg(long)]
        purge: bool,
    },
}

pub fn run(action: PluginAction) -> Result<()> {
    match action {
        PluginAction::List => {
            for p in plugins::list()? {
                let state = match (&p.installed, p.update) {
                    (Some(v), true) => format!("installed {v}, update available"),
                    (Some(v), false) => format!("installed {v}"),
                    (None, _) => "not installed".into(),
                };
                println!("{} ({}) · {state}\n  {}", p.manifest.name, p.manifest.id, p.manifest.description);
            }
        }
        PluginAction::Install { source } => {
            let m = plugins::install(&source)?;
            println!("Installed {} {} ({}). Open it from Tools in the Commonshell app.", m.name, m.version, m.id);
        }
        PluginAction::Dev { folder } => dev(&folder)?,
        PluginAction::Remove { id, purge } => {
            plugins::remove(&id, purge)?;
            let data = plugins::plugin_data_dir(&id)?;
            if purge {
                println!("Removed {id} and what it saved.");
            } else {
                println!("Removed {id}. What it saved is still in {}", data.display());
            }
        }
    }
    Ok(())
}

/// `cs plugin dev`: install, then reinstall on every change, until Ctrl-C.
fn dev(folder: &str) -> Result<()> {
    let dir = std::path::Path::new(folder);
    let m = plugins::install(folder)?;
    println!("Installed {} {} from {}. Watching it: save a file and the open plugin reloads. Ctrl-C to stop.", m.name, m.version, dir.display());
    let mut last = plugins::fingerprint(dir);
    let mut settling = None;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let now = plugins::fingerprint(dir);
        if now == last {
            settling = None;
            continue;
        }
        // Wait for one quiet look, so an editor's save (or a build) has finished writing.
        if settling != Some(now) {
            settling = Some(now);
            continue;
        }
        settling = None;
        last = now;
        match plugins::install(folder) {
            Ok(m) => println!("{} Reinstalled {} {}", chrono::Local::now().format("%H:%M:%S"), m.name, m.version),
            Err(e) => eprintln!("{} Not installed: {e:#}", chrono::Local::now().format("%H:%M:%S")),
        }
    }
}
