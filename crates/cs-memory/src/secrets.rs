//! A scan for secrets before anything is shared: tokens, keys and
//! credentials that turn up in command output, prompts or answers. No LLM,
//! no network; it errs toward refusing (a learning that isn't shared can be
//! reworded, a leaked key can't be taken back).

/// What kind of secret `text` holds, if any.
pub fn find(text: &str) -> Option<&'static str> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "\"'`,;()<>[]{}=".contains(c))
        .filter(|w| !w.is_empty())
        .collect();
    for w in &words {
        if let Some(kind) = token(w) {
            return Some(kind);
        }
    }
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some("private key");
    }
    let lower = text.to_ascii_lowercase();
    // `Authorization: Bearer <token>`, `-H "Authorization: token …"`.
    for marker in ["authorization: bearer ", "authorization: token ", "authorization: basic ", "x-api-key: "] {
        if let Some(i) = lower.find(marker) {
            let v: String = text[i + marker.len()..].chars().take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'').collect();
            if v.len() >= 12 && !placeholder(&v) {
                return Some("authorization header");
            }
        }
    }
    // `password=…`, `api_key: …`, `"client_secret": "…"`, `TOKEN=…`.
    for (i, _) in lower.match_indices(['=', ':']) {
        let key: String = lower[..i]
            .chars()
            .rev()
            .skip_while(|c| *c == '"' || *c == '\'' || *c == ' ')
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let named = ["password", "passwd", "secret", "token", "api_key", "apikey", "api-key", "access_key", "private_key", "auth"]
            .iter()
            .any(|k| key.ends_with(k));
        if !named || key.ends_with("_tokens") {
            continue;
        }
        let v: String = text[i + 1..]
            .trim_start_matches([' ', '"', '\''])
            .chars()
            .take_while(|c| !c.is_whitespace() && !"\"',;&".contains(*c))
            .collect();
        if v.len() >= 8 && !placeholder(&v) && v.chars().any(|c| c.is_ascii_digit()) && v.chars().any(|c| c.is_ascii_alphabetic()) {
            return Some("credential");
        }
    }
    None
}

/// A value that only stands for a secret (`$TOKEN`, `<your-key>`, `xxxx`, `***`).
fn placeholder(v: &str) -> bool {
    v.starts_with('$')
        || v.starts_with('<')
        || v.starts_with("${")
        || v.chars().all(|c| c == 'x' || c == 'X' || c == '*' || c == '.')
        || v.to_ascii_lowercase().contains("your")
        || v.to_ascii_lowercase().contains("example")
}

/// A word that is a well-known token format.
fn token(w: &str) -> Option<&'static str> {
    let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
    let rest_ok = |prefix: &str, min: usize| {
        w.strip_prefix(prefix)
            .is_some_and(|r| r.len() >= min && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    };
    if rest_ok("ghp_", 30) || rest_ok("gho_", 30) || rest_ok("ghs_", 30) || rest_ok("ghu_", 30) || rest_ok("github_pat_", 30) {
        return Some("GitHub token");
    }
    if rest_ok("sk-ant-", 20) {
        return Some("Anthropic key");
    }
    if rest_ok("sk-", 32) || rest_ok("sk-proj-", 20) {
        return Some("OpenAI key");
    }
    if rest_ok("xoxb-", 20) || rest_ok("xoxp-", 20) || rest_ok("xoxa-", 20) || rest_ok("xoxs-", 20) {
        return Some("Slack token");
    }
    if rest_ok("glpat-", 20) {
        return Some("GitLab token");
    }
    if rest_ok("AIza", 30) {
        return Some("Google API key");
    }
    if (w.starts_with("AKIA") || w.starts_with("ASIA"))
        && w.len() == 20
        && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Some("AWS access key");
    }
    if rest_ok("npm_", 30) || rest_ok("pypi-", 40) {
        return Some("package registry token");
    }
    // A JWT: three base64url parts, the first a JSON header.
    let parts: Vec<&str> = w.split('.').collect();
    if parts.len() == 3 && parts[0].starts_with("eyJ") && parts[1].starts_with("eyJ") && parts[2].len() >= 16 {
        return Some("JWT");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_found_and_ordinary_text_is_not() {
        for (text, kind) in [
            ("curl -H 'Authorization: Bearer abcdef1234567890abcd' https://api.x.com", "authorization header"),
            ("token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 works", "GitHub token"),
            ("ANTHROPIC_API_KEY=sk-ant-api03-abcdefghijklmnopqrstuvwxyz", "Anthropic key"),
            ("aws AKIAIOSFODNN7EXAMPLE was printed", "AWS access key"),
            ("{\"password\": \"hunter2hunter2x9\"}", "credential"),
            ("DB_PASSWORD=s3cretPassw0rd make test", "credential"),
            ("-----BEGIN OPENSSH PRIVATE KEY-----\nabc", "private key"),
            ("cookie eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.abcdefghijklmnopqrstu", "JWT"),
        ] {
            assert_eq!(find(text), Some(kind), "{text}");
        }
        for text in [
            "Run APP_ENV=test make test; plain make test fails with a database error.",
            "Set APPLE_PASSWORD to an app-specific password, then run tauri build.",
            "export GITHUB_TOKEN=$GITHUB_TOKEN before pushing",
            "Authorization: Bearer <your-token>",
            "input_tokens: 1234 and cache_read_input_tokens: 99",
            "the max_tokens=2000 setting",
            "password: xxxxxxxx",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }
}
