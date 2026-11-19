//! Find or fetch a WebDriver server and start it.
//!
//! Order: `test.webdriver_url` from config (Selenium Grid, Appium, ...), then
//! `chromedriver` on PATH, then a chromedriver previously downloaded into
//! `~/.commonshell/drivers`, then a download from Chrome for Testing that
//! matches the installed Chrome.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::config::{self, TestConfig};

const CFT_KNOWN_GOOD: &str =
    "https://googlechromelabs.github.io/chrome-for-testing/known-good-versions-with-downloads.json";
const CFT_LATEST_PATCH: &str =
    "https://googlechromelabs.github.io/chrome-for-testing/latest-patch-versions-per-build-with-downloads.json";

/// A running WebDriver server; stops the process (if we started it) on drop.
pub struct Driver {
    pub url: String,
    pub browser: String,
    child: Option<Child>,
}

impl Drop for Driver {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Stop chromedrivers from our `drivers` folder whose parent is gone (an app
/// or `cs test` that was killed), and the browsers they started; and the
/// shared browser's Chrome, by its profile, if its chromedriver went first.
/// A run's own Chrome left behind the same way (a WebDriver Chrome in a
/// temporary profile) goes too: macOS hands clicked links to any running
/// Google Chrome, so a hidden one swallows the person's links.
pub async fn stop_orphans() {
    #[cfg(unix)]
    {
        let Ok(data) = config::data_dir() else { return };
        let drivers = data.join("drivers").to_string_lossy().into_owned();
        let profile = format!("--user-data-dir={}", data.join("browser-profile").display());
        let Ok(out) = Command::new("ps").args(["-axo", "pid=,ppid=,command="]).output() else { return };
        let http = reqwest::Client::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut fields = line.split_whitespace();
            let (Some(pid), Some("1")) = (fields.next(), fields.next()) else { continue };
            let args: Vec<&str> = fields.collect();
            let driver = args.first().is_some_and(|exe| exe.starts_with(&drivers));
            // The profile's path may hold spaces: match the whole command line.
            let browser = line.contains(&profile)
                || (line.contains("--test-type=webdriver") && line.contains("org.chromium.Chromium.scoped_dir"));
            if !driver && !browser {
                continue;
            }
            // Asked to shut down, chromedriver quits the browsers it started.
            if let Some(port) = args.iter().find_map(|a| a.strip_prefix("--port=")).filter(|_| driver) {
                let _ = http.get(format!("http://127.0.0.1:{port}/shutdown")).timeout(Duration::from_secs(3)).send().await;
            }
            let _ = Command::new("kill").arg(pid).status();
        }
    }
}

pub async fn start(cfg: &TestConfig) -> Result<Driver> {
    if let Some(url) = &cfg.webdriver_url {
        return Ok(Driver { url: url.clone(), browser: cfg.browser.clone(), child: None });
    }
    if cfg.browser != "chrome" {
        bail!("only chrome is managed automatically; for {} set test.webdriver_url to a running driver", cfg.browser);
    }
    // Browsers earlier runs left behind would take the person's clicked links.
    stop_orphans().await;
    let exe = match which("chromedriver") {
        Some(p) => p,
        None => ensure_chromedriver().await?,
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let child = Command::new(&exe)
        .arg(format!("--port={port}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", exe.display()))?;
    let driver = Driver { url: format!("http://127.0.0.1:{port}"), browser: "chrome".into(), child: Some(child) };

    let http = reqwest::Client::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(r) = http.get(format!("{}/status", driver.url)).send().await
            && r.status().is_success()
        {
            return Ok(driver);
        }
        if Instant::now() > deadline {
            bail!("chromedriver did not start within 15 s");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Capabilities for a new session: config overrides win, otherwise headless Chrome.
/// A phone-sized viewport for testing the mobile web (an iPhone-class
/// screen; Chrome emulates touch and the mobile user agent).
const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Mobile Safari/537.36";

pub fn capabilities(cfg: &TestConfig, browser: &str, headed: bool, mobile: bool) -> Value {
    if let Some(caps) = &cfg.capabilities {
        return caps.clone();
    }
    let size = if mobile { "--window-size=390,844" } else { "--window-size=1280,900" };
    let mut args = vec![size.to_string(), "--disable-search-engine-choice-screen".to_string()];
    if !headed {
        args.push("--headless=new".into());
    }
    let mut chrome = serde_json::json!({"args": args});
    if mobile {
        chrome["mobileEmulation"] = serde_json::json!({
            "deviceMetrics": {"width": 390, "height": 844, "pixelRatio": 2.0, "touch": true, "mobile": true},
            "userAgent": MOBILE_UA,
        });
    }
    serde_json::json!({
        "browserName": browser,
        "goog:chromeOptions": chrome,
        "goog:loggingPrefs": {"browser": "ALL"},
        "unhandledPromptBehavior": "dismiss and notify",
    })
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join(name)).find(|p| p.is_file())
}

fn chrome_version() -> Result<String> {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
    } else {
        &["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]
    };
    for exe in candidates {
        if let Ok(out) = Command::new(exe).arg("--version").output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(v) = text.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())) {
                return Ok(v.to_string());
            }
        }
    }
    bail!("Google Chrome not found; install it or set test.webdriver_url to a running WebDriver server")
}

