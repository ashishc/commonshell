//! The microbrowser's hands-on mode against a real headless Chrome and a
//! page served on 127.0.0.1. Needs Chrome: `cargo test -p cs-core --test browse -- --ignored`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use cs_core::config::TestConfig;
use cs_core::webtest::browse::{self, Slot};
use serde_json::{Value, json};

const PAGE: &str = r#"<!doctype html><html><head><title>Shop</title>
<meta name="viewport" content="width=device-width"></head>
<body style="margin:0;font:16px sans-serif">
<div style="height:120px"><input id="q" style="width:90%;height:40px" placeholder="Search"></div>
<button style="width:90%;height:60px" onclick="document.getElementById('out').textContent='Added '+(++n)">Add</button>
<p id="out">none</p>
<form onsubmit="event.preventDefault();document.getElementById('out').textContent='Searched '+document.getElementById('q').value"></form>
<div style="height:3000px"></div><script>let n=0;
document.getElementById('q').addEventListener('keydown',e=>{if(e.key==='Enter')document.getElementById('out').textContent='Searched '+e.target.value});</script>
</body></html>"#;

fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut line = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{PAGE}",
                PAGE.len()
            );
        }
    });
    format!("http://{addr}/shop")
}

async fn act(slot: &Slot, args: Value) -> Value {
    browse::dispatch(slot, &TestConfig::default(), &args).await.unwrap_or_else(|e| panic!("{args}: {e:#}"))
}

/// A click: button down and up at a point (fractions of the 1280×800 viewport).
async fn click(slot: &Slot, x: f64, y: f64) -> Value {
    act(slot, json!({"action": "mouse", "kind": "down", "x": x, "y": y})).await;
    act(slot, json!({"action": "mouse", "kind": "up", "x": x, "y": y})).await
}

