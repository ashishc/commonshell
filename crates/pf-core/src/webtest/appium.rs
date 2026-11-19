//! Running .side tests on phones through an Appium server. Appium speaks W3C
//! WebDriver, so this is only a different endpoint plus capabilities; the
//! runner itself is the same (see `runner::Mode` for what changes in a
//! native app).

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Android,
    Ios,
}

impl std::str::FromStr for Platform {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            other => bail!("unknown platform {other:?} (use android or ios)"),
        }
    }
}

impl Platform {
    pub fn name(self) -> &'static str {
        match self {
            Self::Android => "Android",
            Self::Ios => "iOS",
        }
    }

    /// The Appium driver for the platform.
    pub fn automation(self) -> &'static str {
        match self {
            Self::Android => "UiAutomator2",
            Self::Ios => "XCUITest",
        }
    }

    pub fn default_browser(self) -> &'static str {
        match self {
            Self::Android => "Chrome",
            Self::Ios => "Safari",
        }
    }
}

/// Where and what to test: `pf test --side f.side --appium <url> --platform ...`.
#[derive(Debug, Clone)]
pub struct AppiumTarget {
    /// The Appium server, e.g. `http://127.0.0.1:4723`.
    pub server: String,
    pub platform: Platform,
    /// A native app: a path or URL to an .apk/.app/.ipa/.zip, or the id of an
    /// installed app (Android package or iOS bundle id).
    pub app: Option<String>,
    /// Device or simulator name (iOS simulators need one).
    pub device: Option<String>,
    /// Mobile web in this browser (default Chrome on Android, Safari on iOS).
    pub browser: Option<String>,
}

impl AppiumTarget {
    /// The session capabilities. `extra` (from `test.capabilities` in the
    /// config) is merged on top, e.g. `appium:platformVersion` or `appium:udid`.
    pub fn capabilities(&self, extra: Option<&Value>) -> Result<Value> {
        if self.app.is_some() && self.browser.is_some() {
            bail!("give --app (a native app) or --browser (mobile web), not both");
        }
        let p = self.platform;
        let mut caps = Map::new();
        caps.insert("platformName".into(), json!(p.name()));
        caps.insert("appium:automationName".into(), json!(p.automation()));
        match &self.app {
            Some(app) if is_app_id(app) => {
                let key = if p == Platform::Android { "appium:appPackage" } else { "appium:bundleId" };
                caps.insert(key.into(), json!(app));
            }
            Some(app) => {
                // Appium resolves relative paths against its own directory.
                let abs = std::path::absolute(app).ok().filter(|_| Path::new(app).exists());
                let app = abs.map_or_else(|| app.clone(), |a| a.to_string_lossy().into_owned());
                caps.insert("appium:app".into(), json!(app));
            }
            None => {
                caps.insert("browserName".into(), json!(self.browser.as_deref().unwrap_or(p.default_browser())));
            }
        }
        if let Some(d) = &self.device {
            caps.insert("appium:deviceName".into(), json!(d));
        }
        if let Some(Value::Object(extra)) = extra {
            for (k, v) in extra {
                caps.insert(k.clone(), v.clone());
            }
        }
        Ok(Value::Object(caps))
    }
}

/// `com.example.shop` rather than a file path or URL.
fn is_app_id(app: &str) -> bool {
    let lower = app.to_ascii_lowercase();
    !app.contains('/')
        && !app.contains('\\')
        && app.contains('.')
        && ![".apk", ".aab", ".app", ".ipa", ".zip"].iter().any(|ext| lower.ends_with(ext))
        && !Path::new(app).exists()
}

/// Capabilities that start a native app on a phone (no browser): the runner
/// then uses native locators and skips page-only commands.
pub fn is_native(caps: &Value) -> bool {
    let mobile = caps["platformName"].as_str().is_some_and(|p| p.parse::<Platform>().is_ok());
    mobile && caps.get("browserName").is_none_or(|b| b.as_str().is_none_or(str::is_empty))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(platform: Platform) -> AppiumTarget {
        AppiumTarget { server: "http://127.0.0.1:4723".into(), platform, app: None, device: None, browser: None }
    }

    #[test]
    fn mobile_web_capabilities() {
        let caps = target(Platform::Android).capabilities(None).unwrap();
        assert_eq!(
            caps,
            json!({"platformName": "Android", "appium:automationName": "UiAutomator2", "browserName": "Chrome"})
        );
        assert!(!is_native(&caps));
        let ios = AppiumTarget { device: Some("iPhone 17".into()), ..target(Platform::Ios) };
        let caps = ios.capabilities(None).unwrap();
        assert_eq!(caps["browserName"], "Safari");
        assert_eq!(caps["appium:automationName"], "XCUITest");
        assert_eq!(caps["appium:deviceName"], "iPhone 17");
    }

    #[test]
    fn native_app_capabilities() {
        let dir = tempfile::tempdir().unwrap();
        let apk = dir.path().join("shop.apk");
        std::fs::write(&apk, b"").unwrap();
        let t = AppiumTarget { app: Some(apk.to_string_lossy().into()), ..target(Platform::Android) };
        let caps = t.capabilities(None).unwrap();
        assert_eq!(caps["appium:app"], apk.to_string_lossy().as_ref());
        assert!(caps.get("browserName").is_none());
        assert!(is_native(&caps));

        // An installed app, by id.
        let t = AppiumTarget { app: Some("com.android.settings".into()), ..target(Platform::Android) };
        assert_eq!(t.capabilities(None).unwrap()["appium:appPackage"], "com.android.settings");
        let t = AppiumTarget { app: Some("com.apple.Preferences".into()), ..target(Platform::Ios) };
        assert_eq!(t.capabilities(None).unwrap()["appium:bundleId"], "com.apple.Preferences");
        // A missing .app is still a path (Appium reports it), and URLs stay URLs.
        let t = AppiumTarget { app: Some("https://x.test/My.app.zip".into()), ..target(Platform::Ios) };
        assert_eq!(t.capabilities(None).unwrap()["appium:app"], "https://x.test/My.app.zip");
    }

    #[test]
    fn config_capabilities_merge_on_top() {
        let extra = json!({"appium:udid": "emulator-5554", "appium:automationName": "Espresso"});
        let caps = target(Platform::Android).capabilities(Some(&extra)).unwrap();
        assert_eq!(caps["appium:udid"], "emulator-5554");
        assert_eq!(caps["appium:automationName"], "Espresso");
    }

    #[test]
    fn rejects_app_and_browser_together() {
        let t = AppiumTarget { app: Some("a.apk".into()), browser: Some("Chrome".into()), ..target(Platform::Android) };
        assert!(t.capabilities(None).is_err());
        assert!("windows".parse::<Platform>().is_err());
        assert_eq!("iOS".parse::<Platform>().unwrap(), Platform::Ios);
    }

    #[test]
    fn detects_native_sessions_from_any_capabilities() {
        assert!(is_native(&json!({"platformName": "iOS", "appium:app": "/x/My.app"})));
        assert!(!is_native(&json!({"platformName": "iOS", "browserName": "Safari"})));
        assert!(!is_native(&json!({"browserName": "chrome"})));
    }
}