fn platform() -> Result<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "mac-arm64",
        ("macos", "x86_64") => "mac-x64",
        ("linux", "x86_64") => "linux64",
        ("windows", "x86_64") => "win64",
        (os, arch) => bail!("no chromedriver download for {os}/{arch}; set test.webdriver_url"),
    })
}

fn download_url(entry: &Value, platform: &str) -> Option<String> {
    entry["downloads"]["chromedriver"].as_array()?.iter().find(|d| d["platform"] == platform)?["url"]
        .as_str()
        .map(String::from)
}

async fn ensure_chromedriver() -> Result<PathBuf> {
    let version = chrome_version()?;
    let platform = platform()?;
    // COMMONSHELL_DRIVERS lets several data directories (e.g. tests) share downloads.
    let root = match std::env::var_os("COMMONSHELL_DRIVERS") {
        Some(d) => PathBuf::from(d),
        None => config::data_dir()?.join("drivers"),
    };
    let dir = root.join(format!("chromedriver-{version}"));
    let exe = dir.join(format!("chromedriver-{platform}")).join("chromedriver");
    if exe.is_file() {
        return Ok(exe);
    }

    eprintln!("Downloading chromedriver {version} for {platform}…");
    let http = reqwest::Client::builder().timeout(Duration::from_secs(300)).build()?;
    let known: Value = http.get(CFT_KNOWN_GOOD).send().await?.error_for_status()?.json().await?;
    let exact = known["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| v["version"] == version.as_str())
        .and_then(|v| download_url(v, platform));
    let url = match exact {
        Some(u) => u,
        None => {
            // Same build, latest patch (e.g. 157.0.8103.x).
            let build = version.rsplitn(2, '.').nth(1).unwrap_or(&version).to_string();
            let latest: Value = http.get(CFT_LATEST_PATCH).send().await?.error_for_status()?.json().await?;
            download_url(&latest["builds"][&build], platform)
                .with_context(|| format!("no chromedriver published for Chrome {version}"))?
        }
    };
    let zip = http.get(&url).send().await?.error_for_status()?.bytes().await?;
    std::fs::create_dir_all(&dir)?;
    let zip_path = dir.join("chromedriver.zip");
    std::fs::write(&zip_path, &zip)?;
    let status = Command::new("unzip")
        .arg("-o")
        .arg("-q")
        .arg(&zip_path)
        .arg("-d")
        .arg(&dir)
        .status()
        .context("running unzip")?;
    if !status.success() {
        bail!("unzipping chromedriver failed");
    }
    std::fs::remove_file(&zip_path).ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(exe)
}
