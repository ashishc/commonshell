//! Which private learnings may go to the team on their own: technical ones
//! with nothing personal in them. Fixed rules, no LLM, no network. It errs
//! toward keeping: a learning kept here can still be shared by hand, a shared
//! one can't be taken back.

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;

use crate::learnlog::Learning;
use crate::ledger::Origin;
use crate::{Episode, Kind, Ledger, Space};

/// What is known about the person at this machine, to keep it out of what is shared.
#[derive(Debug, Clone, Default)]
pub struct Me {
    /// Lowercase names: the account's, and each part of the person's own.
    names: Vec<String>,
    /// The home folder's name, which is also the "project" of work done there.
    home: Option<String>,
}

impl Me {
    /// `names` are the person's names as they write them (git, team, settings).
    pub fn new(home: Option<&str>, names: &[&str]) -> Self {
        let home = home.map(str::to_lowercase).filter(|h| !h.is_empty());
        let mut all: Vec<String> = names
            .iter()
            .flat_map(|n| n.split(|c: char| !c.is_alphanumeric()))
            .map(str::to_lowercase)
            // Not names: initials, the settings template, "Ann (Windows)".
            .filter(|n| n.chars().count() >= 3)
            .filter(|n| !["your", "name", "user", "windows", "mac", "linux", "laptop", "desktop", "the"].contains(&n.as_str()))
            .collect();
        all.extend(home.clone());
        all.sort();
        all.dedup();
        Self { names: all, home }
    }
}

/// The copy of `e` to share with the team, or why it stays private.
pub fn draft(e: &Episode, me: &Me) -> std::result::Result<Episode, &'static str> {
    match e.kind {
        Kind::Worked | Kind::Failed | Kind::Environment | Kind::Decision => {}
        Kind::Note | Kind::Procedure => return Err("notes and procedures stay private"),
    }
    let mut out = Episode::new(&e.author, Space::Team, e.kind, shared_project(e.project.as_deref(), me), &hide_homes(&e.text));
    out.created_at = e.created_at.clone();
    out.why = e.why.as_deref().map(hide_homes);
    out.instead = e.instead.as_deref().map(hide_homes);
    out.agent = e.agent.clone();

    // Everything a teammate would see, the project's name included.
    let all = [Some(out.text.as_str()), out.why.as_deref(), out.instead.as_deref(), out.project.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    if crate::secrets::find(&all).is_some() {
        return Err("may hold a secret");
    }
    let lower = all.to_lowercase();
    if ABOUT_THE_USER.iter().any(|p| lower.contains(p)) {
        return Err("about you or how you want things done");
    }
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // A longer name also inside a word: `annlee` in `annlee-dev`, `annlee2`.
    if words.iter().any(|w| me.names.iter().any(|n| n == w || (n.len() >= 5 && w.contains(n.as_str())))) {
        return Err("names you");
    }
    if let Some(why) = all.split(|c: char| c.is_whitespace() || "\"'`,;()<>[]{}=|".contains(c)).find_map(contact) {
        return Err(why);
    }
    if phone(&all) {
        return Err("has a phone number");
    }
    if words.iter().any(|w| PERSONAL.contains(w)) || PERSONAL_PHRASES.iter().any(|p| lower.contains(p)) {
        return Err("personal topic");
    }
    if technical(&all, &words) < 2 {
        return Err("not clearly technical");
    }
    Ok(out)
}

/// What sharing the private learnings already kept would do.
#[derive(Default)]
pub struct Plan {
    /// Each learning to share: the private one, and the copy teammates get.
    pub share: Vec<(Episode, Episode)>,
    /// How many stay private, by reason.
    pub keep: BTreeMap<&'static str, usize>,
}

/// Remember that a learning was recorded as private on purpose, so that
/// [`plan`] leaves it alone.
pub fn keep_private(ledger: &Ledger, uuid: &str) -> Result<()> {
    ledger.set_meta(&format!("keep_private:{uuid}"), "1")
}

