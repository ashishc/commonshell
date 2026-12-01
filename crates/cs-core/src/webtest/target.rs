//! Where a test runs: `cs test --target microbrowser|headless|remote|android|ios`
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
    Remote,
    Android,
    Ios,
}

impl TargetKind {
    pub const ALL: [Self; 5] = [Self::Microbrowser, Self::Headless, Self::Remote, Self::Android, Self::Ios];

    pub fn name(self) -> &'static str {
        match self {
            Self::Microbrowser => "microbrowser",
            Self::Headless => "headless",
            Self::Remote => "remote",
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
        let mut lower = s.to_ascii_lowercase();
        // The old name: the user's own Chrome is a remote browser reached the same way.
        if lower == "external" {
            lower = "remote".into();
        }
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
    /// A tab of Chrome on any computer (yours or an end user's), through the
    /// extension paired with the Commonshell app over the end-to-end encrypted
    /// link (see `remote`). `browser`: the connection code from the extension's popup
    /// (else `COMMONSHELL_BROWSER_CODE`).
    Remote { browser: Option<String> },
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
                ("--browser", c.browser.is_some() && kind != TargetKind::Remote),
            ] {
                if set {
                    bail!("{flag} is for phones (--target android|ios) or remote browsers (--target remote), not the {name} target");
                }
            }
        }
        if kind != TargetKind::Headless && (c.headed || c.mobile) {
            let flag = if c.headed { "--headed" } else { "--mobile" };
            bail!("{flag} only applies to the headless target, not {name}");
        }
        Ok(match kind {
            TargetKind::Headless => Self::Headless,
            TargetKind::Microbrowser => Self::Microbrowser,
            TargetKind::Remote => Self::Remote { browser: c.browser },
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
            Self::Remote { .. } => TargetKind::Remote,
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
        assert!(err.contains("microbrowser, headless, remote, android, ios"), "{err}");
    }

    #[test]
    fn remote_takes_the_browser_name() {
        let c = TargetChoice { browser: Some("Ana's laptop".into()), ..named("remote") };
        assert!(matches!(resolve(c).unwrap(), Target::Remote { browser: Some(b) } if b == "Ana's laptop"));
        let c = TargetChoice { browser: Some("x".into()), ..named("headless") };
        assert!(resolve(c).is_err(), "--browser isn't for the headless target");
        assert_eq!(resolve(named("external")).unwrap().kind(), TargetKind::Remote, "the old name still works");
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
            named("chrome"),
        ];
        for c in bad {
            assert!(resolve(c.clone()).is_err(), "accepted {c:?}");
        }
    }
}
