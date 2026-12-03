//! What a terminal tab shows, for people who aren't looking at it: a screen
//! emulator fed the same bytes as the view, and the question Claude Code is
//! asking on it (a permission prompt or other numbered menu), so a phone can
//! answer it by choosing an option.

use std::num::NonZeroU16;

use serde::Serialize;

/// A menu Claude Code is showing and waiting on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TerminalPrompt {
    /// e.g. "Do you want to proceed?"
    pub question: String,
    /// What it's about: the lines above the question (command, file, ...).
    pub detail: Vec<String>,
    pub options: Vec<PromptOption>,
    /// Which option the cursor is on (0-based).
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PromptOption {
    /// Its number in the menu, "1", "2", … (what the phone sends back).
    pub key: String,
    pub label: String,
}

pub struct Screen(vt100::Parser);

fn nz(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n.max(2)).unwrap_or(NonZeroU16::MIN)
}

impl Screen {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self(vt100::Parser::new(nz(rows), nz(cols), 0))
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.0.process(bytes);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.0.set_size(nz(rows), nz(cols));
    }

    pub fn text(&self) -> String {
        self.0.screen().contents()
    }

    pub fn prompt(&self) -> Option<TerminalPrompt> {
        parse_prompt(&self.text())
    }
}

/// Box borders and padding around a line of a framed panel.
fn unframe(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || "│┃║╭╮╰╯─━═╌╍┄┅┈┉".contains(c))
}

/// Where a line's text starts, in characters, or None for a blank line.
fn column(line: &str) -> Option<usize> {
    let start = line
        .char_indices()
        .find(|&(_, c)| !c.is_whitespace() && !"│┃║".contains(c))?;
    Some(line[..start.0].chars().count())
}

/// "1. Yes" → ("1", "Yes").
fn numbered(text: &str) -> Option<(String, String)> {
    let (num, rest) = text.split_once(". ")?;
    (!num.is_empty() && num.len() <= 2 && num.chars().all(|c| c.is_ascii_digit()))
        .then(|| (num.to_string(), rest.trim().to_string()))
}

const CURSORS: [char; 3] = ['❯', '›', '>'];

/// The footer of Antigravity's menus. Its cursor is a plain `>`, which other
/// agents put before what the person types, so `>` counts only above this.
const AGY_FOOTER: &str = "↑/↓ Navigate";

/// A footer that says this is a menu: "Enter to confirm · Esc to cancel".
fn menu_hint(line: &str) -> bool {
    let l = line.to_lowercase();
    line.contains(AGY_FOOTER) || l.contains("enter to confirm") || l.contains("enter to select") || l.contains("to cancel")
}