/// Go through the private learnings still in use. Changes nothing.
pub fn plan(ledger: &Ledger, me: &Me) -> Result<Plan> {
    let replaced: HashSet<String> = crate::learnlog::states(ledger)?
        .into_values()
        .filter(|s| !s.current())
        .filter_map(|s| match s.learning() {
            Learning::Episode(e) => Some(e.uuid.clone()),
            _ => None,
        })
        .collect();
    let mut shared: HashSet<String> = ledger.all(Some(Space::Team))?.iter().map(Episode::full_text).collect();
    let mut out = Plan::default();
    for e in ledger.all(Some(Space::Private))? {
        let kept = if replaced.contains(&e.uuid) {
            "replaced by a newer learning"
        } else if ledger.get_meta(&format!("keep_private:{}", e.uuid))?.is_some() {
            "recorded as private on purpose"
        } else {
            match draft(&e, me) {
                Ok(d) if shared.insert(d.full_text()) => {
                    out.share.push((e, d));
                    continue;
                }
                Ok(_) => "already shared",
                Err(why) => why,
            }
        };
        *out.keep.entry(kept).or_default() += 1;
    }
    Ok(out)
}

/// Keep the copies as team learnings (the next team sync sends them) in place
/// of the private ones, which rank as older from now on.
pub fn apply(ledger: &Ledger, share: &[(Episode, Episode)], team: &str) -> Result<()> {
    for (old, new) in share {
        let mut new = new.clone();
        new.team = Some(team.to_string());
        ledger.insert(&new, Origin::Local, None)?;
        crate::writeback::supersede(ledger, &old.uuid, &new, "shared with the team")?;
    }
    Ok(())
}

/// A project's name as teammates should see it: none for work done in the
/// home folder, or in an agent task's own folder (24 hex digits).
fn shared_project(project: Option<&str>, me: &Me) -> Option<String> {
    let p = project?;
    let task = p.len() == 24 && p.chars().all(|c| c.is_ascii_hexdigit());
    (!task && me.home.as_deref() != Some(p.to_lowercase().as_str())).then(|| p.to_string())
}

/// `/Users/me/code` → `~/code`, for any account, on every platform.
fn hide_homes(text: &str) -> String {
    let mut out = text.to_string();
    for root in [":\\Users\\", ":/Users/", "/Users/", "/home/"] {
        let mut from = 0;
        while let Some(i) = out[from..].find(root).map(|i| i + from) {
            let name = i + root.len();
            let end = out[name..]
                .find(|c: char| !(c.is_alphanumeric() || "._-".contains(c)))
                .map_or(out.len(), |n| n + name);
            // The drive letter goes too.
            let start = match root.starts_with(':') {
                true => out[..i].char_indices().next_back().filter(|(_, c)| c.is_ascii_alphabetic()).map_or(i, |(n, _)| n),
                false => i,
            };
            if end == name || &out[name..end] == "Shared" {
                from = end;
                continue;
            }
            out.replace_range(start..end, "~");
            from = start + 1;
        }
    }
    out
}

/// Whether a word is an email address or a machine's network address.
fn contact(word: &str) -> Option<&'static str> {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric());
    if let Some((user, host)) = w.split_once('@') {
        let host = host.split([':', '/']).next().unwrap_or_default();
        // `npm i pkg@1.2.3` is a version, `@scope/pkg` has no user.
        let tld = host.rsplit('.').next().unwrap_or_default();
        if !user.is_empty() && host.contains('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some("has an email address or login");
        }
    }
    for part in w.split(['/', '@', ':']) {
        if let Ok(ip) = part.parse::<std::net::Ipv4Addr>()
            && !ip.is_loopback()
            && !ip.is_unspecified()
        {
            return Some("has a network address");
        }
    }
    None
}

/// A phone number: `+` and 10 or more digits, or 3-3-4 digits with separators.
fn phone(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || "+-() .".contains(c))).any(|run| {
        let digits = run.chars().filter(char::is_ascii_digit).count();
        if run.trim_start().starts_with('+') && (10..=15).contains(&digits) {
            return true;
        }
        let groups: Vec<usize> =
            run.split(|c: char| !c.is_ascii_digit()).filter(|g| !g.is_empty()).map(str::len).collect();
        groups.windows(3).any(|g| g == [3, 3, 4])
    })
}

/// How many kinds of technical evidence the text shows.
fn technical(text: &str, words: &[&str]) -> usize {
    let tokens = || text.split(|c: char| c.is_whitespace() || "\"'`,;()".contains(c)).filter(|t| !t.is_empty());
    let file = |t: &str| {
        let t = t.trim_end_matches(['.', ':']);
        t.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && FILES.contains(&ext.split(':').next().unwrap_or(ext)))
    };
    let identifier = |t: &str| {
        t.contains("::") || t.contains("()") || (t.contains('_') && t.chars().any(char::is_alphabetic) && t.len() > 4)
    };
    let flag = |t: &str| t.strip_prefix("--").is_some_and(|f| f.starts_with(|c: char| c.is_ascii_alphabetic()));
    [
        text.matches('`').count() >= 2,
        tokens().any(file),
        tokens().any(identifier),
        tokens().any(flag),
        tokens().any(|t| t.matches('/').count() >= 2 && !t.contains("://")),
        words.iter().any(|w| TOOLS.contains(w)),
    ]
    .into_iter()
    .filter(|x| *x)
    .count()
}

