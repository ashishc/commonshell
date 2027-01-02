//! Notifications, sent only when the person needs to know:
//!
//! - a session is blocked waiting for them (a question or a permission
//!   prompt), or
//! - they asked to be told (Claude calls the `notify_user` tool of `cs mcp`,
//!   which reaches this app over its owner-only socket, see `microbrowser`).
//!
//! They go only to this person: this Mac (when Commonshell isn't the focused
//! window) and, as a `notify` session event, the phones paired with this Mac
//! (`cs_remote` only serves trusted devices; each shows it when the app isn't
//! on screen). Requests are accepted only for sessions running here, and the
//! same message isn't repeated.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cs_session::{ChatItem, Manager, SessionEvent, SessionInfo, Status};
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

use crate::sessions::Events;

/// The same message for a session isn't sent again within this.
const REPEAT: Duration = Duration::from_secs(120);
/// Nor anything for that session this soon after the last one.
const BURST: Duration = Duration::from_secs(5);
const MAX_BODY: usize = 240;

pub struct Notifier {
    app: AppHandle,
    events: Events,
    manager: OnceLock<Manager>,
    /// Per session: when the last notification went out, and what it said.
    last: Mutex<HashMap<String, (Instant, String)>>,
}

impl Notifier {
    pub fn new(app: AppHandle, events: Events) -> Arc<Self> {
        Arc::new(Self {
            app,
            events,
            manager: OnceLock::new(),
            last: Mutex::default(),
        })
    }

    /// The manager exists only after its event sink, which calls [`Notifier::observe`].
    pub fn attach(&self, manager: Manager) {
        let _ = self.manager.set(manager);
    }

    /// Every session event passes here: a session that starts waiting for
    /// the person notifies them. The sink can run under the manager's lock,
    /// so the work happens on another thread.
    pub fn observe(self: &Arc<Self>, event: &SessionEvent) {
        if let SessionEvent::Status {
            id,
            status: Status::Waiting,
            ..
        } = event
        {
            let (me, id) = (self.clone(), id.clone());
            std::thread::spawn(move || me.waiting(&id));
        }
    }

    fn session(&self, id: &str) -> Option<(Manager, SessionInfo)> {
        let manager = self.manager.get()?.clone();
        let info = manager.list().into_iter().find(|s| s.id == id)?;
        Some((manager, info))
    }

    fn waiting(&self, id: &str) {
        let Some((manager, info)) = self.session(id) else {
            return;
        };
        // Terminal mode reads the menu off the screen; chat mode has the request in the log.
        let body = match &info.prompt {
            Some(p) => match p.detail.first() {
                Some(d) => format!("{} {d}", p.question),
                None => p.question.clone(),
            },
            None => manager
                .chat_log(id)
                .ok()
                .and_then(|log| log.into_iter().rev().find_map(open_request))
                .unwrap_or_else(|| "Claude is waiting for your answer.".into()),
        };
        self.send(
            &info,
            &format!("{} needs you", info.title),
            &body,
            "waiting",
        );
    }

    /// The person asked to be told (`notify_user`). Only for a session
    /// running here: anything else is refused.
    pub fn asked(
        &self,
        session_id: &str,
        title: Option<&str>,
        message: &str,
    ) -> Result<(), String> {
        let Some((_, info)) = self.session(session_id) else {
            return Err(format!(
                "no Commonshell session {session_id} is running here"
            ));
        };
        let message = message.trim();
        if message.is_empty() {
            return Err("empty message".into());
        }
        let title = title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(&info.title)
            .to_string();
        if !self.send(&info, &title, message, "asked") {
            return Err("the same notification was just sent".into());
        }
        Ok(())
    }

    /// CSPA has something for the person: a card to answer, or a project that
    /// is finished. It decides when, and whether the Mac, the phone or both.
    pub fn assistant(&self, note: &cs_assistant::engine::Note) {
        let event = SessionEvent::Notify {
            id: String::new(),
            title: note.title.clone(),
            body: shorten(&note.body),
            reason: "assistant".into(),
            at_mac: !note.phone,
            card: Some(note.card.clone().unwrap_or_else(|| note.project.clone())),
        };
        let _ = self.app.emit("session", &event);
        let _ = self.events.send(event);
        if note.mac {
            let _ = self.app.notification().builder().title(&note.title).body(shorten(&note.body)).show();
        }
    }

    /// Whether it was sent. A session blocked on a question always is (unless
    /// it is the same question again); requests are also kept `BURST` apart.
    fn send(&self, info: &SessionInfo, title: &str, body: &str, reason: &str) -> bool {
        let body = shorten(body);
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if let Some((at, said)) = last.get(&info.id) {
                let since = now.duration_since(*at);
                if (since < REPEAT && *said == body) || (reason == "asked" && since < BURST) {
                    return false;
                }
            }
            last.insert(info.id.clone(), (now, body.clone()));
        }
        let focused = tauri::Manager::get_webview_window(&self.app, "main")
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false);
        let event = SessionEvent::Notify {
            id: info.id.clone(),
            title: title.to_string(),
            body: body.clone(),
            reason: reason.to_string(),
            at_mac: focused,
            card: None,
        };
        let _ = self.app.emit("session", &event);
        let _ = self.events.send(event); // the paired phones, if any are connected
        // Blocked sessions show in the window when it's in front; something
        // the person asked to be told is shown either way.
        if !focused || reason == "asked" {
            let _ = self
                .app
                .notification()
                .builder()
                .title(title)
                .body(&body)
                .show();
        }
        true
    }
}

/// What an unanswered permission or question in the chat log asks.
fn open_request(item: ChatItem) -> Option<String> {
    let ChatItem::Permission {
        tool_name,
        description,
        input,
        decision: None,
        ..
    } = item
    else {
        return None;
    };
    if tool_name == "AskUserQuestion"
        && let Some(q) = input["questions"][0]["question"].as_str()
    {
        return Some(q.to_string());
    }
    Some(match description {
        Some(d) => format!("Allow {tool_name}: {d}?"),
        None => format!("Allow {tool_name}?"),
    })
}

fn shorten(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= MAX_BODY {
        return text;
    }
    let cut: String = text.chars().take(MAX_BODY - 1).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_name_the_question_or_the_tool() {
        let ask = ChatItem::Permission {
            request_id: "r".into(),
            tool_use_id: None,
            tool_name: "AskUserQuestion".into(),
            description: None,
            input: serde_json::json!({"questions": [{"question": "Which database?"}]}),
            suggestions: vec![],
            decision: None,
        };
        assert_eq!(open_request(ask).unwrap(), "Which database?");
        let bash = ChatItem::Permission {
            request_id: "r".into(),
            tool_use_id: None,
            tool_name: "Bash".into(),
            description: Some("Run the tests".into()),
            input: serde_json::json!({}),
            suggestions: vec![],
            decision: None,
        };
        assert_eq!(open_request(bash).unwrap(), "Allow Bash: Run the tests?");
    }

    #[test]
    fn long_messages_are_shortened_on_one_line() {
        assert_eq!(shorten("a\n  b"), "a b");
        let long = "x".repeat(500);
        assert_eq!(shorten(&long).chars().count(), MAX_BODY);
    }
}
