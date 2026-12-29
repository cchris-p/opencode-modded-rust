use crossterm::event::{KeyEvent, MouseEvent};

use crate::api::{
    AgentInfo, LspServerStatusInfo, McpStatusInfo, MessageInfo, MessagePageResponse,
    PermissionRequestInfo, ProviderListResponse, QuestionInfo, SessionInfo, SessionStatusInfo,
    SkillSummary,
};
use std::collections::HashMap;
use std::time::Duration;

/// Deferred auxiliary data fetched off the event loop.
///
/// Used for both the initial post-draw bootstrap and the periodic 5 s refresh.
/// `None` means that field was not requested by this fetch (the periodic refresh
/// does not re-fetch providers/agents) or the bounded budget skipped it.
#[derive(Debug, Clone, Default)]
pub struct BootstrapData {
    pub providers: Option<Result<ProviderListResponse, String>>,
    pub agents: Option<Result<Vec<AgentInfo>, String>>,
    pub skills: Option<Result<Vec<SkillSummary>, String>>,
    pub sessions: Option<Result<Vec<SessionInfo>, String>>,
    pub session_status: Option<Result<HashMap<String, SessionStatusInfo>, String>>,
    pub lsp: Option<Result<Vec<LspServerStatusInfo>, String>>,
    pub mcp: Option<Result<Vec<McpStatusInfo>, String>>,
    pub git_branch: Option<String>,
    pub budget_exhausted: bool,
}

/// Initial `--session`/`--continue` history fetched off the draw path.
#[derive(Debug, Clone)]
pub struct InitialSessionSnapshot {
    pub session: SessionInfo,
    pub paged: Option<MessagePageResponse>,
    pub full_messages: Option<Vec<MessageInfo>>,
    pub full_bytes: usize,
    pub get_session: Duration,
    pub get_messages: Duration,
    pub permissions: Vec<PermissionRequestInfo>,
    pub question: Option<QuestionInfo>,
}

#[derive(Clone, Debug)]
pub enum Event {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize(u16, u16),
    Tick,
    FocusGained,
    FocusLost,
    Paste(String),
    Custom(CustomEvent),
}

#[derive(Clone, Debug)]
pub enum CustomEvent {
    Message(String),
    StreamChunk(String),
    StreamComplete,
    StreamError(String),
    /// The local server stopped answering after a successful connection.
    ServerLost,
    ToolCallStart {
        id: String,
        name: String,
    },
    ToolCallComplete {
        id: String,
        result: String,
    },
    StateChanged(StateChange),
    UpdateChecked(opencode_util::update::CheckOutcome),
    UpdateInstallFinished {
        rev: String,
        report: opencode_util::update::InstallReport,
    },
    /// Deferred startup auxiliary data arrived after the first draw.
    BootstrapLoaded(Box<BootstrapData>),
    /// Periodic background auxiliary refresh arrived.
    AuxRefreshLoaded(Box<BootstrapData>),
    /// Initial session metadata/history arrived off the draw path.
    InitialSessionLoaded {
        session_id: String,
        result: Result<Box<InitialSessionSnapshot>, String>,
    },
}

#[derive(Clone, Debug)]
pub enum StateChange {
    SessionCreated(String),
    SessionUpdated(String),
    /// A permission request was answered through the server (possibly from an
    /// external client such as Watchdog). The TUI must refresh pending prompts
    /// for the matching active session without waiting for a full transcript sync.
    PermissionReplied {
        session_id: String,
        request_id: String,
    },
    /// An incremental text/reasoning append for token-rate rendering.
    PartDelta {
        session_id: String,
        message_id: String,
        field: String,
        offset: usize,
        delta: String,
    },
    /// The server asked the TUI owning this exact active session to exit via
    /// the same clean path as Ctrl-D (FEAT-105).
    SessionCloseRequested {
        session_id: String,
    },
    SessionStatusBusy(String),
    SessionStatusIdle(String),
    SessionStatusRetrying {
        session_id: String,
        attempt: u32,
        message: String,
        next: i64,
    },
    /// A run moved to a fallback model after its primary provider failed
    /// (FEAT-110). Surfaced as a toast so the switch is visible.
    FallbackUsed {
        session_id: String,
        message: String,
    },
    SessionDeleted(String),
    ModelChanged(String),
    AgentChanged(String),
    ProviderConnected(String),
    ProviderDisconnected(String),
    McpServerStatusChanged {
        name: String,
        status: String,
    },
    TodoUpdated,
    DiffUpdated,
}

pub struct EventBus {
    tx: std::sync::mpsc::Sender<Event>,
}

impl Clone for EventBus {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _rx) = std::sync::mpsc::channel();
        Self { tx }
    }

    pub fn sender(&self) -> std::sync::mpsc::Sender<Event> {
        self.tx.clone()
    }

    pub fn send(&self, event: Event) {
        let _ = self.tx.send(event);
    }

    pub fn send_custom(&self, event: CustomEvent) {
        let _ = self.tx.send(Event::Custom(event));
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}