fn steps(state: &Value) -> Vec<(String, String, String)> {
    state["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["command"].as_str().unwrap().into(),
                x["target"].as_str().unwrap().into(),
                x["value"].as_str().unwrap().into(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Chrome"]
async fn use_it_by_hand_then_claude_runs_a_side_file_in_it() {
    let home = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("COMMONSHELL_HOME", home.path()) };
    let url = serve();
    let slot = Slot::default();
    assert_eq!(act(&slot, json!({"action": "state"})).await["open"], false);

    let s = act(&slot, json!({"action": "open", "url": url})).await;
    assert_eq!(s["open"], true);
    assert_eq!(s["viewport"], json!([1280.0, 800.0]), "a desktop browser");
    assert!(s["frame"].as_str().unwrap().starts_with("data:image/jpeg;base64,"));
    assert_eq!(s["title"], "Shop");
    assert!(browse::shared_path().unwrap().exists(), "Claude can find it");
    assert!(home.path().join("browser-profile").is_dir(), "a profile that lasts");

    // Click the search box, type in two bursts, press Enter: real key events.
    let s = click(&slot, 0.3, 0.03).await;
    assert_eq!(s["editable"], true, "clicked a field");
    act(&slot, json!({"action": "text", "text": "lat"})).await;
    act(&slot, json!({"action": "text", "text": "tex"})).await;
    act(&slot, json!({"action": "key", "key": "Backspace"})).await;
    act(&slot, json!({"action": "key", "key": "Enter"})).await;
    // Hover and the wheel aren't recorded.
    act(&slot, json!({"action": "mouse", "kind": "move", "x": 0.5, "y": 0.5})).await;
    act(&slot, json!({"action": "wheel", "x": 0.5, "y": 0.5, "dx": 0, "dy": 300})).await;
    act(&slot, json!({"action": "wheel", "x": 0.5, "y": 0.5, "dx": 0, "dy": -300})).await;
    // Pressing on Add and letting go off it isn't a click.
    act(&slot, json!({"action": "mouse", "kind": "down", "x": 0.3, "y": 0.19})).await;
    act(&slot, json!({"action": "mouse", "kind": "up", "x": 0.97, "y": 0.6})).await;
    // Click Add twice.
    click(&slot, 0.3, 0.19).await;
    let s = click(&slot, 0.3, 0.19).await;

    let got = steps(&s);
    assert_eq!(got[0].0, "open");
    assert_eq!(got[1], ("click".into(), "id=q".into(), "".into()));
    assert_eq!(got[2], ("type".into(), "id=q".into(), "latte".into()), "one type step with the whole value");
    assert_eq!(got[3], ("sendKeys".into(), "id=q".into(), "${KEY_ENTER}".into()));
    let add = ("click".to_string(), "xpath=//button[normalize-space()='Add']".to_string(), String::new());
    assert_eq!(&got[4..], &[add.clone(), add], "two clicks, no drag, no wheel or hover");

    // What the user did is on disk for Claude.
    let recording: Value = serde_json::from_slice(&std::fs::read(browse::recording_path().unwrap()).unwrap()).unwrap();
    assert_eq!(recording["tests"][0]["commands"].as_array().unwrap().len(), 6);

    // Claude runs a .side file in the same browser (as `cs test --shared-browser`).
    let side = home.path().join("claude.side");
    std::fs::write(
        &side,
        serde_json::to_vec(
            &json!({"version": "2.0", "name": "c", "url": url, "tests": [{"name": "adds one more", "commands": [
                {"command": "click", "target": "xpath=//button[normalize-space()='Add']", "value": ""},
                {"command": "assertText", "target": "id=out", "value": "Added 3"},
            ]}]}),
        )
        .unwrap(),
    )
    .unwrap();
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
        target: cs_core::webtest::Target::Microbrowser,
        steps: None,
    };
    let reports = cs_core::webtest::run(&mut store, &router, &TestConfig::default(), &req).await.unwrap();
    let failed: Vec<_> = reports[0].run.outcome.steps.iter().filter(|s| !s.ok).collect();
    assert!(failed.is_empty(), "it ran on the page the user left (two adds already): {failed:?}");

    // The browser is still open for the user, on the same page.
    let s = act(&slot, json!({"action": "state"})).await;
    assert!(s["url"].as_str().unwrap().ends_with("/shop"));

    // A screenshot, and a video of clicking around.
    let s = act(&slot, json!({"action": "screenshot"})).await;
    let shot = s["captured"]["path"].as_str().unwrap().to_string();
    assert_eq!(s["captured"]["kind"], "screenshot");
    assert!(std::fs::read(&shot).unwrap().starts_with(b"\x89PNG"), "{shot}");
    let s = act(&slot, json!({"action": "record_start"})).await;
    assert!(s["recording"].as_f64().is_some(), "recording shows in the state");
    for _ in 0..3 {
        click(&slot, 0.3, 0.19).await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    let s = act(&slot, json!({"action": "record_stop"})).await;
    assert!(s["recording"].is_null());
    let video = s["captured"]["path"].as_str().unwrap().to_string();
    assert_eq!(s["captured"]["kind"], "video");
    if cfg!(target_os = "macos") {
        assert!(video.ends_with(".mp4"), "avconvert read the movie and made an MP4: {video}");
    }
    // As long as the clicking took (about 2.5 s), by the movie's own header.
    let bytes = std::fs::read(&video).unwrap();
    let at = bytes.windows(4).position(|w| w == b"mvhd").unwrap() + 4;
    let be = |i: usize, n: usize| bytes[i..i + n].iter().fold(0u64, |a, &b| a << 8 | b as u64);
    let (scale, duration) =
        if bytes[at] == 1 { (be(at + 20, 4), be(at + 24, 8)) } else { (be(at + 12, 4), be(at + 16, 4)) };
    let secs = duration as f64 / scale as f64;
    assert!((1.5..6.0).contains(&secs), "{video} is {secs:.2} s");
    // Stopping again is harmless.
    assert!(act(&slot, json!({"action": "record_stop"})).await["captured"].is_null());

    // Full screen resizes the window; the steps can be saved as a test.
    let s = act(&slot, json!({"action": "resize", "width": 1600, "height": 900})).await;
    assert_eq!(s["viewport"], json!([1600.0, 900.0]));
    let s = act(&slot, json!({"action": "save", "name": "Search and add"})).await;
    assert!(s["saved"].as_str().unwrap().contains("recordings/search-and-add-"));

    // It says it's Chrome, and what a site stores lasts until next time.
    let shared = browse::shared().unwrap();
    let wd = cs_core::webtest::webdriver::Session::attach(&shared.webdriver, &shared.session).unwrap();
    let ua = wd.execute("document.cookie = 'seen=1; max-age=86400'; return navigator.userAgent;", vec![]).await.unwrap();
    assert!(!ua.as_str().unwrap().contains("Headless"), "{ua}");
    act(&slot, json!({"action": "close"})).await;
    act(&slot, json!({"action": "open", "url": url})).await;
    let shared = browse::shared().unwrap();
    let wd = cs_core::webtest::webdriver::Session::attach(&shared.webdriver, &shared.session).unwrap();
    let cookie = wd.execute("return document.cookie;", vec![]).await.unwrap();
    assert!(cookie.as_str().unwrap().contains("seen=1"), "cookie kept: {cookie}");

    assert_eq!(act(&slot, json!({"action": "close"})).await["open"], false);
    assert!(!browse::shared_path().unwrap().exists(), "Claude can't reach a closed browser");
    assert!(cs_core::webtest::run(&mut store, &router, &TestConfig::default(), &req).await.is_err());
}
