//! .side tests on a real phone through Appium. Needs a running Appium server
//! with the UiAutomator2 driver and a booted Android emulator or device:
//!
//! ```sh
//! appium --address 127.0.0.1 --port 4723     # in another terminal
//! CS_APPIUM_URL=http://127.0.0.1:4723 [CS_APPIUM_UDID=emulator-5554] cargo test -p cs-core --test appium -- --ignored --nocapture --test-threads=1
//! ```
//!
//! The mobile web test also needs Chrome on the device and an Appium started
//! with `--allow-insecure uiautomator2:chromedriver_autodownload`.

use cs_core::config::TestConfig;
use cs_core::webtest::appium::{AppiumTarget, Platform};
use serde_json::{Value, json};

fn server() -> String {
    std::env::var("CS_APPIUM_URL").unwrap_or_else(|_| "http://127.0.0.1:4723".into())
}

async fn run(target: AppiumTarget, commands: Value) -> cs_core::webtest::TestReport {
    let home = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("COMMONSHELL_HOME", home.path()) };
    let side = home.path().join("phone.side");
    let project = json!({"version": "2.0", "name": "phone", "tests": [{"name": "phone", "commands": commands}]});
    std::fs::write(&side, serde_json::to_vec(&project).unwrap()).unwrap();
    let mut store = cs_core::store::Store::open_in_memory().unwrap();
    let router = cs_core::llm::Router::from_config(&Default::default()).unwrap();
    let req = cs_core::webtest::TestRequest {
        url: None,
        verify: String::new(),
        side: Some((side, None)),
        task_id: None,
        visual: false,
        save: cs_core::webtest::SaveTo::Never,
        headed: false,
        reflect: false,
        cwd: home.path().to_path_buf(),
        mobile: false,
        live: None,
        target: cs_core::webtest::Target::Appium(target),
        steps: None,
    };
    // CS_APPIUM_UDID: which device, when more than one is attached (Appium takes the first).
    let capabilities = std::env::var("CS_APPIUM_UDID").ok().map(|u| json!({"appium:udid": u}));
    let cfg = TestConfig { timeout_secs: 10, capabilities, ..Default::default() };
    let mut reports = cs_core::webtest::run(&mut store, &router, &cfg, &req).await.unwrap();
    let report = reports.remove(0);
    for s in &report.run.outcome.steps {
        let state = if s.ok { "ok  " } else { "FAIL" };
        println!("{state} {} {} {:?} {}", s.command, s.target, s.value, s.error.clone().unwrap_or_default());
    }
    report
}

fn cmd(command: &str, target: &str, value: &str) -> Value {
    json!({"command": command, "target": target, "value": value})
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Appium and an Android emulator"]
async fn runs_a_side_file_in_android_settings() {
    let target = AppiumTarget {
        server: server(),
        platform: Platform::Android,
        app: Some("com.android.settings".into()),
        device: None,
        browser: None,
    };
    let commands = json!([
        cmd("assertElementPresent", "id=com.android.settings:id/search_action_bar", ""),
        cmd("tap", r#"uiautomator=new UiSelector().text("Network & internet")"#, ""),
        cmd("waitForElementVisible", r#"-android uiautomator=new UiSelector().textContains("Airplane")"#, "10000"),
        cmd("back", "", ""),
        cmd("waitForElementVisible", "xpath=//*[@text='Apps']", "10000"),
        // Off screen (not rendered yet) until the list scrolls.
        cmd("assertElementNotPresent", r#"uiautomator=new UiSelector().textContains("About")"#, ""),
        cmd("scrollDown", "", ""),
        cmd("scrollDown", "", ""),
        cmd("scrollDown", "", "80%"),
        cmd("assertElementPresent", r#"uiautomator=new UiSelector().textContains("About")"#, ""),
        cmd("scrollUp", "", "80%"),
        cmd("scrollUp", "", "80%"),
        cmd("scrollUp", "", "80%"),
        cmd("tap", "id=com.android.settings:id/search_action_bar", ""),
        // Search opens in another app (Settings Intelligence) with an animation.
        cmd("waitForElementEditable", "id=com.google.android.settings.intelligence:id/open_search_view_edit_text", ""),
        cmd("pause", "1000", ""),
        cmd("type", "class=android.widget.EditText", "wifi"),
        cmd("assertValue", "class=android.widget.EditText", "wifi"),
        cmd("hideKeyboard", "", ""),
        cmd("executeScript", "mobile: getDeviceTime", "now"),
        cmd("echo", "device time ${now}", ""),
        cmd("back", "", ""),
        cmd("assertTitle", "Settings", ""),
    ]);
    let report = run(target, commands).await;
    let steps = &report.run.outcome.steps;
    let failed: Vec<_> = steps.iter().filter(|s| !s.ok).collect();
    assert_eq!(failed.len(), 1, "only the page-only command fails: {failed:?}");
    assert_eq!(failed[0].command, "assertTitle");
    assert!(report.run.outcome.log[0].starts_with("device time 20"), "{:?}", report.run.outcome.log);
    assert!(!report.run.outcome.screenshots.is_empty(), "screenshots work in apps");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Appium, an Android emulator with Chrome, and chromedriver autodownload"]
async fn runs_a_side_file_in_mobile_chrome() {
    let target = AppiumTarget { server: server(), platform: Platform::Android, app: None, device: None, browser: None };
    let page = "data:text/html,<meta name=viewport content=width=device-width><title>Phone</title><input id=q><button onclick=\"document.getElementById('o').textContent='Hi '+q.value\">Go</button><p id=o></p><div style=height:3000px></div>";
    let commands = json!([
        cmd("open", page, ""),
        cmd("assertTitle", "Phone", ""),
        cmd("tap", "id=q", ""),
        cmd("type", "id=q", "bob"),
        cmd("hideKeyboard", "", ""),
        cmd("tap", "css=button", ""),
        cmd("assertText", "id=o", "Hi bob"),
        cmd("scrollDown", "", ""),
        cmd("executeScript", "return window.scrollY > 0", "scrolled"),
        cmd("assert", "scrolled", "true"),
    ]);
    let report = run(target, commands).await;
    let failed: Vec<_> = report.run.outcome.steps.iter().filter(|s| !s.ok).collect();
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(report.run.outcome.title, "Phone");
}
