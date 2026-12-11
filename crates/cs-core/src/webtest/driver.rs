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
    let profile = format!("--user-data-dir={}", data.join("browser-profile").display());
    let http = reqwest::Client::new();
    for (pid, line) in orphans() {
        // The command line may quote the program and hold spaces: match it whole.
        let exe = line.trim_start_matches('"');
        let driver = if cfg!(windows) {
            exe.to_lowercase().starts_with(&drivers.to_lowercase())
        } else {
            exe.starts_with(&drivers)
        };
        let browser = line.contains(&profile)
            || (line.contains("--test-type=webdriver")
                && (line.contains("org.chromium.Chromium.scoped_dir")
                    || (cfg!(windows) && line.contains("scoped_dir"))));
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
///
/// Uses Win32 `CreateToolhelp32Snapshot` + `GetProcessTimes` first so the
/// common case (no orphaned Chrome/chromedriver) finishes in <1 ms without
/// spawning PowerShell/WMI, and only queries command lines for candidate PIDs.
#[cfg(windows)]
fn orphans() -> Vec<(u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut procs = Vec::new();
    // SAFETY: snapshot handle closed before returning; entry dwSize set as required.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            procs.push((
                e.th32ProcessID,
                e.th32ParentProcessID,
                String::from_utf16_lossy(&e.szExeFile[..len]),
            ));
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }

    let created = |pid: u32| -> Option<u64> {
        // SAFETY: handle is checked for null and closed before returning.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let (mut c, mut ex, mut k, mut u) = (zero, zero, zero, zero);
            let ok = GetProcessTimes(h, &mut c, &mut ex, &mut k, &mut u) != 0;
            CloseHandle(h);
            ok.then(|| ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64)
        }
    };

    let borrowed: Vec<(u32, u32, &str)> =
        procs.iter().map(|(pid, ppid, exe)| (*pid, *ppid, exe.as_str())).collect();
    let orphan_pids = windows_orphan_pids(&borrowed, created);
    if orphan_pids.is_empty() {
        return Vec::new();
    }

    let filter = orphan_pids
        .iter()
        .map(|p| format!("ProcessId={p}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let script = format!(
        "Get-CimInstance Win32_Process -Filter \"{filter}\" | ForEach-Object {{ \"{{0}}`t{{1}}\" -f $_.ProcessId, $_.CommandLine }}"
    );
    let Ok(out) = crate::platform::no_window(&mut Command::new("powershell"))
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    parse_windows_command_lines(&String::from_utf8_lossy(&out.stdout))
}

/// Candidate browser/driver processes whose parent is gone or younger (PID reused).
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_orphan_pids(procs: &[(u32, u32, &str)], created: impl Fn(u32) -> Option<u64>) -> Vec<u32> {
    let live: std::collections::HashSet<u32> = procs.iter().map(|p| p.0).collect();
    procs
        .iter()
        .filter(|(_, _, exe)| {
            exe.eq_ignore_ascii_case("chromedriver.exe") || exe.eq_ignore_ascii_case("chrome.exe")
        })
        .filter(|(pid, ppid, _)| {
            if !live.contains(ppid) {
                return true;
            }
            match (created(*pid), created(*ppid)) {
                (Some(at), Some(parent_at)) => parent_at > at,
                _ => false,
            }
        })
        .map(|(pid, _, _)| *pid)
        .collect()
}

/// Parses PowerShell `pid<TAB>command` lines returned for candidate orphan PIDs.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_windows_command_lines(text: &str) -> Vec<(u32, String)> {
    text.lines()
        .filter_map(|l| {
            let (pid, cmd) = l.split_once('\t')?;
            let cmd = cmd.trim_end_matches('\r');
            if cmd.is_empty() {
                return None;
            }
            Some((pid.parse().ok()?, cmd.to_string()))
        })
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
        let procs = [
            (10, 4, "app.exe"),
            (20, 10, "chromedriver.exe"),
            (30, 99, "chrome.exe"),
            (40, 50, "CHROMEDRIVER.EXE"),
            (50, 1, "reused.exe"),
            (60, 1, "other.exe"),
        ];
        let times = std::collections::HashMap::from([(10, 100), (20, 200), (30, 300), (40, 400), (50, 500)]);
        let pids = super::windows_orphan_pids(&procs, |p| times.get(&p).copied());
        // 20's parent 10 is alive and older; 10/50/60 aren't Chrome or chromedriver;
        // 30's parent 99 is gone; 40's parent 50 started after 40 (PID reused).
        assert_eq!(pids, vec![30, 40]);

        let parsed = super::parse_windows_command_lines(
            "30\tchrome.exe --test-type=webdriver\r\n\
             40\t\"C:\\drivers\\chromedriver.exe\" --port=1\r\n\
             60\t\r\n",
        );
        assert_eq!(
            parsed,
            vec![
                (30, "chrome.exe --test-type=webdriver".to_string()),
                (40, "\"C:\\drivers\\chromedriver.exe\" --port=1".to_string()),
            ]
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