const ABOUT_THE_USER: &[&str] = &[
    "user guidance", "user's", "user’s", "the user said", "the user asked", "the user want", "the user prefer",
    "the user approved", "the user is ", "the user has ", "the user was ", "the user decided", "the user chose",
    "the user told", "the user does", "my wife", "my husband", "my son", "my daughter", "my family",
];

/// Whole words that make a learning personal, or about an account or business.
const PERSONAL: &[&str] = &[
    // Money.
    "finance", "finances", "financial", "bank", "banking", "salary", "invoice", "invoices", "tax", "taxes", "irs", "mortgage",
    "loan", "insurance", "brokerage", "portfolio", "stock", "stocks", "ticker", "tickers", "trade", "trades", "trading",
    "dividend", "crypto", "bitcoin", "robinhood", "sofi", "fidelity", "schwab", "paypal", "venmo", "payout", "revenue",
    "ira", "401k", "ssn", "etf", "etfs", "hedge", "earnings", "nvda", "spy", "qqq",
    // Health, family, home.
    "doctor", "medical", "medication", "diagnosis", "therapy", "patient", "pregnant", "wife", "husband", "daughter", "kids",
    "birthday", "passport", "visa", "immigration", "divorce", "lawyer", "attorney", "vin", "car", "apartment", "landlord",
    // Work and contact.
    "resume", "recruiter", "interview", "whatsapp", "imessage", "gmail", "inbox", "icloud", "linkedin",
    // Accounts.
    "password", "passwords", "passcode", "2fa", "otp", "confidential", "nda",
];

const PERSONAL_PHRASES: &[&str] = &[
    "apple id", "credit card", "debit card", "social security", "personal account", "personal google", "signed in as",
    "logged in as", "log in as", "team id", "account id", "account number", "job application", "cover letter", "date of birth",
    "home address", "real estate", "todo list", "to-do list", "todo-list", "todos.md", "todo-sync", "todo_sync",
    // Where keys and sign-ins are kept, and whose they are.
    "oauth token", "keychain", "private key", "signing key", "openssl key", "recovery key", "api key is", "api keys are",
    "developer id", "development_team", "credentials are", "credentials in", "token is in", "token stored", "-signing",
];

const FILES: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "kt", "swift", "c", "h", "cpp", "cs", "rb", "php", "sh", "ps1",
    "sql", "html", "css", "json", "toml", "yaml", "yml", "md", "lock", "side", "plist", "gradle", "xml", "dll", "exe", "wasm",
];

