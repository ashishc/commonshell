//! Reads a shell command line into its simple commands, the way the gate
//! needs them: quotes, here-documents, and the commands inside `$(…)`,
//! backticks and `<(…)` are all seen. Nothing is expanded; a word that holds a
//! variable or a substitution is marked `opaque`.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// Its value is only known when the command runs (`$X`, `$(…)`).
    pub opaque: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cmd {
    pub words: Vec<Word>,
    /// Files it writes with `>` or `>>`.
    pub writes: Vec<Word>,
    /// Text given on stdin with `<<` or `<<<`.
    pub stdin: String,
}

impl Cmd {
    pub fn text(&self) -> String {
        let words: Vec<&str> = self.words.iter().map(|w| w.text.as_str()).collect();
        format!("{} {}", words.join(" "), self.stdin)
    }
}

/// Every simple command in `src`, in order; nested ones come before the
/// command that uses them.
pub fn parse(src: &str) -> Vec<Cmd> {
    let mut p = Parser { chars: src.chars().collect(), i: 0, out: Vec::new(), depth: 0 };
    p.run();
    p.out
}

struct Parser {
    chars: Vec<char>,
    i: usize,
    out: Vec<Cmd>,
    depth: u8,
}

#[derive(PartialEq)]
enum Next {
    Arg,
    Write,
    Ignore,
    HereString,
    HereDoc { tabs: bool },
}

impl Parser {
    fn peek(&self, n: usize) -> Option<char> {
        self.chars.get(self.i + n).copied()
    }

    fn nested(&mut self, src: String) {
        if self.depth >= 8 {
            // Too deep to follow: leave something the gate won't wave through.
            self.out.push(Cmd { words: vec![Word { text: src, opaque: true }], ..Cmd::default() });
            return;
        }
        let mut p = Parser { chars: src.chars().collect(), i: 0, out: Vec::new(), depth: self.depth + 1 };
        p.run();
        self.out.append(&mut p.out);
    }

