//! Where a test runs: `cs test --target microbrowser|headless|external|android|ios`
//! (and the MCP `run_web_test` `target` parameter). The older flags
//! `--shared-browser` and `--appium --platform` stay as aliases.

use anyhow::{Result, bail};

use super::appium::{AppiumTarget, Platform};

/// The Appium server used by `--target android|ios` without `--appium`.
pub const DEFAULT_APPIUM_URL: &str = "http://127.0.0.1:4723";

/// The name given to `--target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Microbrowser,
    Headless,
    External,
    Android,
    Ios,
}

impl TargetKind {
    pub const ALL: [Self; 5] = [Self::Microbrowser, Self::Headless, Self::External, Self::Android, Self::Ios];

    pub fn name(self) -> &'static str {
        match self {
            Self::Microbrowser => "microbrowser",
            Self::Headless => "headless",
            Self::External => "external",
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }

    pub fn names() -> Vec<&'static str> {
        Self::ALL.iter().map(|k| k.name()).collect()
    }
}

impl std::str::FromStr for TargetKind {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let lower = s.to_ascii_lowercase();
        match Self::ALL.into_iter().find(|k| k.name() == lower) {
            Some(k) => Ok(k),
            None => bail!("unknown target {s:?} (use {})", Self::names().join(", ")),
        }
    }
}

/// Where a test runs.
#[derive(Debug, Clone)]
pub enum Target {
    /// A new headless Chrome (headed with `headed`, phone-sized with `mobile`).
    Headless,
    /// The browser open in the Commonshell app (see `browse`), so the user
    /// watches it there and can take over.
    Microbrowser,
    /// A tab of the user's own Chrome, through the Commonshell browser
    /// extension (see `external`). `tab`, if set, is the tab the person must
    /// pick on the Allow page: its id or the start of its URL.
    External { tab: Option<String> },
    /// A phone through an Appium server (native app or mobile web).
    Appium(AppiumTarget),
}

/// What the CLI flags or MCP parameters said, old aliases included.
#[derive(Debug, Clone, Default)]
pub struct TargetChoice {
    pub target: Option<String>,
    /// Old alias for `--target microbrowser`.
    pub shared_browser: bool,
    /// The Appium server; with `platform` and no `target`, the old alias for
    /// `--target android|ios`.
    pub appium: Option<String>,
    pub platform: Option<String>,
    pub app: Option<String>,
    pub device: Option<String>,
    pub browser: Option<String>,
    pub tab: Option<String>,
    pub headed: bool,
    pub mobile: bool,
}

impl Target {
    pub fn resolve(c: TargetChoice) -> Result<Self> {
        let platform = c.platform.as_deref().map(str::parse::<Platform>).transpose()?;
        let kind = match c.target.as_deref() {
            Some(t) => {
                let kind: TargetKind = t.parse()?;
                if c.shared_browser && kind != TargetKind::Microbrowser {
                    bail!("--shared-browser means --target microbrowser; it can't go with --target {}", kind.name());
                }
                let matches = match platform {
                    None => true,
                    Some(Platform::Android) => kind == TargetKind::Android,
                    Some(Platform::Ios) => kind == TargetKind::Ios,
                };
                if !matches {
                    bail!("--platform {} doesn't match --target {}", c.platform.unwrap_or_default(), kind.name());
                }
                kind
            }
            None if c.shared_browser => TargetKind::Microbrowser,
            None => match (platform, c.appium.is_some()) {
                (Some(Platform::Android), true) => TargetKind::Android,
                (Some(Platform::Ios), true) => TargetKind::Ios,
                (None, true) => bail!("--appium needs --platform android|ios, or use --target android|ios"),
                (Some(_), false) => bail!("--platform needs --appium, or use --target android|ios"),
                (None, false) => TargetKind::Headless,
            },
        };
        let name = kind.name();
        if !matches!(kind, TargetKind::Android | TargetKind::Ios) {
            for (flag, set) in [
                ("--appium", c.appium.is_some()),
                ("--app", c.app.is_some()),
                ("--device", c.device.is_some()),
                ("--browser", c.browser.is_some()),
            ] {
                if set {
                    bail!("{flag} is for phones (--target android|ios), not the {name} target");
                }
            }
        }
        if kind != TargetKind::Headless && (c.headed || c.mobile) {
            let flag = if c.headed { "--headed" } else { "--mobile" };
            bail!("{flag} only applies to the headless target, not {name}");
        }
        if kind != TargetKind::External && c.tab.is_some() {
            bail!("--tab only applies to --target external, not {name}");
        }
        Ok(match kind {
            TargetKind::Headless => Self::Headless,
            TargetKind::Microbrowser => Self::Microbrowser,
            TargetKind::External => Self::External { tab: c.tab },
            TargetKind::Android | TargetKind::Ios => Self::Appium(AppiumTarget {
                server: c.appium.unwrap_or_else(|| DEFAULT_APPIUM_URL.into()),
                platform: if kind == TargetKind::Android { Platform::Android } else { Platform::Ios },
                app: c.app,
                device: c.device,
                browser: c.browser,
            }),
        })
    }

