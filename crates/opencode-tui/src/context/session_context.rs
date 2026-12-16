use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub parent_id: Option<String>,
    pub share: Option<ShareInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShareInfo {
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: MessageRole,
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub finish: Option<String>,
    pub error: Option<String>,
    pub completed_at: Option<DateTime<Utc>>,
    pub cost: f64,
    pub tokens: TokenUsage,
    pub parts: Vec<MessagePart>,
    /// Set when the server marks a user message as accepted but not yet consumed
    /// by a run. Defaults to false; ordering falls back to the in-flight
    /// assistant position when this marker is unavailable.
    #[serde(default)]
    pub queued: bool,
    /// Set once a previously queued user message is consumed by a run. Only
    /// meaningful for messages that were observed `queued` in this view; the
    /// transcript shows an acknowledgement footer so the user can tell a queued
    /// message was actually ingested and is being considered.
    #[serde(default)]
    pub acknowledged: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub reasoning: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum MessagePart {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    File {
        path: String,
        mime: String,
    },
    Image {
        url: String,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: String,
    },
    ToolResult {
        id: String,
        result: String,
        is_error: bool,
    },
    /// A compaction marker inserted by manual `/compact` or automatic
    /// (proactive/reactive) compaction. Carries the summary that replaced the
    /// dropped history so the transcript can show that compaction happened.
    Compaction {
        summary: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct SessionContext {
    pub sessions: HashMap<String, Session>,
    pub messages: HashMap<String, Vec<Message>>,
    pub current_session_id: Option<String>,
    pub session_status: HashMap<String, SessionStatus>,
    pub session_diff: HashMap<String, Vec<DiffEntry>>,
    pub todos: HashMap<String, Vec<TodoItem>>,
}

#[derive(Clone, Debug)]
pub enum SessionStatus {
    Idle,
    Running,
    Retrying {
        message: String,
        attempt: u32,
        next: i64,
    },
}

impl Default for SessionStatus {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiffEntry {
    pub file: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TodoItem {
    pub content: String,
    pub status: TodoStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

fn message_part_bytes(part: &MessagePart) -> u64 {
    match part {
        MessagePart::Text { text } | MessagePart::Reasoning { text } => text.len() as u64,
        MessagePart::File { path, mime } => (path.len() as u64).saturating_add(mime.len() as u64),
        MessagePart::Image { url } => url.len() as u64,
        MessagePart::ToolCall {
            id,
            name,
            arguments,
        } => (id.len() as u64)
            .saturating_add(name.len() as u64)
            .saturating_add(arguments.len() as u64),
        MessagePart::ToolResult { result, .. } => result.len() as u64,
        MessagePart::Compaction { summary } => summary.len() as u64,
    }
}

impl SessionContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current_session(&self) -> Option<&Session> {
        self.current_session_id
            .as_ref()
            .and_then(|id| self.sessions.get(id))
    }

    pub fn current_messages(&self) -> Vec<&Message> {
        self.current_session_id
            .as_ref()
            .and_then(|id| self.messages.get(id))
            .map(|m| m.iter().collect())
            .unwrap_or_default()
    }

    /// Estimated in-memory/transcript history dimensions for a session
    /// (FEAT-102). Counts and byte estimates only; no text is retained by the
    /// telemetry sample.
    pub fn history_stats(&self, session_id: &str) -> opencode_util::perf::HistoryStats {
        let Some(messages) = self.messages.get(session_id) else {
            return opencode_util::perf::HistoryStats::default();
        };
        let mut stats = opencode_util::perf::HistoryStats {
            message_count: messages.len() as u64,
            ..Default::default()
        };
        for message in messages {
            stats.part_count = stats.part_count.saturating_add(message.parts.len() as u64);
            if matches!(message.role, MessageRole::User) {
                stats.prompt_count = stats.prompt_count.saturating_add(1);
            }
            let mut bytes = 128u64
                .saturating_add(message.id.len() as u64)
                .saturating_add(message.content.len() as u64)
                .saturating_add(message.agent.as_deref().map_or(0, |s| s.len() as u64))
                .saturating_add(message.model.as_deref().map_or(0, |s| s.len() as u64));
            for part in &message.parts {
                bytes = bytes
                    .saturating_add(64)
                    .saturating_add(message_part_bytes(part));
            }
            stats.bytes = stats.bytes.saturating_add(bytes);
        }
        stats
    }

    pub fn create_session(&mut self, title: Option<String>) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now();
        let session = Session {
            id: id.clone(),
            title: title.unwrap_or_else(|| "New Session".to_string()),
            created_at: now,
            updated_at: now,
            parent_id: None,
            share: None,
        };
        self.sessions.insert(id.clone(), session);
        self.messages.insert(id.clone(), Vec::new());
        self.session_status.insert(id.clone(), SessionStatus::Idle);
        self.current_session_id = Some(id.clone());
        id
    }

    pub fn upsert_session(&mut self, session: Session) {
        let id = session.id.clone();
        self.sessions.insert(id.clone(), session);
        self.messages.entry(id.clone()).or_default();
        self.session_status
            .entry(id.clone())
            .or_insert(SessionStatus::Idle);
        self.current_session_id = Some(id);
    }

    pub fn set_messages(&mut self, session_id: &str, messages: Vec<Message>) {
        // Carry the queued -> acknowledged transition across snapshots. A message
        // observed `queued` earlier and now no longer queued has just been
        // consumed by a run, so mark it acknowledged (and keep that state sticky
        // for the life of the in-memory session).
        let prior: Vec<Message> = self.messages.get(session_id).cloned().unwrap_or_default();
        let prior_by_id: HashMap<String, (bool, bool)> = prior
            .iter()
            .map(|m| (m.id.clone(), (m.queued, m.acknowledged)))
            .collect();
        // An optimistic queued submission uses a local id until the server
        // snapshot replaces it. When the server message arrives already
        // consumed (the turn ended before the first sync), reconcile by content
        // so the acknowledgement is not lost.
        let server_ids: std::collections::HashSet<&str> =
            messages.iter().map(|m| m.id.as_str()).collect();
        let mut pending_optimistic: Vec<(String, bool)> = prior
            .iter()
            .filter(|m| {
                m.id.starts_with("local_user_") && m.queued && !server_ids.contains(m.id.as_str())
            })
            .map(|m| (m.content.clone(), m.acknowledged))
            .collect();
        let messages = messages
            .into_iter()
            .map(|mut message| {
                if let Some((was_queued, was_acknowledged)) = prior_by_id.get(&message.id) {
                    if message.queued {
                        message.acknowledged = false;
                    } else if *was_queued || *was_acknowledged {
                        message.acknowledged = true;
                    }
                } else if !message.queued && matches!(message.role, MessageRole::User) {
                    if let Some(pos) = pending_optimistic
                        .iter()
                        .position(|(content, _)| content == &message.content)
                    {
                        message.acknowledged = true;
                        pending_optimistic.remove(pos);
                    }
                }
                message
            })
            .collect();
        self.messages.insert(session_id.to_string(), messages);
    }

    pub fn add_message(&mut self, session_id: &str, message: Message) {
        if let Some(messages) = self.messages.get_mut(session_id) {
            messages.push(message);
        }
    }

    /// Apply an incremental `message.part.delta` to an already-loaded message.
    ///
    /// `offset` is the byte offset in the target part where `delta` begins. When
    /// the local part already covers part of the delta (a full-session refetch
    /// raced ahead of the event stream, for example), the overlap is skipped so
    /// text is never duplicated. Returns `false` when the local view cannot be
    /// reconciled from this delta alone (unknown message, or a gap), which asks
    /// the caller to refetch the session.
    ///
    /// A message that already carries a terminal record (`finish`/`error`, for
    /// example an aborted turn) is immutable: the server may still have buffered
    /// deltas from the cancelled run in its event queue, and appending them here
    /// would make "thinking" continue after the UI reported the session halted
    /// (vanilla interrupt parity). Such a delta is treated as handled so the
    /// caller does not refetch for output that can never be applied.
    pub fn append_part_delta(
        &mut self,
        session_id: &str,
        message_id: &str,
        field: &str,
        offset: usize,
        delta: &str,
    ) -> bool {
        let Some(messages) = self.messages.get_mut(session_id) else {
            return false;
        };
        let Some(message) = messages.iter_mut().find(|m| m.id == message_id) else {
            return false;
        };
        if message.finish.is_some() || message.error.is_some() {
            return true;
        }
        let reasoning = field == "reasoning";
        let existing = message.parts.iter_mut().rev().find(|part| match part {
            MessagePart::Reasoning { .. } => reasoning,
            MessagePart::Text { .. } => !reasoning,
            _ => false,
        });

        let text = match existing {
            Some(MessagePart::Reasoning { text }) | Some(MessagePart::Text { text }) => text,
            _ => {
                if offset != 0 {
                    return false;
                }
                message.parts.push(if reasoning {
                    MessagePart::Reasoning {
                        text: delta.to_string(),
                    }
                } else {
                    MessagePart::Text {
                        text: delta.to_string(),
                    }
                });
                return true;
            }
        };

        let current = text.len();
        if current < offset {
            return false;
        }
        let skip = current - offset;
        if skip >= delta.len() {
            return true;
        }
        if !delta.is_char_boundary(skip) {
            return false;
        }
        text.push_str(&delta[skip..]);
        true
    }

    pub fn set_status(&mut self, session_id: &str, status: SessionStatus) {
        self.session_status.insert(session_id.to_string(), status);
    }

    pub fn status(&self, session_id: &str) -> &SessionStatus {
        self.session_status
            .get(session_id)
            .unwrap_or(&SessionStatus::Idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, role: MessageRole, content: &str, queued: bool) -> Message {
        Message {
            id: id.to_string(),
            role,
            content: content.to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued,
            acknowledged: false,
            parts: Vec::new(),
        }
    }

    #[test]
    fn queued_snapshot_then_ingest_marks_acknowledged() {
        let mut ctx = SessionContext::new();
        ctx.set_messages(
            "s",
            vec![message("u1", MessageRole::User, "queued prompt", true)],
        );
        assert!(!ctx.messages["s"][0].acknowledged);

        ctx.set_messages(
            "s",
            vec![message("u1", MessageRole::User, "queued prompt", false)],
        );
        assert!(
            ctx.messages["s"][0].acknowledged,
            "a consumed queued prompt must be marked acknowledged"
        );

        // Stays sticky across later snapshots.
        ctx.set_messages(
            "s",
            vec![message("u1", MessageRole::User, "queued prompt", false)],
        );
        assert!(ctx.messages["s"][0].acknowledged);
    }

    #[test]
    fn normal_prompt_is_not_acknowledged() {
        let mut ctx = SessionContext::new();
        ctx.set_messages(
            "s",
            vec![message("u1", MessageRole::User, "idle prompt", false)],
        );
        assert!(!ctx.messages["s"][0].acknowledged);
    }

    #[test]
    fn optimistic_queued_prompt_reconciled_by_content() {
        let mut ctx = SessionContext::new();
        ctx.set_messages(
            "s",
            vec![message(
                "local_user_1",
                MessageRole::User,
                "fast queued prompt",
                true,
            )],
        );
        // The server consumed it before the first sync, so the first server id
        // we see is already un-queued; content reconciliation keeps the ack.
        ctx.set_messages(
            "s",
            vec![message(
                "msg_server",
                MessageRole::User,
                "fast queued prompt",
                false,
            )],
        );
        assert!(ctx.messages["s"][0].acknowledged);
    }

    fn streaming_message(id: &str) -> Message {
        let mut msg = message(id, MessageRole::Assistant, "", false);
        msg.parts = vec![MessagePart::Text {
            text: String::new(),
        }];
        msg
    }

    #[test]
    fn part_delta_appends_to_trailing_text_part() {
        let mut ctx = SessionContext::new();
        ctx.set_messages("s", vec![streaming_message("a1")]);
        assert!(ctx.append_part_delta("s", "a1", "text", 0, "Hel"));
        assert!(ctx.append_part_delta("s", "a1", "text", 3, "lo"));
        match &ctx.messages["s"][0].parts[0] {
            MessagePart::Text { text } => assert_eq!(text, "Hello"),
            other => panic!("unexpected part: {other:?}"),
        }
    }

    #[test]
    fn part_delta_skips_overlap_after_refetch() {
        let mut ctx = SessionContext::new();
        // The refetch already delivered the first three bytes of the delta.
        let mut msg = streaming_message("a1");
        msg.parts = vec![MessagePart::Text {
            text: "Hel".to_string(),
        }];
        ctx.set_messages("s", vec![msg]);
        assert!(ctx.append_part_delta("s", "a1", "text", 0, "Hello"));
        match &ctx.messages["s"][0].parts[0] {
            MessagePart::Text { text } => assert_eq!(text, "Hello"),
            other => panic!("unexpected part: {other:?}"),
        }
    }

    #[test]
    fn part_delta_reports_gap_for_resync() {
        let mut ctx = SessionContext::new();
        let mut msg = streaming_message("a1");
        msg.parts = vec![MessagePart::Text {
            text: "Hi".to_string(),
        }];
        ctx.set_messages("s", vec![msg]);
        // Offset beyond what we hold means we missed earlier text.
        assert!(!ctx.append_part_delta("s", "a1", "text", 10, "later"));
        // Unknown message also asks for a refetch.
        assert!(!ctx.append_part_delta("s", "missing", "text", 0, "x"));
    }

    #[test]
    fn part_delta_creates_missing_part() {
        let mut ctx = SessionContext::new();
        let mut msg = message("a1", MessageRole::Assistant, "", false);
        msg.parts = Vec::new();
        ctx.set_messages("s", vec![msg]);
        assert!(ctx.append_part_delta("s", "a1", "reasoning", 0, "think"));
        match &ctx.messages["s"][0].parts[0] {
            MessagePart::Reasoning { text } => assert_eq!(text, "think"),
            other => panic!("unexpected part: {other:?}"),
        }
    }

    #[test]
    fn part_delta_ignored_after_message_finished() {
        // A late delta from a cancelled run must not append after the turn was
        // finalized (interrupt parity): the UI has already reported it halted.
        let mut ctx = SessionContext::new();
        let mut msg = streaming_message("a1");
        msg.parts = vec![MessagePart::Reasoning {
            text: "already thought".to_string(),
        }];
        msg.finish = Some("aborted".to_string());
        msg.error = Some("aborted".to_string());
        ctx.set_messages("s", vec![msg]);

        assert!(
            ctx.append_part_delta("s", "a1", "reasoning", 14, " more"),
            "a delta for a finished message is handled as a no-op"
        );
        match &ctx.messages["s"][0].parts[0] {
            MessagePart::Reasoning { text } => assert_eq!(text, "already thought"),
            other => panic!("unexpected part: {other:?}"),
        }
    }
}
