//! The files a shell command reads, edits or writes, for the session's file
//! list ([`crate::files`]): Claude often reads with `cat`, `head` or `sed -n`
//! and edits with `sed -i` or `>` instead of its Read and Edit tools.
//!
//! This is a reading of the command line, not a shell: it knows the common
//! file commands and redirections, follows `cd`, and skips anything it can't
//! be sure of (variables, globs, command output). A path counts as read only
//! when it is a file that exists, so a grep pattern or a URL never shows up.

use std::path::{Path, PathBuf};

/// What a command did to files: "read", "edited" or "written".
pub(crate) fn files_of(command: &str, cwd: &Path) -> Vec<(PathBuf, &'static str)> {
    walk(command, cwd, true).0
}

/// The folder a command started in `cwd` ends in, after any `cd`.
pub(crate) fn dir_after(command: &str, cwd: &Path) -> PathBuf {
    if !command.contains("cd") {
        return cwd.to_path_buf();
    }
    walk(command, cwd, false).1
}

/// The command's files (only with `files`: they cost a look on disk each),
/// and the folder it ends in.
fn walk(command: &str, cwd: &Path, files: bool) -> (Vec<(PathBuf, &'static str)>, PathBuf) {
    let mut out: Vec<(PathBuf, &'static str)> = Vec::new();
    let mut dir = cwd.to_path_buf();
    for cmd in parse(command) {
        if files {
            for (word, action) in &cmd.redirects {
                add(&mut out, &dir, word, action);
            }
        }
        let mut words: &[String] = &cmd.words;
        // Leading `X=1`, and wrappers that run the command after them.
        while let Some(first) = words.first() {
            let wrapper = matches!(
                first.as_str(),
                "sudo" | "env" | "time" | "nohup" | "command" | "exec" | "builtin"
            );
            if wrapper || is_assignment(first) {
                words = &words[1..];
            } else {
                break;
            }
        }
        let Some((name, args)) = words.split_first() else {
            continue;
        };
        let name = name.rsplit('/').next().unwrap_or(name);
        if name == "cd" {
            match args.iter().find(|a| !a.starts_with('-')) {
                Some(to) => {
                    if let Some(p) = resolve(&dir, to) {
                        dir = p;
                    }
                }
                None => {
                    if let Some(h) = home() {
                        dir = h;
                    }
                }
            }
            continue;
        }
        if files {
            for (word, action) in command_files(name, args) {
                add(&mut out, &dir, &word, action);
            }
        }
    }
    (out, dir)
}

/// The files `name args...` touches.
fn command_files(name: &str, args: &[String]) -> Vec<(String, &'static str)> {
    let reading = |files: Vec<String>| files.into_iter().map(|f| (f, "read")).collect();
    match name {
        "cat" | "head" | "tail" | "less" | "more" | "wc" | "nl" | "bat" | "diff" | "cmp"
        | "strings" => reading(operands(args, &["-n", "-c", "-U"], 0)),
        "grep" | "egrep" | "fgrep" | "rg" | "ag" => {
            let given = args
                .iter()
                .any(|a| a == "-e" || a == "-f" || a.starts_with("--regexp"));
            let value = [
                "-A",
                "-B",
                "-C",
                "-m",
                "-e",
                "-f",
                "-d",
                "-D",
                "-g",
                "-t",
                "-T",
                "--glob",
                "--type",
                "--max-count",
            ];
            reading(operands(args, &value, if given { 0 } else { 1 }))
        }
        "awk" | "gawk" => {
            let program = args.iter().any(|a| a == "-f");
            reading(operands(
                args,
                &["-F", "-v", "-f"],
                if program { 0 } else { 1 },
            ))
        }
        "jq" => reading(operands(
            args,
            &["--arg", "--argjson", "--slurpfile", "--rawfile", "--indent"],
            1,
        )),
        "sed" | "gsed" | "perl" => {
            let mut in_place = false;
            // The script: in an `-e` (`-pe` for perl) or `-f`, else the first operand.
            let mut script_given = false;
            let mut files = Vec::new();
            let mut i = 0;
            while i < args.len() {
                let a = &args[i];
                i += 1;
                if a.starts_with("--in-place") {
                    in_place = true;
                } else if a.starts_with('-') && !a.starts_with("--") && a.len() > 1 {
                    let flags = &a[1..];
                    // `-i.bak` and `-pi`: in place; for sed, `-i` ends the flags.
                    let before_i = flags.split('i').next().unwrap_or(flags);
                    if flags.contains('i') && (name == "perl" || !before_i.contains(['e', 'f'])) {
                        in_place = true;
                    }
                    // macOS `sed -i ''`: the empty backup suffix is its own word.
                    if name != "perl" && a == "-i" && args.get(i).is_some_and(|n| n.is_empty()) {
                        i += 1;
                    }
                    let flags = if flags.contains('i') && name != "perl" {
                        before_i
                    } else {
                        flags
                    };
                    if flags.ends_with('e') || flags.ends_with('f') {
                        script_given = true;
                        i += 1; // the script or its file
                    }
                } else if !script_given {
                    script_given = true;
                } else if !a.is_empty() {
                    files.push(a.clone());
                }
            }
            files
                .into_iter()
                .map(|f| (f, if in_place { "edited" } else { "read" }))
                .collect()
        }
        "tee" => {
            let append = args.iter().any(|a| a == "-a" || a == "--append");
            operands(args, &[], 0)
                .into_iter()
                .map(|f| (f, if append { "edited" } else { "written" }))
                .collect()
        }
        "cp" | "ditto" => {
            let mut files = operands(args, &["-t", "--target-directory"], 0);
            let Some(to) = files.pop() else {
                return Vec::new();
            };
            let mut out: Vec<(String, &'static str)> =
                files.iter().map(|f| (f.clone(), "read")).collect();
            // Into a folder: the copy keeps the source's name (one source only).
            if files.len() == 1 && (to.ends_with('/') || Path::new(&to).is_dir()) {
                let name = files[0].rsplit('/').next().unwrap_or(&files[0]);
                out.push((format!("{}/{name}", to.trim_end_matches('/')), "written"));
            } else if files.len() == 1 {
                out.push((to, "written"));
            }
            out
        }
        _ => Vec::new(),
    }
}

/// The arguments that aren't options, after the first `skip` of them (a
/// pattern or a program). `value` lists the options that take the next word.
fn operands(args: &[String], value: &[&str], skip: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = skip;
    let mut options = true;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if options && a == "--" {
            options = false;
            continue;
        }
        if options && a.starts_with('-') && a.len() > 1 {
            if value.contains(&a.as_str()) {
                i += 1;
            }
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        out.push(a.clone());
    }
    out
}

fn add(out: &mut Vec<(PathBuf, &'static str)>, dir: &Path, word: &str, action: &'static str) {
    let Some(path) = resolve(dir, word) else {
        return;
    };
    if path.starts_with("/dev") || path.is_dir() {
        return;
    }
    let ok = match action {
        "read" | "edited" => path.is_file(),
        // Written: the file, or at least its folder, exists now.
        _ => path.is_file() || path.parent().is_some_and(Path::is_dir),
    };
    if ok {
        out.push((path, action));
    }
}

/// `word` as a path from `dir`, unless it holds anything the shell would
/// still expand (a variable, a glob, command output) or isn't a path at all.
fn resolve(dir: &Path, word: &str) -> Option<PathBuf> {
    let word = match word
        .strip_prefix("$HOME/")
        .or_else(|| word.strip_prefix("${HOME}/"))
    {
        Some(rest) => format!("~/{rest}"),
        None => word.to_string(),
    };
    if word.is_empty()
        || word.contains(['$', '*', '?', '[', '{', '`', '\n'])
        || word.contains("://")
    {
        return None;
    }
    let path = if word == "~" {
        home()?
    } else if let Some(rest) = word.strip_prefix("~/") {
        home()?.join(rest)
    } else if word.starts_with('~') {
        return None; // someone else's home
    } else {
        dir.join(&word)
    };
    Some(path)
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

/// One simple command: its words, and its redirections to files.
#[derive(Debug, Default)]
struct Simple {
    words: Vec<String>,
    redirects: Vec<(String, &'static str)>,
}

/// Splits a command line into simple commands (at `;`, `&&`, `||`, `|`,
/// `&`, new lines, parentheses and `$(`), with quotes removed. Here-document
/// bodies are skipped: they are input, not commands.
fn parse(line: &str) -> Vec<Simple> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut cmd = Simple::default();
    let mut word = String::new();
    // A word has started (so `''` is an empty word).
    let mut started = false;
    // The next word is a redirection's target.
    let mut target: Option<&'static str> = None;
    // Here-documents whose bodies start at the next new line.
    let mut heredocs: Vec<String> = Vec::new();
    let mut heredoc_next = false;
    let mut i = 0;

    fn finish(
        word: &mut String,
        started: &mut bool,
        cmd: &mut Simple,
        target: &mut Option<&'static str>,
        heredoc_next: &mut bool,
        heredocs: &mut Vec<String>,
    ) {
        if !*started {
            return;
        }
        let w = std::mem::take(word);
        *started = false;
        if *heredoc_next {
            *heredoc_next = false;
            heredocs.push(w);
        } else if let Some(action) = target.take() {
            cmd.redirects.push((w, action));
        } else {
            cmd.words.push(w);
        }
    }

    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                started = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    word.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                started = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\'
                        && i + 1 < chars.len()
                        && matches!(chars[i + 1], '"' | '\\' | '$' | '`')
                    {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                if i + 1 < chars.len() && chars[i + 1] == '\n' {
                    i += 2;
                    continue;
                }
                started = true;
                if i + 1 < chars.len() {
                    word.push(chars[i + 1]);
                }
                i += 2;
            }
            '#' if !started => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ' ' | '\t' => {
                finish(
                    &mut word,
                    &mut started,
                    &mut cmd,
                    &mut target,
                    &mut heredoc_next,
                    &mut heredocs,
                );
                i += 1;
            }
            '\n' | ';' | '&' | '|' | '(' | ')' | '`' => {
                finish(
                    &mut word,
                    &mut started,
                    &mut cmd,
                    &mut target,
                    &mut heredoc_next,
                    &mut heredocs,
                );
                // `&>file`: output to a file, not a separator.
                if c == '&' && chars.get(i + 1) == Some(&'>') {
                    i += 2;
                    if chars.get(i) == Some(&'>') {
                        i += 1;
                    }
                    target = Some("written");
                    continue;
                }
                out.push(std::mem::take(&mut cmd));
                target = None;
                i += 1;
                if c == '\n' && !heredocs.is_empty() {
                    // Skip each body up to its closing line.
                    for end in std::mem::take(&mut heredocs) {
                        while i < chars.len() {
                            let start = i;
                            while i < chars.len() && chars[i] != '\n' {
                                i += 1;
                            }
                            let text: String = chars[start..i].iter().collect();
                            i += 1;
                            if text.trim_start_matches('\t') == end {
                                break;
                            }
                        }
                    }
                }
            }
            '$' if chars.get(i + 1) == Some(&'(') => {
                // Command output: its own command. The word it is part of
                // can't be known (the `$` keeps it from counting), and the
                // command it is in loses the rest of its words.
                if started {
                    word.push('$');
                }
                finish(
                    &mut word,
                    &mut started,
                    &mut cmd,
                    &mut target,
                    &mut heredoc_next,
                    &mut heredocs,
                );
                out.push(std::mem::take(&mut cmd));
                target = None;
                i += 2;
            }
            '<' | '>' => {
                // A digit right before (`2>`) is the descriptor, not part of a word.
                if started && word.chars().all(|d| d.is_ascii_digit()) {
                    word.clear();
                    started = false;
                }
                finish(
                    &mut word,
                    &mut started,
                    &mut cmd,
                    &mut target,
                    &mut heredoc_next,
                    &mut heredocs,
                );
                if c == '<' && chars.get(i + 1) == Some(&'<') {
                    i += 2;
                    if chars.get(i) == Some(&'<') {
                        // `<<<` here-string: a word, not a file.
                        i += 1;
                        target = Some("ignore");
                        continue;
                    }
                    if chars.get(i) == Some(&'-') {
                        i += 1;
                    }
                    heredoc_next = true;
                    continue;
                }
                let action = if c == '<' {
                    "read"
                } else if chars.get(i + 1) == Some(&'>') {
                    i += 1;
                    "edited"
                } else {
                    "written"
                };
                i += 1;
                if chars.get(i) == Some(&'|') {
                    i += 1;
                }
                // `2>&1`: another descriptor, not a file.
                if chars.get(i) == Some(&'&') {
                    i += 1;
                    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '-') {
                        i += 1;
                    }
                    continue;
                }
                target = Some(action);
            }
            _ => {
                started = true;
                word.push(c);
                i += 1;
            }
        }
    }
    finish(
        &mut word,
        &mut started,
        &mut cmd,
        &mut target,
        &mut heredoc_next,
        &mut heredocs,
    );
    out.push(cmd);
    for c in &mut out {
        c.redirects.retain(|(_, a)| *a != "ignore");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(command: &str, cwd: &Path) -> Vec<(String, &'static str)> {
        files_of(command, cwd)
            .into_iter()
            .map(|(p, a)| (crate::files::slashed(p.strip_prefix(cwd).unwrap_or(&p)), a))
            .collect()
    }

    #[test]
    fn reads_edits_and_writes_in_shell_commands() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir_all(d.join("src/sub")).unwrap();
        for f in ["a.rs", "src/b.rs", "src/sub/c.rs", "notes.md", "index.html"] {
            std::fs::write(d.join(f), "x\n").unwrap();
        }
        let n = |c: &str| names(c, d);
        assert_eq!(
            n("cat a.rs && head -n 20 src/b.rs"),
            [("a.rs".into(), "read"), ("src/b.rs".into(), "read")]
        );
        assert_eq!(
            n("sed -n 1,40p a.rs | grep -n fn"),
            [("a.rs".into(), "read")]
        );
        // The pattern isn't a file, even when a file has its name.
        assert_eq!(
            n("grep -rn notes.md src/b.rs"),
            [("src/b.rs".into(), "read")]
        );
        assert_eq!(
            n("grep -n -e x -A 3 notes.md"),
            [("notes.md".into(), "read")]
        );
        // `cd` moves where relative paths start.
        assert_eq!(
            n("cd src && cat b.rs; cd sub && tail c.rs"),
            [("src/b.rs".into(), "read"), ("src/sub/c.rs".into(), "read")]
        );
        assert_eq!(
            n("sed -i '' 's/a/b/' index.html notes.md"),
            [
                ("index.html".into(), "edited"),
                ("notes.md".into(), "edited")
            ]
        );
        assert_eq!(n("perl -pi -e 's/a/b/' a.rs"), [("a.rs".into(), "edited")]);
        assert_eq!(
            n("echo hi > out.txt 2>&1; echo more >> notes.md"),
            [("out.txt".into(), "written"), ("notes.md".into(), "edited")]
        );
        assert_eq!(
            n("printf x | tee -a notes.md >/dev/null"),
            [("notes.md".into(), "edited")]
        );
        assert_eq!(
            n("cp a.rs src/"),
            [("a.rs".into(), "read"), ("src/a.rs".into(), "written")]
        );
        assert_eq!(n("wc -l < notes.md"), [("notes.md".into(), "read")]);
        assert_eq!(
            n("X=1 sudo cat \"src/b.rs\""),
            [("src/b.rs".into(), "read")]
        );
    }

    #[test]
    fn skips_what_it_cant_be_sure_of() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("a.rs"), "x\n").unwrap();
        let n = |c: &str| names(c, d);
        // Missing files, folders, variables, globs, URLs, command output.
        assert!(n("cat missing.rs; cat .; cat $F; cat *.rs; curl -s https://x.y/a.rs").is_empty());
        assert!(n("cat $(ls a.rs)").is_empty());
        assert_eq!(n("cp a.rs a.rs.$(date +%s)"), [("a.rs".into(), "read")]);
        // Here-document bodies are input, not commands.
        assert!(n("python3 - <<'EOF'\ncat a.rs\nEOF\necho done").is_empty());
        assert_eq!(
            n("cat <<EOF > a.rs\nhello\nEOF\ncat a.rs"),
            [("a.rs".into(), "written"), ("a.rs".into(), "read")]
        );
        // Commands it doesn't know touch nothing it can tell.
        assert!(n("cargo build; git diff a.rs; node a.rs").is_empty());
        // Writes into a folder that doesn't exist don't count.
        assert!(n("echo x > nowhere/out.txt").is_empty());
    }
}
