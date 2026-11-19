//! How long loading a conversation for the desktop takes, and how big it is.
//! cargo run --release -p cs-session --example history_timing -- <session id>...
fn main() {
    for id in std::env::args().skip(1) {
        let t = std::time::Instant::now();
        let items = cs_session::chat::load_history(&id);
        let parsed = t.elapsed();
        let json = serde_json::to_string(&serde_json::json!({ "items": items })).unwrap();
        let t2 = std::time::Instant::now();
        let (tail, _) = cs_session::chat::load_history_tail(&id, 4 << 20).unwrap_or_default();
        println!(
            "{id}: {} items in {parsed:?}, {} MB as JSON; last 4 MB: {} items in {:?}",
            items.len(),
            json.len() / 1_000_000,
            tail.len(),
            t2.elapsed()
        );
    }
}
