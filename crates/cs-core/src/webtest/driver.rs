//! Find or fetch a WebDriver server and start it.
//!
//! Order: `test.webdriver_url` from config (Selenium Grid, Appium, ...), then
//! `chromedriver` on PATH, then a chromedriver previously downloaded into
//! `~/.commonshell/drivers`, then a download from Chrome for Testing that
//! matches the installed Chrome.

use std::path::PathBuf;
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
    let Ok(data) = config::data_dir() else { return };
    let drivers = data.join("drivers").to_string_lossy().into_owned();
    let profile = data.join("browser-profile").to_string_lossy().into_owned();
    let http = reqwest::Client::new();
    for (pid, line) in orphans() {
        let (driver, browser) = classify_orphan(&line, &drivers, &profile, cfg!(windows));
        if !driver && !browser {
            continue;
        }
        // Asked to shut down, chromedriver quits the browsers it started.
        if let Some(port) = line.split_whitespace().find_map(|a| a.strip_prefix("--port=")).filter(|_| driver) {
            let _ = http.get(format!("http://127.0.0.1:{port}/shutdown")).timeout(Duration::from_secs(3)).send().await;
        }
        crate::platform::kill_pid(pid);
    }
}

fn classify_orphan(line: &str, drivers: &str, profile: &str, windows: bool) -> (bool, bool) {
    // The command line may quote the program and hold spaces: match it whole.
    let exe = line.trim_start_matches('"');
    let norm = |s: &str| s.replace('\\', "/").to_ascii_lowercase();
    let driver = if windows {
        norm(exe).starts_with(&norm(drivers))
    } else {
        exe.starts_with(drivers)
    };
    let profile_match = if windows {
        let l = norm(line);
        let p = norm(profile);
        l.contains(&format!("--user-data-dir={p}")) || l.contains(&format!("--user-data-dir=\"{p}\""))
    } else {
        line.contains(&format!("--user-data-dir={profile}"))
    };
    let browser = profile_match
        || (line.contains("--test-type=webdriver")
            && (line.contains("org.chromium.Chromium.scoped_dir")
                || (windows && line.contains("scoped_dir"))));
    (driver, browser)
}

/// Processes whose parent has gone, as (pid, command line).
#[cfg(unix)]
fn orphans() -> Vec<(u32, String)> {
    // An orphan is handed to launchd/init, pid 1.
    let Ok(out) = Command::new("ps").args(["-axo", "pid=,ppid=,command="]).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (pid, rest) = line.split_once(char::is_whitespace)?;
            let (ppid, command) = rest.trim_start().split_once(char::is_whitespace)?;
            if ppid != "1" {
                return None;
            }
            Some((pid.parse().ok()?, command.trim_start().to_string()))
        })
        .collect()
}

/// Processes whose parent has gone, as (pid, command line). Windows hands
/// orphans to no one and reuses ids, so a parent counts as gone when no
/// process has its id or the one that has it started later than the child.
#[cfg(windows)]
fn orphans() -> Vec<(u32, String)> {
    let script = "Get-CimInstance Win32_Process | ForEach-Object { \"{0}`t{1}`t{2}`t{3}\" -f $_.ProcessId, \
                  $_.ParentProcessId, $_.CreationDate.ToFileTimeUtc(), $_.CommandLine }";
    let Ok(out) = crate::platform::no_window(&mut Command::new("powershell"))
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
    else {
        return Vec::new();
    };
    parse_windows_processes(&String::from_utf8_lossy(&out.stdout))
}

/// The orphans in PowerShell's `pid<TAB>ppid<TAB>started<TAB>command` lines.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_windows_processes(text: &str) -> Vec<(u32, String)> {
    let procs: Vec<(u32, u32, u64, &str)> = text
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\t');
            Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next().unwrap_or("")))
        })
        .collect();
    let started: std::collections::HashMap<u32, u64> = procs.iter().map(|p| (p.0, p.2)).collect();
    procs
        .iter()
        .filter(|(_, ppid, at, command)| {
            !command.is_empty() && started.get(ppid).is_none_or(|parent_at| parent_at > at)
        })
        .map(|(pid, _, _, command)| (*pid, command.to_string()))
        .collect()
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
    let child = crate::platform::no_window(&mut Command::new(&exe))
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
        // Headless Chrome on display-less macOS VMs treats windows and newly
        // opened tabs as occluded/backgrounded, throttling compositor frames
        // and stalling Page.captureScreenshot and new-tab activation.
        args.push("--disable-background-timer-throttling".into());
        args.push("--disable-backgrounding-occluded-windows".into());
        args.push("--disable-renderer-backgrounding".into());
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
    crate::platform::find_program(name, &std::env::var_os("PATH")?)
}