/// The menu on a screen, if one is waiting: options under a selection cursor
/// (`❯`), numbered or not, that are either numbered after a question or
/// labelled as a menu by a footer ("Enter to confirm · Esc to cancel"). A
/// numbered list in Claude's reply has no cursor and doesn't count.
pub fn parse_prompt(screen: &str) -> Option<TerminalPrompt> {
    let lines: Vec<&str> = screen.lines().collect();
    // The last cursor on screen is the live one.
    let cur = lines
        .iter()
        .enumerate()
        .rposition(|(i, l)| {
            let t = unframe(l);
            t.starts_with(['❯', '›'])
                || (t.starts_with('>') && lines[i..].iter().any(|l| l.contains(AGY_FOOTER)))
        })?;
    let label_of = |l: &str| unframe(l).trim_start_matches(CURSORS).trim().to_string();
    // Options line up with the cursor line's text; wrapped labels sit further right.
    let cursor_col = column(lines[cur])?;
    let text_col = {
        let t = &lines[cur][lines[cur].char_indices().nth(cursor_col)?.0..];
        cursor_col + t.chars().skip(1).take_while(|c| c.is_whitespace()).count() + 1
    };
    let is_option = |l: &str| column(l) == Some(text_col) && !unframe(l).is_empty();
    let mut first = cur;
    while first > 0 && is_option(lines[first - 1]) && !menu_hint(lines[first - 1]) {
        first -= 1;
    }
    let mut labels: Vec<String> = Vec::new();
    let mut selected = 0;
    let mut end = first;
    for (k, l) in lines.iter().enumerate().skip(first) {
        if k > cur && (menu_hint(l) || column(l).is_none()) {
            break;
        }
        if k == cur || is_option(l) {
            if k == cur {
                selected = labels.len();
            }
            labels.push(label_of(l));
        } else if column(l).is_some_and(|c| c > text_col) {
            if let Some(last) = labels.last_mut() {
                *last = format!("{last} {}", unframe(l));
            }
        } else {
            break;
        }
        end = k;
    }
    if labels.len() < 2 {
        return None;
    }
    let numbers: Option<Vec<(String, String)>> = labels.iter().map(|l| numbered(l)).collect();
    let hinted = lines[end + 1..].iter().take(3).any(|l| menu_hint(l));

    // The question: the nearest line above with a "?", within the panel;
    // the lines above it say what it's about.
    let mut above = Vec::new();
    for l in lines[..first].iter().rev() {
        if l.contains('╭') || l.trim_start().starts_with(['─', '━']) || above.len() == 14 {
            break;
        }
        above.push(*l);
    }
    let q = above.iter().position(|l| unframe(l).contains('?'));
    let question = match q {
        Some(n) => {
            let t = unframe(above[n]);
            let end = t.find('?').map_or(t.len(), |i| i + 1);
            // From the start of its sentence.
            let start = [". ", ": ", "! "]
                .iter()
                .filter_map(|b| t[..end].rfind(b))
                .max();
            t[start.map_or(0, |i| i + 2)..end].trim().to_string()
        }
        None => above
            .iter()
            .map(|l| unframe(l))
            .find(|t| !t.is_empty())?
            .to_string(),
    };
    let numbered_menu = numbers.is_some() && question.ends_with('?');
    if !(numbered_menu || hinted) {
        return None;
    }
    // Top to bottom, the nearest eight.
    let mut detail: Vec<String> = above[q.map_or(0, |n| n + 1)..]
        .iter()
        .rev()
        .map(|l| unframe(l).to_string())
        .filter(|t| !t.is_empty())
        .collect();
    detail.drain(..detail.len().saturating_sub(8));
    let options = match numbers {
        Some(n) => n
            .into_iter()
            .map(|(key, label)| PromptOption { key, label })
            .collect(),
        None => labels
            .into_iter()
            .enumerate()
            .map(|(i, label)| PromptOption {
                key: (i + 1).to_string(),
                label,
            })
            .collect(),
    };
    Some(TerminalPrompt {
        question,
        detail,
        options,
        selected,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_menus() {
        let p = parse_prompt(
            "> Run the shell command: touch x\n\nCommand\n──────────\n\nRequesting permission for:\n   touch x\n\n\
             Run this command?\n> 1. Yes, run command\n  2. Yes, and always allow\n  3. No, cancel\n\n\
             \u{20} ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command\nesc to cancel      accept-edits",
        )
        .unwrap();
        assert_eq!(p.question, "Run this command?");
        assert_eq!(p.detail, ["Requesting permission for:", "touch x"]);
        assert_eq!((p.options.len(), p.options[2].label.as_str(), p.selected), (3, "No, cancel", 0));
        let p = parse_prompt(
            "Do you trust the contents of this project?\n\nIt needs permission.\n\n  Yes, I trust this folder\n> No, exit\n\n  ↑/↓ Navigate · enter Confirm",
        )
        .unwrap();
        assert_eq!(p.question, "Do you trust the contents of this project?");
        assert_eq!((p.options.len(), p.selected), (2, 1));
        // What the person is typing while it works isn't a menu.
        assert_eq!(parse_prompt("⣽  Running command...\n─────\n> one\n  two\n─────\nesc to cancel      auto"), None);
    }

    const PROMPT: &str = "\
 ✻ Welcome to Claude Code

> create hello.txt

╭──────────────────────────────────────────────────────╮
│ Create file                                          │
│ ╭──────────────────────────────────────────────────╮ │
│ │ hello.txt                                        │ │
│ │ hi                                               │ │
│ ╰──────────────────────────────────────────────────╯ │
│ Do you want to create hello.txt?                     │
│ ❯ 1. Yes                                             │
│   2. Yes, allow all edits during this session        │
│      (shift+tab)                                     │
│   3. No, and tell Claude what to do differently (esc)│
╰──────────────────────────────────────────────────────╯
";

    #[test]
    fn reads_a_permission_menu() {
        let p = parse_prompt(PROMPT).expect("a prompt");
        assert_eq!(p.question, "Do you want to create hello.txt?");
        assert_eq!(p.options.len(), 3);
        assert_eq!(
            p.options[0],
            PromptOption {
                key: "1".into(),
                label: "Yes".into()
            }
        );
        assert_eq!(
            p.options[1].label,
            "Yes, allow all edits during this session (shift+tab)"
        );
        assert_eq!(
            p.options[2].label,
            "No, and tell Claude what to do differently (esc)"
        );
        assert_eq!(p.detail, ["hello.txt", "hi"]);
    }

    #[test]
    fn reads_the_trust_folder_menu() {
        let screen = "\
────────────────────────────────────────────────
 Accessing workspace:

 /private/tmp/work

 Quick safety check: Is this a project you created or one you trust? (Like your own code, a
 well-known open source project, or work from your team).

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

 ❯ No, exit
   Yes, I trust this folder

 Enter to confirm · Esc to cancel
";
        let p = parse_prompt(screen).unwrap();
        assert_eq!(
            p.question,
            "Is this a project you created or one you trust?"
        );
        assert_eq!(p.detail, ["Accessing workspace:", "/private/tmp/work"]);
        assert_eq!(
            p.options
                .iter()
                .map(|o| o.label.as_str())
                .collect::<Vec<_>>(),
            ["No, exit", "Yes, I trust this folder"]
        );
        assert_eq!(p.selected, 0);
    }

    #[test]
    fn the_input_box_is_not_a_menu() {
        let screen =
            "⏺ Done.\n\n╭────────────╮\n│ ❯ next step │\n╰────────────╯\n  ? for shortcuts\n";
        assert_eq!(parse_prompt(screen), None);
    }

    #[test]
    fn unframed_menus_work_too() {
        let screen = "Bash command\n\n  rm -rf build\n  Remove the build folder\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n";
        let p = parse_prompt(screen).unwrap();
        assert_eq!(p.question, "Do you want to proceed?");
        assert_eq!(
            p.detail,
            ["Bash command", "rm -rf build", "Remove the build folder"]
        );
        assert_eq!(
            p.options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>(),
            ["1", "2"]
        );
    }

    #[test]
    fn a_numbered_list_in_a_reply_is_not_a_menu() {
        let screen = "⏺ Which approach do you prefer?\n  1. Rewrite it\n  2. Patch it\n\n> ";
        assert_eq!(parse_prompt(screen), None, "no cursor: it's text");
        assert_eq!(
            parse_prompt("Steps:\n❯ 1. one\n  2. two\n"),
            None,
            "no question"
        );
    }

    #[test]
    fn the_screen_emulator_sees_what_was_drawn() {
        let mut s = Screen::new(24, 80);
        s.feed(b"\x1b[2J\x1b[HDo you want to proceed?\r\n\x1b[1m\xe2\x9d\xaf 1. Yes\x1b[0m\r\n  2. No\r\n");
        assert_eq!(s.prompt().unwrap().options.len(), 2);
        // Answered: the menu is cleared from the screen.
        s.feed(b"\x1b[2J\x1b[H\xe2\x8f\xba Done\r\n");
        assert_eq!(s.prompt(), None);
    }
}
