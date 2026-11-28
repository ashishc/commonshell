//! The library without a network: add, search, read, re-add, remove.

use std::collections::HashMap;

use cs_library::{Library, build, remote, search};

fn library(dir: &std::path::Path) -> Library {
    let mut vars = HashMap::new();
    vars.insert("CS_USER_ID".to_string(), "alice".to_string());
    let cfg = cs_memory::Config::from_vars(dir.join("mem"), dir.join("mem/.env"), &vars);
    Library::open_at(dir.join("lib"), cfg).unwrap()
}

#[test]
fn add_search_read_remove() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("payments");
    std::fs::create_dir_all(src.join("src")).unwrap();
    std::fs::write(src.join(".gitignore"), "build/\n").unwrap();
    std::fs::create_dir_all(src.join("build")).unwrap();
    std::fs::write(src.join("build/out.txt"), "ignored").unwrap();
    std::fs::write(
        src.join("src/refund.rs"),
        "/// Refund a card payment through the Stripe API.\npub fn refund_charge(charge_id: &str, amount_cents: u64) {\n    stripe::refunds::create(charge_id, amount_cents);\n}\n",
    )
    .unwrap();
    std::fs::write(src.join("src/login.rs"), "/// Sign a user in with email and password.\npub fn login(email: &str, password: &str) {}\n").unwrap();
    std::fs::write(src.join("logo.png"), [0x89, b'P', b'N', b'G', 0, 0, 1, 2]).unwrap();

    let mut lib = library(d.path());
    let r = build::add(&mut lib, &src, None, Some("Payments service"), None).unwrap();
    assert_eq!(r.collection, "payments");
    assert_eq!(r.files, 4, "{r:?}"); // .gitignore, logo.png, 2 sources; build/ ignored
    assert_eq!(r.newly_indexed, 3); // the png is not indexed

    // Semantic: no shared words with the code.
    let hits = search::search(&lib, "give a customer their money back", 3, None).unwrap();
    assert_eq!(hits[0].path, "src/refund.rs", "{hits:?}");
    // Full text and paths.
    assert_eq!(
        search::search(&lib, "refund_charge", 1, None).unwrap()[0].path,
        "src/refund.rs"
    );
    assert!(
        search::search(&lib, "logo", 5, None)
            .unwrap()
            .iter()
            .any(|h| h.path == "logo.png")
    );

    let read = remote::read(&lib, "payments", "src/refund.rs", Some(2), Some(3)).unwrap();
    assert_eq!(read.total_lines, 4);
    assert!(read.text.starts_with("pub fn refund_charge"));
    assert!(remote::read(&lib, "payments", "logo.png", None, None).is_err());

    // Re-adding unchanged files indexes nothing new.
    let again = build::add(&mut lib, &src, None, None, None).unwrap();
    assert_eq!(again.newly_indexed, 0);
    let cols = lib.store.collections().unwrap();
    assert_eq!(cols.len(), 1);
    assert!(cols[0].pending && cols[0].title == "Payments service");

    let out = d.path().join("copy");
    let pulled = remote::pull(&lib, "payments", &out, Some("src")).unwrap();
    assert_eq!(pulled.written, 2);
    assert_eq!(
        std::fs::read_to_string(out.join("src/login.rs"))
            .unwrap()
            .lines()
            .count(),
        2
    );

    build::remove(&mut lib, "payments").unwrap();
    assert!(lib.store.collections().unwrap().is_empty());
    assert_eq!(
        lib.store.pending_collections().unwrap().len(),
        1,
        "tombstone waits for upload"
    );
    assert!(search::search(&lib, "refund", 5, None).unwrap().is_empty());
    assert_eq!(lib.store.chunk_count().unwrap(), 0, "a removed collection's chunks aren't counted");
}