fn chrome_version() -> Result<String> {
    // Windows' chrome.exe opens a window rather than print its version, but its
    // install folder holds one folder per version (`Application\142.0.7444.60`).
    #[cfg(windows)]
    {
        let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
        for root in roots.iter().filter_map(std::env::var_os) {
            let app = std::path::Path::new(&root).join(r"Google\Chrome\Application");
            let Ok(entries) = std::fs::read_dir(&app) else { continue };
            let mut versions: Vec<Vec<u32>> = entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|n| n.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>())
                .filter(|v| v.len() == 4)
                .collect();
            versions.sort();
            if let Some(v) = versions.last() {
                return Ok(v.iter().map(u32::to_string).collect::<Vec<_>>().join("."));
            }
        }
    }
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
    let exe =
        dir.join(format!("chromedriver-{platform}")).join(format!("chromedriver{}", std::env::consts::EXE_SUFFIX));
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
    // Windows 10 and later ship bsdtar, which reads zip files.
    let status = if cfg!(windows) {
        crate::platform::no_window(Command::new("tar").arg("-xf").arg(&zip_path).arg("-C").arg(&dir)).status()
    } else {
        Command::new("unzip").arg("-o").arg("-q").arg(&zip_path).arg("-d").arg(&dir).status()
    }
    .context("unpacking chromedriver")?;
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_windows_process_is_an_orphan_when_its_parent_is_gone_or_newer() {
        let text = "10\t4\t100\tC:\\app.exe\r\n\
                    20\t10\t200\t\"C:\\drivers\\chromedriver.exe\" --port=1\r\n\
                    30\t99\t300\tchrome.exe --test-type=webdriver\r\n\
                    40\t50\t400\tlost.exe\r\n\
                    50\t1\t500\treused.exe\r\n\
                    60\t1\t600\t\r\n";
        let pids: Vec<u32> = super::parse_windows_processes(text).iter().map(|p| p.0).collect();
        // 20's parent 10 is alive and older. The rest have no living, older
        // parent (4, 99 and 1 aren't listed; 50 started after 40); 60 has no
        // command line to judge, so it's left alone.
        assert_eq!(pids, vec![10, 30, 40, 50]);
    }

    #[test]
    fn windows_orphan_matching_normalizes_slashes_and_quotes() {
        let drivers = r"C:/Users/me/home\drivers";
        let profile = r"C:/Users/me/home\browser-profile";
        assert_eq!(
            super::classify_orphan(
                r#""C:\Users\me\home\drivers\stale\chromedriver.exe" --port=9999"#,
                drivers,
                profile,
                true,
            ),
            (true, false)
        );
        assert_eq!(
            super::classify_orphan(
                r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --headless=new --user-data-dir="C:\Users\me\home\browser-profile""#,
                drivers,
                profile,
                true,
            ),
            (false, true)
        );
    }

    #[test]
    fn headless_capabilities_disable_background_throttling() {
        let cfg = crate::config::TestConfig::default();
        let headless = super::capabilities(&cfg, "chrome", false, false);
        let args: Vec<&str> = headless["goog:chromeOptions"]["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(args.contains(&"--headless=new"));
        assert!(args.contains(&"--disable-background-timer-throttling"));
        assert!(args.contains(&"--disable-backgrounding-occluded-windows"));
        assert!(args.contains(&"--disable-renderer-backgrounding"));

        let headed = super::capabilities(&cfg, "chrome", true, false);
        let headed_args: Vec<&str> = headed["goog:chromeOptions"]["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(!headed_args.contains(&"--headless=new"));
    }
}