    pub fn kind(&self) -> TargetKind {
        match self {
            Self::Headless => TargetKind::Headless,
            Self::Microbrowser => TargetKind::Microbrowser,
            Self::External { .. } => TargetKind::External,
            Self::Appium(a) if a.platform == Platform::Android => TargetKind::Android,
            Self::Appium(_) => TargetKind::Ios,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(c: TargetChoice) -> Result<Target> {
        Target::resolve(c)
    }

    fn named(t: &str) -> TargetChoice {
        TargetChoice { target: Some(t.into()), ..Default::default() }
    }

    #[test]
    fn every_name_parses_and_resolves_to_its_kind() {
        for kind in TargetKind::ALL {
            assert_eq!(kind.name().parse::<TargetKind>().unwrap(), kind);
            assert_eq!(resolve(named(kind.name())).unwrap().kind(), kind);
        }
        assert_eq!("Android".parse::<TargetKind>().unwrap(), TargetKind::Android);
        let err = "firefox".parse::<TargetKind>().unwrap_err().to_string();
        assert!(err.contains("microbrowser, headless, external, android, ios"), "{err}");
    }

    #[test]
    fn no_flags_is_headless() {
        assert_eq!(resolve(TargetChoice::default()).unwrap().kind(), TargetKind::Headless);
        let c = TargetChoice { headed: true, mobile: true, ..Default::default() };
        assert!(matches!(resolve(c).unwrap(), Target::Headless));
    }

    #[test]
    fn old_flags_are_aliases() {
        let c = TargetChoice { shared_browser: true, ..Default::default() };
        assert!(matches!(resolve(c).unwrap(), Target::Microbrowser));
        let c = TargetChoice { shared_browser: true, ..named("microbrowser") };
        assert!(matches!(resolve(c).unwrap(), Target::Microbrowser));

        let c = TargetChoice {
            appium: Some("http://127.0.0.1:4799".into()),
            platform: Some("ios".into()),
            device: Some("iPhone 17 Pro".into()),
            app: Some("com.apple.Preferences".into()),
            ..Default::default()
        };
        let Target::Appium(a) = resolve(c).unwrap() else { panic!("not appium") };
        assert_eq!(a.server, "http://127.0.0.1:4799");
        assert_eq!(a.platform, Platform::Ios);
        assert_eq!(a.device.as_deref(), Some("iPhone 17 Pro"));
        assert_eq!(a.app.as_deref(), Some("com.apple.Preferences"));
    }

    #[test]
    fn phone_targets_default_the_appium_server() {
        let c = TargetChoice { app: Some("com.android.settings".into()), ..named("android") };
        let Target::Appium(a) = resolve(c).unwrap() else { panic!("not appium") };
        assert_eq!(a.server, DEFAULT_APPIUM_URL);
        assert_eq!(a.platform, Platform::Android);
        let c = TargetChoice { appium: Some("http://127.0.0.1:4799".into()), ..named("ios") };
        let Target::Appium(a) = resolve(c).unwrap() else { panic!("not appium") };
        assert_eq!(a.server, "http://127.0.0.1:4799");
        // --platform may repeat the target.
        let c = TargetChoice { platform: Some("android".into()), ..named("android") };
        assert_eq!(resolve(c).unwrap().kind(), TargetKind::Android);
    }

    #[test]
    fn external_keeps_the_tab() {
        let c = TargetChoice { tab: Some("3".into()), ..named("external") };
        let Target::External { tab } = resolve(c).unwrap() else { panic!("not external") };
        assert_eq!(tab.as_deref(), Some("3"));
    }

    #[tokio::test]
    async fn external_waits_for_the_extension_then_says_how_to_install_it() {
        let mut store = crate::store::Store::open_in_memory().unwrap();
        let router = crate::llm::Router::from_config(&Default::default()).unwrap();
        let req = super::super::TestRequest {
            url: Some("http://127.0.0.1:9/".into()),
            verify: "anything".into(),
            side: None,
            task_id: None,
            visual: false,
            save: super::super::SaveTo::Never,
            headed: false,
            reflect: false,
            cwd: std::env::temp_dir(),
            mobile: false,
            live: None,
            target: Target::External { tab: None },
        };
        // An opener that opens nothing, so nobody clicks Allow.
        let cfg = crate::config::TestConfig {
            external_timeout_secs: Some(1),
            external_opener: Some(if cfg!(windows) {
                vec!["cmd".into(), "/c".into(), "rem".into()]
            } else {
                vec!["true".into()]
            }),
            ..Default::default()
        };
        let err = super::super::run(&mut store, &router, &cfg, &req).await.unwrap_err().to_string();
        assert!(err.starts_with("Chrome didn't connect within 1 s"), "{err}");
        assert!(err.contains("Load unpacked") && err.contains("apps/browser-extension"), "{err}");
    }

    #[test]
    fn rejects_flags_that_dont_fit_the_target() {
        let bad = [
            TargetChoice { shared_browser: true, ..named("headless") },
            TargetChoice { platform: Some("ios".into()), ..named("android") },
            TargetChoice { appium: Some("http://x".into()), ..Default::default() },
            TargetChoice { platform: Some("ios".into()), ..Default::default() },
            TargetChoice { device: Some("Pixel".into()), ..Default::default() },
            TargetChoice { app: Some("a.apk".into()), ..named("microbrowser") },
            TargetChoice { appium: Some("http://x".into()), ..named("headless") },
            TargetChoice { headed: true, ..named("microbrowser") },
            TargetChoice { mobile: true, ..named("android") },
            TargetChoice { tab: Some("1".into()), ..named("headless") },
            named("chrome"),
        ];
        for c in bad {
            assert!(resolve(c.clone()).is_err(), "accepted {c:?}");
        }
    }
}