    /// The text up to the `)` closing the one already consumed.
    fn until_paren(&mut self) -> String {
        let (mut depth, mut quote, start) = (1, None::<char>, self.i);
        while let Some(c) = self.peek(0) {
            match (quote, c) {
                (Some('\''), '\'') => quote = None,
                (Some('\''), _) => {}
                (_, '\\') => self.i += 1,
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '\'' | '"') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => {
                    depth -= 1;
                    if depth == 0 {
                        let s = self.chars[start..self.i].iter().collect();
                        self.i += 1;
                        return s;
                    }
                }
                _ => {}
            }
            self.i += 1;
        }
        self.chars[start.min(self.chars.len())..].iter().collect()
    }

    fn until_backtick(&mut self) -> String {
        let mut s = String::new();
        while let Some(c) = self.peek(0) {
            self.i += 1;
            match c {
                '`' => break,
                '\\' => {
                    if let Some(n) = self.peek(0) {
                        s.push(n);
                        self.i += 1;
                    }
                }
                c => s.push(c),
            }
        }
        s
    }

    /// `$…` at the cursor (after the `$`): a substitution is read as commands.
    fn dollar(&mut self, w: &mut Word) {
        w.opaque = true;
        w.text.push('$');
        if self.peek(0) == Some('(') {
            self.i += 1;
            let inner = self.until_paren();
            w.text.push_str(&format!("({inner})"));
            self.nested(inner);
        }
    }

    fn run(&mut self) {
        let mut cmd = Cmd::default();
        let mut w = Word::default();
        let mut has = false;
        let mut next = Next::Arg;
        let mut docs: Vec<(String, bool)> = Vec::new();
        macro_rules! end_word {
            () => {
                if has {
                    let word = std::mem::take(&mut w);
                    match std::mem::replace(&mut next, Next::Arg) {
                        Next::Arg => cmd.words.push(word),
                        Next::Write => cmd.writes.push(word),
                        Next::Ignore => {}
                        Next::HereString => cmd.stdin.push_str(&word.text),
                        Next::HereDoc { tabs } => docs.push((word.text, tabs)),
                    }
                }
                #[allow(unused_assignments)]
                {
                    has = false;
                }
            };
        }
        macro_rules! end_cmd {
            () => {
                end_word!();
                next = Next::Arg;
                if cmd != Cmd::default() {
                    self.out.push(std::mem::take(&mut cmd));
                }
            };
        }
        while let Some(c) = self.peek(0) {
            self.i += 1;
            match c {
                '\\' => {
                    if let Some(n) = self.peek(0) {
                        self.i += 1;
                        if n != '\n' {
                            w.text.push(n);
                            has = true;
                        }
                    }
                }
                '\'' => {
                    has = true;
                    while let Some(c) = self.peek(0) {
                        self.i += 1;
                        if c == '\'' {
                            break;
                        }
                        w.text.push(c);
                    }
                }
                '"' => {
                    has = true;
                    while let Some(c) = self.peek(0) {
                        self.i += 1;
                        match c {
                            '"' => break,
                            '\\' => {
                                if let Some(n) = self.peek(0) {
                                    self.i += 1;
                                    if n != '\n' {
                                        w.text.push(n);
                                    }
                                }
                            }
                            '$' => self.dollar(&mut w),
                            '`' => {
                                w.opaque = true;
                                let inner = self.until_backtick();
                                self.nested(inner);
                            }
                            c => w.text.push(c),
                        }
                    }
                }
                '$' if matches!(self.peek(0), Some('\'' | '"')) => {
                    // $'…' can spell a word with escapes: its value isn't plain to see.
                    w.opaque = true;
                    has = true;
                }
                '$' => {
                    has = true;
                    self.dollar(&mut w);
                }
                '`' => {
                    has = true;
                    w.opaque = true;
                    let inner = self.until_backtick();
                    self.nested(inner);
                }
                '#' if !has => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                '<' | '>' if self.peek(0) == Some('(') => {
                    self.i += 1;
                    let inner = self.until_paren();
                    self.nested(inner);
                    w.opaque = true;
                    has = true;
                }
                '<' => {
                    end_word!();
                    if self.peek(0) == Some('<') {
                        self.i += 1;
                        if self.peek(0) == Some('<') {
                            self.i += 1;
                            next = Next::HereString;
                        } else {
                            let tabs = self.peek(0) == Some('-');
                            self.i += usize::from(tabs);
                            next = Next::HereDoc { tabs };
                        }
                    } else {
                        if self.peek(0) == Some('&') {
                            self.i += 1;
                        }
                        next = Next::Ignore;
                    }
                }
                '>' => {
                    // `2>`: the number names the stream, it isn't an argument.
                    if has && !w.text.is_empty() && w.text.chars().all(|c| c.is_ascii_digit()) {
                        w = Word::default();
                        has = false;
                    }
                    end_word!();
                    next = Next::Write;
                    if matches!(self.peek(0), Some('>' | '|')) {
                        self.i += 1;
                    } else if self.peek(0) == Some('&') {
                        self.i += 1;
                        // `>&1` copies a stream; `>&file` writes a file.
                        if self.peek(0).is_some_and(|c| c.is_ascii_digit() || c == '-') {
                            next = Next::Ignore;
                        }
                    }
                }
                '&' if self.peek(0) == Some('>') => {
                    end_word!();
                }
                '\n' => {
                    end_word!();
                    for (end, tabs) in std::mem::take(&mut docs) {
                        while self.i < self.chars.len() {
                            let start = self.i;
                            while self.peek(0).is_some_and(|c| c != '\n') {
                                self.i += 1;
                            }
                            let line: String = self.chars[start..self.i].iter().collect();
                            self.i += 1;
                            let bare = if tabs { line.trim_start_matches('\t') } else { &line };
                            if bare == end {
                                break;
                            }
                            cmd.stdin.push_str(bare);
                            cmd.stdin.push('\n');
                        }
                        self.i = self.i.min(self.chars.len());
                    }
                    end_cmd!();
                }
                // A command with a here-document isn't over until its text is read.
                ';' | '|' | '&' | '(' | ')' if docs.is_empty() => {
                    end_cmd!();
                }
                '|' | ';' | '&' | '(' | ')' => {
                    // `cat <<E | sh`: keep the text with what follows, as stdin of both.
                    end_word!();
                    let first = std::mem::take(&mut cmd);
                    self.out.push(first);
                }
                c if c.is_whitespace() => {
                    end_word!();
                }
                c => {
                    w.text.push(c);
                    has = true;
                }
            }
        }
        end_cmd!();
        let _ = (next, has);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(src: &str) -> Vec<Vec<String>> {
        parse(src).into_iter().map(|c| c.words.into_iter().map(|w| w.text).collect()).collect()
    }

    #[test]
    fn splits_simple_commands_and_keeps_quotes_whole() {
        assert_eq!(
            words("cd app && git commit -m 'a; b && c' | cat; ls &"),
            [vec!["cd", "app"], vec!["git", "commit", "-m", "a; b && c"], vec!["cat"], vec!["ls"]]
        );
        assert_eq!(words("git pu\\\nsh origin ma''in"), [vec!["git", "push", "origin", "main"]]);
        assert_eq!(words("ls # git push"), [vec!["ls"]]);
    }

    #[test]
    fn sees_commands_inside_substitutions() {
        let all = words("echo \"$(git push origin main)\" `gh pr merge 3` <(curl x)");
        assert!(all.contains(&vec!["git".into(), "push".into(), "origin".into(), "main".into()]), "{all:?}");
        assert!(all.contains(&vec!["gh".into(), "pr".into(), "merge".into(), "3".into()]), "{all:?}");
        assert!(all.contains(&vec!["curl".into(), "x".into()]), "{all:?}");
    }

    #[test]
    fn a_here_document_is_text_not_commands() {
        let c = parse("git commit -m \"$(cat <<'EOF'\nfix; git push origin main\nEOF\n)\" && ls");
        assert!(!c.iter().any(|c| c.words.first().is_some_and(|w| w.text == "git") && c.words[1].text == "push"), "{c:?}");
        assert_eq!(c.last().unwrap().words[0].text, "ls");
        let c = parse("bash <<E\ngh pr merge 1\nE\nls");
        assert_eq!(c[0].stdin, "gh pr merge 1\n");
        assert_eq!(c[1].words[0].text, "ls");
    }

    #[test]
    fn redirects_are_not_arguments() {
        let c = parse("npm test > out.log 2>&1 < in &>> both");
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].words.len(), 2);
        let w: Vec<_> = c[0].writes.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(w, ["out.log", "both"]);
    }

    #[test]
    fn unfinished_input_never_panics() {
        for s in ["'", "\"", "$(", "`", "<<", "<<E", "<<E\n", "a \\", "$", ">", "((", "\"$(", "<<E | sh\nx\nE", "$'\\x67it' push"] {
            parse(s);
        }
        assert!(parse("$'\\x67it' push")[0].words[0].opaque);
        parse(&"$(".repeat(5000));
    }
}