const TOOLS: &[&str] = &[
    "cargo", "rustc", "rustfmt", "clippy", "npm", "npx", "pnpm", "yarn", "node", "vite", "vitest", "jest", "playwright", "selenium",
    "appium", "tauri", "webpack", "typescript", "react", "python", "pip", "pytest", "uv", "git", "gh", "docker", "kubectl",
    "terraform", "make", "cmake", "gradle", "xcodebuild", "xcrun", "codesign", "notarytool", "adb", "emulator", "simulator",
    "webview", "chrome", "chromedriver", "safari", "curl", "ssh", "sqlite", "sqlite3", "postgres", "redis", "wrangler",
    "cloudflare", "nginx", "openssl", "powershell", "bash", "zsh", "brew", "ffmpeg", "api", "cli", "sdk", "regex", "compiler",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Me {
        Me::new(Some("annlee"), &["Ann Lee (Windows)", "your-name"])
    }

    fn check(kind: Kind, text: &str) -> Result<Episode, &'static str> {
        draft(&Episode::new("me", Space::Private, kind, Some("app".into()), text), &me())
    }

    #[test]
    fn technical_learnings_are_shared() {
        for text in [
            "Run `cargo test -p cs-team` from the repo root; the workspace run needs --all-features.",
            "vite build fails when tsconfig.json has \"moduleResolution\": \"node\"; use bundler.",
            "The server binds 127.0.0.1:4871 (see `bind` in main.rs), so curl http://127.0.0.1:4871/health checks it.",
            "Pin `left-pad@1.3.0` in package.json: 2.0 breaks the build.",
            "Decided on SQLite WAL mode in store.rs, since hooks and `cs` write at the same time.",
        ] {
            let d = check(Kind::Worked, text).unwrap_or_else(|why| panic!("{why}: {text}"));
            assert_eq!((d.space, d.text.as_str(), d.project.as_deref()), (Space::Team, text, Some("app")));
        }
    }

    #[test]
    fn anything_personal_stays() {
        for text in [
            "User guidance: always run `cargo fmt` before a commit in lib.rs.",
            "`git config user.email` is ann@example.com in the repo's .git/config file.",
            "`ssh winpc` reaches 192.168.1.20; cargo is in ~/.cargo/bin.",
            "Ann runs `npm test` by hand in package.json scripts.",
            "The trading script `run_daily.py` needs python 3.12 for the portfolio file.",
            "`curl` to the SMS API in send.py goes to +1 415 555 0100.",
            "`curl` to the SMS API in send.py goes to (415) 555-0100.",
            "`DB_PASSWORD=s3cretPassw0rd make test` runs src/db.rs.",
            "Run `notarytool` in build.sh while signed in as the owner.",
            "The meeting moved to Friday afternoon.",
            "Run `python3 todo_sync.py import` on todos.md in ~/notes/x/.",
            "Wrangler keeps its OAuth token in `~/.wrangler/config/default.toml`.",
        ] {
            assert!(check(Kind::Worked, text).is_err(), "{text}");
        }
        assert!(check(Kind::Note, "Run `cargo test` in lib.rs").is_err());
    }

    #[test]
    fn the_reason_and_the_project_are_checked_too() {
        let mut e = Episode::new("me", Space::Private, Kind::Failed, Some("app".into()), "Ran `npm test` in package.json");
        e.why = Some("ann@example.com has no access".into());
        assert!(draft(&e, &me()).is_err());
        e.why = Some("node 18 is too old".into());
        assert!(draft(&e, &me()).is_ok());
        e.project = Some("my-finance".into());
        assert!(draft(&e, &me()).is_err());
        // The home folder's and an agent task's own folder are not project names.
        for p in ["annlee", "AnnLee", "3512ff18a1bd65d2a77efcb8"] {
            e.project = Some(p.into());
            assert_eq!(draft(&e, &me()).unwrap().project, None);
        }
    }

    #[test]
    fn existing_learnings_are_shared_once() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        for text in ["Run `cargo test` in lib.rs", "Ann likes `cargo test` in lib.rs"] {
            l.insert(&Episode::new("me", Space::Private, Kind::Worked, None, text), Origin::Local, None).unwrap();
        }
        let own = Episode::new("me", Space::Private, Kind::Worked, None, "Run `npm test` in package.json");
        l.insert(&own, Origin::Local, None).unwrap();
        keep_private(&l, &own.uuid).unwrap();
        let p = plan(&l, &me()).unwrap();
        assert_eq!((p.share.len(), p.keep["names you"]), (1, 1));
        assert_eq!(l.count(Some(Space::Team)).unwrap(), 0, "a plan changes nothing");
        apply(&l, &p.share, "t1").unwrap();
        let team = l.all(Some(Space::Team)).unwrap();
        assert_eq!((team.len(), team[0].team.as_deref()), (1, Some("t1")));
        let again = plan(&l, &me()).unwrap();
        assert_eq!((again.share.len(), again.keep["replaced by a newer learning"]), (0, 1));
    }

    #[test]
    fn home_folders_are_hidden() {
        for (text, hidden) in [
            ("cd /Users/sam/code && ls /home/me", "cd ~/code && ls ~"),
            (r"run C:\Users\ann.lee\bin\cs.exe", r"run ~\bin\cs.exe"),
            ("open C:/Users/me/x and /Users/Shared/y", "open ~/x and /Users/Shared/y"),
            ("list /Users/ itself", "list /Users/ itself"),
            ("é:\\Users\\ann", "é~"),
        ] {
            assert_eq!(hide_homes(text), hidden);
        }
        let d = check(Kind::Environment, "cargo is at /Users/sam/.cargo/bin/cargo").unwrap();
        assert_eq!(d.text, "cargo is at ~/.cargo/bin/cargo");
    }
}
