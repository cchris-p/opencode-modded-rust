use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::{TimeZone, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::api::{ApiClient, ForkBoundary, ProviderListResponse, SessionStatusInfo};
use crate::api::{
    McpStatusInfo, MessageInfo, PermissionRequestInfo as ApiPermissionRequestInfo,
    ProviderAuthMethodInfo, QuestionInfo as ApiQuestionInfo,
    QuestionPromptInfo as ApiQuestionPromptInfo, SessionInfo, SkillSummary,
};
use crate::app::state::AppState;
use crate::app::terminal;
use crate::command::{CommandAction, CommandRegistry};
use crate::components::{memory_banner_height, render_memory_banner};
use crate::components::{
    Agent, AgentSelectDialog, AlertDialog, CommandPalette, ForkDialog, ForkEntry, HelpDialog,
    HomeView, McpDialog, McpItem, MessageAction, MessageActionItem, MessageActionsDialog, Model,
    ModelSelectDialog, PendingScroll, PermissionAction, PermissionPrompt, Prompt,
    PromptStashDialog, ProviderDialog, QuestionOption, QuestionPrompt, QuestionRequest,
    QuestionType, ScrollEdgeRequest, SessionDeleteState, SessionExportDialog, SessionItem,
    SessionListDialog, SessionRenameDialog, SessionView, SettingsInputMode, SettingsView,
    SkillListDialog, SlashCommandPopup, StashItem, StatusDialog, StatusLine, TagDialog, TaskKind,
    TextEdit, ThemeListDialog, ThemeOption, TimelineDialog, TimelineEntry, Toast, ToastVariant,
    UpdateDialog,
};
use crate::context::keybind::LeaderKeyState;
use crate::context::{
    AppContext, McpConnectionStatus, McpServerStatus, Message, MessagePart as ContextMessagePart,
    MessageRole, Session, SessionStatus, TokenUsage, TranscriptLoadKind, UpdateNotice,
};
use crate::event::{BootstrapData, CustomEvent, Event, InitialSessionSnapshot, StateChange};
use crate::memory::{MemoryLevel, MemoryMonitor};
use crate::router::Route;
use crate::trace;
use crate::ui::{next_scroll_offset, AutoScroll, Clipboard, ContentSelection, CopyRow, Selection};
use crate::TuiExit;
use crate::{ServerReadiness, SessionResolution, SharedServerReadiness};
use opencode_util::update::{
    self, short_rev, AvailableUpdate, CheckOutcome, InstallReport, UpdateConfig,
};

// TS parity: renderer targetFps is 60, ~16ms frame budget.
const TICK_RATE_MS: u64 = 16;
const MAX_EVENTS_PER_FRAME: usize = 256;
/// Bounded messages per transcript page (FEAT-101). A single page is the
/// TUI's full working set for rendering/scrolling; older/newer pages replace it
/// on demand instead of retaining the whole session.
const TRANSCRIPT_PAGE_LIMIT: usize = 80;

/// BUG-092: total budget for the synchronous startup refresh below. Each call
/// already has a short auxiliary timeout; this additionally stops the sequence
/// from stacking several slow-but-successful calls before the first prompt.
const BOOTSTRAP_REFRESH_BUDGET: Duration = Duration::from_secs(4);

/// Minimum spacing between full-session refetches driven by streaming
/// `session.updated` events. While reasoning streams, the server emits those at
/// up to ~20/s; refetching the whole (growing) session on each event blocks the
/// TUI event loop and freezes it for the entire thinking phase (BUG-027).
/// Coalescing streaming refetches to this cadence keeps live output flowing
/// while leaving the loop time to read input and redraw.
const STREAM_SYNC_MIN_INTERVAL: Duration = Duration::from_millis(200);

/// Whether a streaming refetch may start now. When this returns false the
/// caller defers to `pending_session_sync` so a burst of `session.updated`
/// events collapses into a single refetch on a later tick (trailing-edge
/// coalescing).
fn can_start_stream_sync(last_sync: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_sync) >= STREAM_SYNC_MIN_INTERVAL
}

/// True when a server `tui.exit` request targets the TUI's active session.
///
/// A close event for any other session id must be ignored so one session's
/// close request can never close another session's TUI.
fn session_close_matches_active(active_session_id: Option<&str>, requested: &str) -> bool {
    active_session_id == Some(requested)
}

/// True when `session_id` is `active_session_id` or descends from it through
/// parent links. Used so an external reply to a child/subagent permission ask
/// refreshes the parent session's TUI prompt without touching unrelated sessions.
fn is_session_or_descendant(
    session_id: &str,
    active_session_id: &str,
    parent_of: impl Fn(&str) -> Option<String>,
) -> bool {
    let mut current = session_id.to_string();
    for _ in 0..16 {
        if current == active_session_id {
            return true;
        }
        match parent_of(&current) {
            Some(parent) if !parent.is_empty() && parent != current => current = parent,
            _ => return false,
        }
    }
    false
}

#[derive(Clone, Copy, Debug, Default)]
struct TranscriptOptions {
    include_thinking: bool,
    include_tool_details: bool,
    include_assistant_metadata: bool,
}

#[derive(Clone, Debug)]
enum PageLoadKind {
    Latest,
    Older,
    Newer,
    Jump(String),
}

#[derive(Clone, Debug)]
struct PendingSubmit {
    input: String,
    shell_mode: bool,
    agent: Option<String>,
    model: Option<String>,
    variant: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmitGate {
    ServerConnecting,
    SessionResolving,
    ServerFailed,
}

fn submit_gate(server_state: &ServerReadiness, continue_settled: bool) -> Option<SubmitGate> {
    match server_state {
        ServerReadiness::Failed(_) => Some(SubmitGate::ServerFailed),
        ServerReadiness::Connecting => Some(SubmitGate::ServerConnecting),
        ServerReadiness::Ready if !continue_settled => Some(SubmitGate::SessionResolving),
        ServerReadiness::Ready => None,
    }
}

fn merge_restored_input(existing: &str, restored: &str) -> String {
    if existing.trim().is_empty() || existing == restored {
        restored.to_string()
    } else {
        format!("{restored}\n{existing}")
    }
}

#[derive(Clone, Debug)]
struct PendingPageLoad {
    session_id: String,
    kind: PageLoadKind,
    queued_at: Instant,
}

#[derive(Clone, Debug)]
struct PendingQuestionFlow {
    id: String,
    session_id: String,
    /// BUG-056: true when the pending ask comes from a child (`task` subagent)
    /// session rather than the session the operator is viewing.
    from_subagent: bool,
    steps: Vec<ApiQuestionPromptInfo>,
    answers: Vec<Vec<String>>,
    current_index: usize,
    reviewing: bool,
    submitting: bool,
}

impl PendingQuestionFlow {
    /// BUG-058: answers are index-addressed so revisiting an earlier question
    /// replaces its value instead of appending/popping the tail.
    fn store_answer(&mut self, index: usize, answer: Vec<String>) {
        if index >= self.answers.len() {
            self.answers.resize(index + 1, Vec::new());
        }
        self.answers[index] = answer;
    }
}

/// BUG-058: target step for Tab/Shift+Tab. `step_count` questions plus a review
/// step, clamped to the valid range; single-question requests have no target.
fn clamped_question_index(current: usize, delta: isize, step_count: usize) -> usize {
    if step_count <= 1 {
        return 0;
    }
    (current as isize + delta).clamp(0, step_count as isize) as usize
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SettingsConfirmation {
    SetWorkspaceDefault { model_ref: String },
    ResetWorkspaceDefault,
}

pub struct App {
    context: Arc<AppContext>,
    state: AppState,
    terminal: terminal::Tui,
    event_rx: Receiver<Event>,
    event_tx: Sender<Event>,
    prompt: Prompt,
    settings_view: SettingsView,
    selection: Selection,
    session_view: Option<SessionView>,
    active_session_id: Option<String>,
    command_palette: CommandPalette,
    slash_popup: SlashCommandPopup,
    leader_state: LeaderKeyState,
    model_select: ModelSelectDialog,
    agent_select: AgentSelectDialog,
    alert_dialog: AlertDialog,
    pending_settings_confirmation: Option<SettingsConfirmation>,
    help_dialog: HelpDialog,
    session_list_dialog: SessionListDialog,
    session_rename_dialog: SessionRenameDialog,
    session_export_dialog: SessionExportDialog,
    prompt_stash_dialog: PromptStashDialog,
    skill_list_dialog: SkillListDialog,
    theme_list_dialog: ThemeListDialog,
    status_dialog: StatusDialog,
    mcp_dialog: McpDialog,
    timeline_dialog: TimelineDialog,
    message_actions_dialog: MessageActionsDialog,
    fork_dialog: ForkDialog,
    provider_dialog: ProviderDialog,
    tag_dialog: TagDialog,
    update_dialog: UpdateDialog,
    update_config: UpdateConfig,
    installed_info: update::InstalledInfo,
    pending_update: Option<AvailableUpdate>,
    applied_update_rev: Option<String>,
    update_check_in_flight: bool,
    last_update_check: Instant,
    permission_prompt: PermissionPrompt,
    question_prompt: QuestionPrompt,
    toast: Toast,
    /// Advisory system-memory pressure monitor (warning/critical banner).
    memory: MemoryMonitor,
    /// Last session the user viewed, retained across routes so a crash path can
    /// print an exact `--session <id>` resume command even from Home.
    last_session_id: Option<String>,
    /// Set when the local server stopped answering; changes the exit message.
    server_lost: bool,
    /// Snapshot of rendered screen lines for text selection copy.
    screen_lines: Vec<String>,
    /// Content-line anchored selection for the session transcript (FEAT-072).
    transcript_selection: Option<ContentSelection>,
    /// Rendered transcript lines keyed by absolute content line while a
    /// transcript selection is active, so a copy can span multiple viewports.
    transcript_lines: HashMap<usize, String>,
    /// Copy plan for each rendered transcript line (code fences vs normal text).
    transcript_copy_rows: HashMap<usize, CopyRow>,
    /// Edge auto-scroll state for a held selection drag.
    auto_scroll: AutoScroll,
    /// Last pointer position from a drag event, reused while the pointer is held.
    drag_pointer: Option<(u16, u16)>,
    available_models: HashSet<String>,
    model_variants: HashMap<String, Vec<String>>,
    model_variant_selection: HashMap<String, Option<String>>,
    /// True when the model was set explicitly for this launch (`--model`). An
    /// explicit choice always wins over the model a resumed session recorded,
    /// so `--model` keeps working as an override.
    explicit_model_override: bool,
    /// Workspace default model (product/launch/config), used for new sessions
    /// and for existing sessions without a recorded model.
    base_model: Option<String>,
    pending_question_flow: Option<PendingQuestionFlow>,
    pending_initial_submit: bool,
    pending_submits: VecDeque<PendingSubmit>,
    continue_resolution: Option<Arc<std::sync::Mutex<SessionResolution>>>,
    continue_settled: bool,
    server_readiness: Option<SharedServerReadiness>,
    server_failure_surfaced: bool,
    pending_session_sync: Option<String>,
    pending_page_load: Option<PendingPageLoad>,
    initial_session_id: Option<String>,
    initial_history_requested: Option<String>,
    startup_work_started: bool,
    last_session_sync: Instant,
    last_aux_sync: Instant,
    aux_refresh_in_flight: bool,
    event_caused_change: bool,
}

impl App {
    pub fn new(launch: crate::TuiLaunch) -> anyhow::Result<Self> {
        let (event_tx, event_rx) = mpsc::channel();
        let event_tx_input = event_tx.clone();
        let workspace_dir = std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        // FEAT-053: load workspace config once and seed display toggles from it.
        // FEAT-048: the same config exposes the experimental background-subagent
        // capability, resolved the same way the server does (env or project config).
        let config =
            opencode_config::load_config(std::path::Path::new(&workspace_dir)).unwrap_or_default();
        trace::startup_phase("tui_config");
        let configured_model = config
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_string);
        opencode_util::perf::configure(
            config.perf_telemetry.as_ref().and_then(|perf| perf.enabled),
        );
        let context = Arc::new(AppContext::new_with_config(&config));
        *context.directory.write() = workspace_dir.clone();
        if let Some(model) = configured_model.as_deref() {
            context.set_model_selection(model.to_string(), provider_from_model(model));
        }
        context.set_experimental_background_subagents(config.experimental_background_subagents());
        context.set_paste_summary_enabled(config.paste_summary_enabled());
        let terminal = terminal::init()?;
        trace::startup_phase("tui_terminal");
        let mut prompt = Prompt::new(context.clone())
            .with_placeholder("Ask anything... \"Fix a TODO in the codebase\"");
        let mut pending_initial_submit = false;
        let mut initial_session_id: Option<String> = None;
        let mut explicit_model_override = false;

        let workspace_identity = context.directory.read().clone();

        let base_url = launch.base_url.trim().to_string();
        let base_url = if base_url.is_empty() {
            "http://localhost:3000".to_string()
        } else {
            base_url
        };
        let api_client = Arc::new(ApiClient::new(base_url.clone(), workspace_identity));
        context.set_api_client(api_client);
        spawn_server_event_listener(event_tx.clone(), base_url);
        let continue_resolution = launch.continue_resolution.clone();
        if continue_resolution.is_some() {
            context.set_session_resolving(true);
        }
        let server_readiness = launch.server_readiness.clone();
        let initial_server_state = match &server_readiness {
            Some(shared) => shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
            None => ServerReadiness::Ready,
        };
        context.set_server_state(initial_server_state);

        if let Some(agent) = launch
            .agent
            .as_deref()
            .map(str::trim)
            .filter(|agent| !agent.is_empty())
        {
            context.set_agent(agent.to_string());
        }
        if let Some(model) = launch
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
        {
            context.set_model_selection(model.to_string(), provider_from_model(model));
            context.set_model_variant(None);
            explicit_model_override = true;
        }
        if let Some(session_id) = launch
            .session
            .as_deref()
            .map(str::trim)
            .filter(|session_id| !session_id.is_empty())
        {
            initial_session_id = Some(session_id.to_string());
            context.navigate(Route::Session {
                session_id: session_id.to_string(),
            });
        }
        if let Some(initial_prompt) = launch
            .prompt
            .as_deref()
            .map(str::trim)
            .filter(|prompt| !prompt.is_empty())
        {
            prompt.set_input(initial_prompt.to_string());
            pending_initial_submit = true;
        }
        {
            let theme = context.theme.read().clone();
            let agent = context.current_agent.read().clone();
            prompt.set_spinner_color(agent_color_from_name(&theme, &agent));
        }

        let tick_rate = Duration::from_millis(TICK_RATE_MS);
        thread::spawn(move || {
            let mut last_tick = Instant::now();

            loop {
                let timeout = tick_rate
                    .checked_sub(last_tick.elapsed())
                    .unwrap_or(tick_rate);

                if crossterm::event::poll(timeout).unwrap_or(false) {
                    let event = match crossterm::event::read() {
                        Ok(crossterm::event::Event::Key(key)) => Some(Event::Key(key)),
                        Ok(crossterm::event::Event::Mouse(mouse))
                            if !matches!(mouse.kind, crossterm::event::MouseEventKind::Moved) =>
                        {
                            Some(Event::Mouse(mouse))
                        }
                        Ok(crossterm::event::Event::Resize(w, h)) => Some(Event::Resize(w, h)),
                        Ok(crossterm::event::Event::FocusGained) => Some(Event::FocusGained),
                        Ok(crossterm::event::Event::FocusLost) => Some(Event::FocusLost),
                        Ok(crossterm::event::Event::Paste(s)) => Some(Event::Paste(s)),
                        _ => None,
                    };

                    if let Some(e) = event {
                        if event_tx_input.send(e).is_err() {
                            break;
                        }
                    }
                }

                if last_tick.elapsed() >= tick_rate {
                    if event_tx_input.send(Event::Tick).is_err() {
                        break;
                    }
                    last_tick = Instant::now();
                }
            }
        });

        let update_config = UpdateConfig::from_env();
        let installed_info = update::installed_info(&update_config);
        let mut app = Self {
            context,
            state: AppState::default(),
            terminal,
            event_rx,
            event_tx: event_tx.clone(),
            prompt,
            settings_view: SettingsView::new(),
            selection: Selection::new(),
            session_view: None,
            active_session_id: None,
            command_palette: CommandPalette::new(),
            slash_popup: SlashCommandPopup::new(),
            leader_state: LeaderKeyState::new(),
            model_select: ModelSelectDialog::new(),
            agent_select: AgentSelectDialog::new(),
            alert_dialog: AlertDialog::info(""),
            pending_settings_confirmation: None,
            help_dialog: HelpDialog::new(),
            session_list_dialog: SessionListDialog::new(),
            session_rename_dialog: SessionRenameDialog::new(),
            session_export_dialog: SessionExportDialog::new(),
            prompt_stash_dialog: PromptStashDialog::new(),
            skill_list_dialog: SkillListDialog::new(),
            theme_list_dialog: ThemeListDialog::new(),
            status_dialog: StatusDialog::new(),
            mcp_dialog: McpDialog::new(),
            timeline_dialog: TimelineDialog::new(),
            message_actions_dialog: MessageActionsDialog::new(),
            fork_dialog: ForkDialog::new(),
            provider_dialog: ProviderDialog::new(),
            tag_dialog: TagDialog::new(),
            update_dialog: UpdateDialog::new(),
            update_config,
            installed_info,
            pending_update: None,
            applied_update_rev: None,
            update_check_in_flight: false,
            last_update_check: Instant::now(),
            permission_prompt: PermissionPrompt::new(),
            question_prompt: QuestionPrompt::new(),
            toast: Toast::new(),
            memory: MemoryMonitor::from_env(),
            last_session_id: None,
            server_lost: false,
            screen_lines: Vec::new(),
            transcript_selection: None,
            transcript_lines: HashMap::new(),
            transcript_copy_rows: HashMap::new(),
            auto_scroll: AutoScroll::new(),
            drag_pointer: None,
            available_models: HashSet::new(),
            model_variants: HashMap::new(),
            model_variant_selection: HashMap::new(),
            explicit_model_override,
            base_model: configured_model,
            pending_question_flow: None,
            pending_initial_submit,
            pending_submits: VecDeque::new(),
            continue_settled: continue_resolution.is_none(),
            continue_resolution,
            server_readiness,
            server_failure_surfaced: false,
            pending_session_sync: None,
            pending_page_load: None,
            initial_session_id: None,
            initial_history_requested: None,
            startup_work_started: false,
            last_session_sync: Instant::now(),
            last_aux_sync: Instant::now(),
            aux_refresh_in_flight: false,
            event_caused_change: true,
        };

        // BUG-143 stage A: show the existing session shell immediately and load
        // its history in the background with a visible loading state. No
        // session/bootstrap network calls may run before the first draw.
        if let Some(session_id) = initial_session_id {
            app.context
                .session
                .write()
                .begin_transcript_load(&session_id, TranscriptLoadKind::Initial);
            app.initial_session_id = Some(session_id);
        }
        if app.context.session_resolving() {
            app.toast
                .show(ToastVariant::Info, "Resolving previous session…", 3000);
        }
        app.sync_prompt_spinner_style();
        app.sync_prompt_spinner_state();
        let _ = app.start_update_check(false);
        trace::startup_phase("tui_app_new");

        Ok(app)
    }

    pub fn run(&mut self) -> anyhow::Result<TuiExit> {
        self.draw()?;
        trace::startup_phase("first_draw");
        trace::startup_phase("input_ready");
        trace::startup_emit("input_ready");
        let mut last_iteration = Instant::now();

        while !matches!(self.state, AppState::Exiting | AppState::Detaching) {
            trace::record_iteration();
            trace::sync_session(self.active_session_id.as_deref());
            let loop_gap = last_iteration.elapsed();
            last_iteration = Instant::now();
            if loop_gap >= Duration::from_millis(50) {
                trace::record_starvation(loop_gap);
            }

            let mut should_draw = self.sync_startup_state()?;
            let mut frame_scrolled = false;

            let first_event = match self
                .event_rx
                .recv_timeout(Duration::from_millis(TICK_RATE_MS))
            {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };

            if let Some(event) = first_event {
                if event_is_scroll(&event) {
                    frame_scrolled = true;
                    trace::record_scroll_event();
                }
                self.handle_event(&event)?;
                should_draw |= self.event_caused_change;

                let mut deferred_mouse_move: Option<Event> = None;
                for _ in 0..MAX_EVENTS_PER_FRAME {
                    let next = match self.event_rx.try_recv() {
                        Ok(next) => next,
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            self.state = AppState::Exiting;
                            break;
                        }
                    };

                    let is_mouse_move = matches!(
                        next,
                        Event::Mouse(crossterm::event::MouseEvent {
                            kind: crossterm::event::MouseEventKind::Moved,
                            ..
                        })
                    );

                    if is_mouse_move {
                        deferred_mouse_move = Some(next);
                        continue;
                    }

                    if let Some(moved) = deferred_mouse_move.take() {
                        self.handle_event(&moved)?;
                        should_draw |= self.event_caused_change;
                    }

                    if event_is_scroll(&next) {
                        frame_scrolled = true;
                        trace::record_scroll_event();
                    }
                    self.handle_event(&next)?;
                    should_draw |= self.event_caused_change;
                }

                if let Some(moved) = deferred_mouse_move {
                    self.handle_event(&moved)?;
                    should_draw |= self.event_caused_change;
                }
            }

            self.capture_scroll_edge_page_request();
            should_draw |= self.event_caused_change;
            if should_draw {
                let draw_started = Instant::now();
                self.draw()?;
                let draw_elapsed = draw_started.elapsed();
                trace::record_draw(draw_elapsed);
                if frame_scrolled {
                    trace::record_scroll_draw(draw_elapsed);
                }
            }
            if self.pending_page_load.is_some() && self.process_pending_page_load() {
                let draw_started = Instant::now();
                self.draw()?;
                trace::record_draw(draw_started.elapsed());
            }
        }

        let session_id = match self.context.current_route() {
            Route::Session { session_id } => Some(session_id),
            _ => self.last_session_id.clone(),
        };
        let exit = if self.state == AppState::Detaching {
            TuiExit::Detach { session_id }
        } else if self.server_lost {
            TuiExit::ServerLost { session_id }
        } else {
            TuiExit::Exit { session_id }
        };
        terminal::restore()?;
        Ok(exit)
    }

    fn handle_event(&mut self, event: &Event) -> anyhow::Result<()> {
        self.event_caused_change = true;
        if matches!(event, Event::Key(_)) {
            trace::record_key();
        }

        match event {
            Event::Key(key) => {
                // Handle inline permission prompt before dialogs
                if self.permission_prompt.is_open {
                    match key.code {
                        KeyCode::Char('y') | KeyCode::Enter => {
                            if let Some(request) = self.permission_prompt.current_request().cloned()
                            {
                                self.respond_to_permission(&request.id, "once", None);
                            }
                        }
                        KeyCode::Char('n') => {
                            if let Some(request) = self.permission_prompt.current_request().cloned()
                            {
                                self.respond_to_permission(&request.id, "reject", None);
                            }
                        }
                        KeyCode::Char('a') => {
                            if let Some(request) = self.permission_prompt.current_request().cloned()
                            {
                                self.respond_to_permission(&request.id, "always", None);
                            }
                        }
                        KeyCode::Char('p') => {
                            if let Some(request) = self.permission_prompt.current_request().cloned()
                            {
                                self.respond_to_permission(&request.id, "permanent", None);
                            }
                        }
                        KeyCode::Esc => {
                            if let Some(request) = self.permission_prompt.current_request().cloned()
                            {
                                self.respond_to_permission(&request.id, "reject", None);
                            }
                        }
                        _ => {}
                    }
                    return Ok(());
                }

                // Handle inline question prompt before dialogs
                if self.question_prompt.is_open {
                    if self.matches_keybind("input_paste", *key) {
                        self.paste_clipboard_to_prompt();
                        return Ok(());
                    }
                    match key.code {
                        KeyCode::Tab => self.navigate_question_flow(1),
                        KeyCode::BackTab => self.navigate_question_flow(-1),
                        KeyCode::Up => self.question_prompt.move_up(),
                        KeyCode::Down => self.question_prompt.move_down(),
                        KeyCode::Left => {
                            if key.modifiers.contains(KeyModifiers::ALT) {
                                self.question_prompt.move_word_left();
                            } else {
                                self.question_prompt.move_left();
                            }
                        }
                        KeyCode::Right => {
                            if key.modifiers.contains(KeyModifiers::ALT) {
                                self.question_prompt.move_word_right();
                            } else {
                                self.question_prompt.move_right();
                            }
                        }
                        KeyCode::Home => self.question_prompt.move_home(),
                        KeyCode::End => self.question_prompt.move_end(),
                        KeyCode::Delete => self.question_prompt.delete(),
                        KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::ALT) => match c {
                            'b' | 'B' => self.question_prompt.move_word_left(),
                            'f' | 'F' => self.question_prompt.move_word_right(),
                            _ => {}
                        },
                        KeyCode::Char(' ') => self.question_prompt.space(),
                        KeyCode::Enter => {
                            if let Some((_question, answer)) = self.question_prompt.confirm() {
                                self.advance_question_flow(answer);
                            }
                        }
                        KeyCode::Esc => {
                            if !self.question_prompt.cancel_text_input() {
                                self.reject_question_flow();
                            }
                        }
                        KeyCode::Char(c) => {
                            if !key.modifiers.contains(KeyModifiers::CONTROL)
                                && !key.modifiers.contains(KeyModifiers::ALT)
                            {
                                self.question_prompt.type_char(c);
                            }
                        }
                        KeyCode::Backspace => self.question_prompt.backspace(),
                        _ => {}
                    }
                    return Ok(());
                }

                if self.handle_dialog_key(*key)? {
                    return Ok(());
                }

                // Leader key handling
                if self.leader_state.active {
                    if self.leader_state.check_timeout() {
                        // Leader timed out, fall through to normal handling
                    } else {
                        let action = match key.code {
                            KeyCode::Char('n') => Some(CommandAction::NewSession),
                            KeyCode::Char('l') => Some(CommandAction::SwitchSession),
                            KeyCode::Char('m') => Some(CommandAction::SwitchModel),
                            KeyCode::Char('a') => Some(CommandAction::SwitchAgent),
                            KeyCode::Char('t') => Some(CommandAction::SwitchTheme),
                            KeyCode::Char('b') => Some(CommandAction::ToggleSidebar),
                            KeyCode::Char('s') => Some(CommandAction::ViewStatus),
                            KeyCode::Char('q') => Some(CommandAction::Exit),
                            KeyCode::Down => Some(CommandAction::SessionChildFirst),
                            KeyCode::Up => Some(CommandAction::SessionParent),
                            KeyCode::Left => Some(CommandAction::SessionChildCycleReverse),
                            KeyCode::Right => Some(CommandAction::SessionChildCycle),
                            _ => None,
                        };
                        self.leader_state.reset();
                        if let Some(action) = action {
                            self.execute_command_action(action)?;
                        }
                        return Ok(());
                    }
                }

                // Ctrl+X starts leader key sequence
                if key.code == KeyCode::Char('x') && key.modifiers == KeyModifiers::CONTROL {
                    self.leader_state.start(KeyCode::Char('x'));
                    return Ok(());
                }

                // Ctrl+Shift+C (crossterm reports uppercase 'C' with SHIFT modifier)
                if (key.code == KeyCode::Char('C') || key.code == KeyCode::Char('c'))
                    && key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.modifiers.contains(KeyModifiers::SHIFT)
                {
                    self.copy_selection();
                    return Ok(());
                }

                // Ctrl+D quits the TUI (natural exit key); Ctrl+C clears the prompt instead.
                if key.code == KeyCode::Char('d') && key.modifiers == KeyModifiers::CONTROL {
                    self.state = AppState::Exiting;
                    return Ok(());
                }

                if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
                    // Copy only when there is a real (non-empty) selection. A plain
                    // click leaves a zero-length selection active, so `is_active()`
                    // alone would copy nothing and skip clearing the prompt. When
                    // nothing is actually selected, Ctrl+C clears the prompt input
                    // field instead of quitting the session.
                    if let Some(text) = self.selection_text() {
                        self.write_selection_to_clipboard(&text);
                        self.clear_selection();
                        return Ok(());
                    }
                    self.slash_popup.close();
                    self.prompt.clear_with_retention();
                    return Ok(());
                }

                if key.code == KeyCode::Esc {
                    if self.selection.is_active() {
                        self.clear_selection();
                        return Ok(());
                    }
                    // The `@` mention popup owns Esc while it is visible, so it
                    // dismisses instead of arming a session interrupt.
                    if self.prompt.autocomplete_visible() {
                        self.prompt.autocomplete_dismiss();
                        return Ok(());
                    }
                }

                // FEAT-048: promote a running foreground subagent to the
                // background (reference ctrl+b), only when the capability is on.
                if self.matches_keybind("session_background", *key) {
                    if self.context.experimental_background_subagents() {
                        if let Route::Session { session_id } = self.context.current_route() {
                            if let Some(client) = self.context.get_api_client() {
                                if let Err(error) = client.background_session(&session_id) {
                                    self.toast.show(
                                        ToastVariant::Error,
                                        &format!("Failed to background task: {}", error),
                                        3000,
                                    );
                                }
                            }
                        }
                    }
                    return Ok(());
                }

                if route_handles_session_interrupt(&self.context.current_route())
                    && self.matches_keybind("session_interrupt", *key)
                {
                    if self.prompt.is_shell_mode() {
                        self.prompt.exit_shell_mode();
                        self.prompt.clear_interrupt_confirmation();
                        return Ok(());
                    }
                    if let Route::Session { session_id } = self.context.current_route() {
                        let local_status = {
                            let session_ctx = self.context.session.read();
                            session_ctx.status(&session_id).clone()
                        };
                        // BUG-057: never gate the interrupt on the cached local run
                        // status. That cache can lag or desync from the server, and
                        // gating on it lets a confirmed Esc silently do nothing while
                        // the server is still running a turn. Issue the abort and let
                        // the server report `aborted:false` when nothing was running.
                        if !interrupt_ignores_cached_status(&local_status) {
                            self.prompt.clear_interrupt_confirmation();
                            return Ok(());
                        }
                        if !self.prompt.register_interrupt_keypress() {
                            // First press arms the confirmation; make the required
                            // second press unmistakable instead of relying on the
                            // subtle status-line hint (BUG-057).
                            if self.prompt.interrupt_confirmation_active() {
                                let key = self.context.keybind.read().print("session_interrupt");
                                let message = format!("Press {} again to interrupt", key);
                                let duration = self.prompt.interrupt_confirm_window_ms();
                                self.toast.show(ToastVariant::Warning, &message, duration);
                            }
                            return Ok(());
                        }
                        let Some(client) = self.context.get_api_client() else {
                            self.prompt.clear_interrupt_confirmation();
                            self.toast.show(
                                ToastVariant::Error,
                                "Cannot interrupt: no server connection",
                                3000,
                            );
                            return Ok(());
                        };
                        trace::line(format_args!(
                            "interrupt: issuing abort for session {session_id} \
                             (cached status {:?})",
                            local_status
                        ));
                        match client.abort_session(&session_id) {
                            Ok(value) => {
                                if interpret_abort_response(&value)
                                    == InterruptOutcome::NothingToInterrupt
                                {
                                    self.prompt.clear_interrupt_confirmation();
                                    // The server says nothing is running, so the
                                    // cached Running status is stale. Reconcile
                                    // status and transcript instead of leaving a
                                    // forever-thinking spinner (BUG-057).
                                    self.set_session_status(&session_id, SessionStatus::Idle);
                                    let _ = self.sync_session_from_server(&session_id);
                                    self.sync_prompt_spinner_state();
                                    self.toast.show(
                                        ToastVariant::Info,
                                        "Nothing to interrupt",
                                        2000,
                                    );
                                } else {
                                    // Keep the confirmation latched so further
                                    // Esc presses re-issue abort, but reconcile
                                    // status once in case the abort already
                                    // landed (for example after clearing the
                                    // queue, BUG-057).
                                    self.refresh_session_status_from_server(&session_id);
                                    self.sync_prompt_spinner_state();
                                }
                            }
                            Err(err) => {
                                self.prompt.clear_interrupt_confirmation();
                                self.toast.show(
                                    ToastVariant::Error,
                                    &format!("Failed to interrupt: {}", err),
                                    3000,
                                );
                            }
                        }
                        return Ok(());
                    }
                    self.prompt.clear_interrupt_confirmation();
                    return Ok(());
                }

                if self.matches_keybind("input_paste", *key) {
                    self.paste_clipboard_to_prompt();
                    return Ok(());
                }
                if self.matches_keybind("input_copy", *key) {
                    self.copy_prompt_to_clipboard();
                    return Ok(());
                }
                if self.matches_keybind("input_cut", *key) {
                    self.cut_prompt_to_clipboard();
                    return Ok(());
                }
                if self.matches_keybind("history_previous", *key) {
                    self.prompt.history_previous_entry();
                    return Ok(());
                }
                if self.matches_keybind("history_next", *key) {
                    self.prompt.history_next_entry();
                    return Ok(());
                }
                if self.matches_keybind("page_up", *key) {
                    if let Route::Session { .. } = self.context.current_route() {
                        if let Some(ref mut sv) = self.session_view {
                            sv.scroll_page_up();
                            return Ok(());
                        }
                    }
                }
                if self.matches_keybind("page_down", *key) {
                    if let Route::Session { .. } = self.context.current_route() {
                        if let Some(ref mut sv) = self.session_view {
                            sv.scroll_page_down();
                            return Ok(());
                        }
                    }
                }

                if self.matches_keybind("session_rename", *key) {
                    if matches!(self.context.current_route(), Route::Session { .. }) {
                        self.open_session_rename_dialog();
                        return Ok(());
                    }
                }

                if self.matches_keybind("update_check", *key) {
                    self.open_update_dialog();
                    return Ok(());
                }

                if self.matches_keybind("command_palette", *key) {
                    self.sync_command_palette_labels();
                    self.command_palette.open();
                    return Ok(());
                }
                if self.matches_keybind("model_cycle", *key) {
                    self.refresh_model_dialog();
                    self.model_select.open();
                    return Ok(());
                }
                if self.matches_keybind("agent_cycle", *key) {
                    self.cycle_agent(1);
                    return Ok(());
                }
                if self.matches_keybind("agent_cycle_reverse", *key) {
                    self.cycle_agent(-1);
                    return Ok(());
                }
                if self.matches_keybind("variant_cycle", *key) {
                    self.cycle_model_variant();
                    return Ok(());
                }
                if self.matches_keybind("sidebar_toggle", *key) {
                    self.context.toggle_sidebar();
                    return Ok(());
                }
                if self.matches_keybind("prompt_toggle", *key) {
                    self.context.toggle_prompt_hidden();
                    return Ok(());
                }
                if self.matches_keybind("display_thinking", *key) {
                    self.context.toggle_thinking();
                    return Ok(());
                }
                if self.matches_keybind("tool_calls", *key) {
                    self.context.toggle_tool_calls();
                    return Ok(());
                }
                if self.matches_keybind("tool_details", *key) {
                    self.context.toggle_tool_details();
                    return Ok(());
                }
                if self.matches_keybind("terminal_output", *key) {
                    self.context.toggle_terminal_output();
                    return Ok(());
                }
                if self.matches_keybind("input_delete_to_line_start", *key) {
                    self.prompt.delete_to_line_start();
                    return Ok(());
                }
                if self.matches_keybind("input_newline", *key)
                    || self.matches_keybind("input_newline_alt", *key)
                {
                    let route = self.context.current_route();
                    if matches!(route, Route::Home | Route::Session { .. }) {
                        self.prompt.insert_text("\n");
                        return Ok(());
                    }
                }
                if self.matches_keybind("help_toggle", *key) {
                    self.help_dialog.open();
                    return Ok(());
                }

                if matches!(self.context.current_route(), Route::Settings)
                    && self.handle_settings_key(*key)
                {
                    return Ok(());
                }

                // Slash command popup: open when '/' is typed at position 0
                if key.code == KeyCode::Char('/')
                    && key.modifiers.is_empty()
                    && self.prompt.cursor_position() == 0
                    && self.prompt.get_input().is_empty()
                {
                    self.slash_popup.open();
                    return Ok(());
                }

                let route = self.context.current_route();
                match route {
                    Route::Home | Route::Session { .. } => {
                        if key.code == KeyCode::Enter && key.modifiers.is_empty() {
                            if !self.prompt.autocomplete_accept() {
                                self.submit_prompt()?;
                            }
                        } else if prompt_should_handle_key(*key) {
                            self.prompt.handle_key(*key);
                        }
                    }
                    _ => {
                        if prompt_should_handle_key(*key) {
                            self.prompt.handle_key(*key);
                        }
                    }
                }
            }
            Event::Resize(_, _) => {
                self.terminal.autoresize()?;
            }
            Event::Mouse(mouse_event) => {
                use crossterm::event::{MouseButton, MouseEventKind};
                match mouse_event.kind {
                    MouseEventKind::Down(button) => {
                        let col = mouse_event.column;
                        let row = mouse_event.row;

                        if button == MouseButton::Right {
                            // Right-click copies selection (if any) then clears it
                            if self.selection.is_active() {
                                self.copy_selection();
                            }
                            return Ok(());
                        }

                        if self.permission_prompt.is_open {
                            self.permission_prompt.handle_click(col, row);
                            if let Some(action) = self.permission_prompt.take_pending_action() {
                                if let Some(request) =
                                    self.permission_prompt.current_request().cloned()
                                {
                                    match action {
                                        PermissionAction::Approve => {
                                            self.respond_to_permission(&request.id, "once", None);
                                        }
                                        PermissionAction::Deny => {
                                            self.respond_to_permission(&request.id, "reject", None);
                                        }
                                        PermissionAction::ApproveAlways => {
                                            self.respond_to_permission(&request.id, "always", None);
                                        }
                                        PermissionAction::ApprovePermanent => {
                                            self.respond_to_permission(
                                                &request.id,
                                                "permanent",
                                                None,
                                            );
                                        }
                                    }
                                }
                            }
                            return Ok(());
                        }

                        // Question prompt click
                        if self.question_prompt.is_open {
                            self.question_prompt.handle_click(col, row);
                            return Ok(());
                        }

                        if self.handle_dialog_mouse(mouse_event)? {
                            return Ok(());
                        }

                        if button == MouseButton::Left {
                            let in_transcript =
                                matches!(self.context.current_route(), Route::Session { .. })
                                    && self
                                        .session_view
                                        .as_ref()
                                        .is_some_and(|sv| sv.is_point_in_messages(col, row));

                            if let Route::Session { .. } = self.context.current_route() {
                                if let Some(ref mut sv) = self.session_view {
                                    sv.clear_pending_message_click();
                                    if sv.handle_sidebar_click(col, row) {
                                        return Ok(());
                                    }
                                    if sv.is_point_in_sidebar(col, row) {
                                        return Ok(());
                                    }
                                    if sv.handle_click(col, row) {
                                        return Ok(());
                                    }
                                }
                            }
                            // Clear previous selection and start a new one
                            self.clear_selection();
                            self.selection.start(row, col);
                            if in_transcript {
                                if let Some(line) = self.transcript_line_for_row(row) {
                                    self.transcript_selection =
                                        Some(ContentSelection::new(line, col));
                                    if let Some(sv) = self.session_view.as_mut() {
                                        sv.set_follow_suspended(true);
                                    }
                                }
                            }
                        }
                    }
                    MouseEventKind::ScrollUp => {
                        if self.handle_dialog_mouse(mouse_event)? {
                            return Ok(());
                        }
                        if let Some(ref mut sv) = self.session_view {
                            if !sv.scroll_sidebar_up_at(mouse_event.column, mouse_event.row) {
                                sv.scroll_up_mouse();
                            }
                        }
                    }
                    MouseEventKind::ScrollDown => {
                        if self.handle_dialog_mouse(mouse_event)? {
                            return Ok(());
                        }
                        if let Some(ref mut sv) = self.session_view {
                            if !sv.scroll_sidebar_down_at(mouse_event.column, mouse_event.row) {
                                sv.scroll_down_mouse();
                            }
                        }
                    }
                    MouseEventKind::Drag(_) => {
                        let col = mouse_event.column;
                        let row = mouse_event.row;
                        self.selection.update(row, col);
                        self.drag_pointer = Some((col, row));
                        if self.transcript_selection.is_some() {
                            if let Some(line) = self.transcript_line_for_row(row) {
                                if let Some(ts) = self.transcript_selection.as_mut() {
                                    ts.update_cursor(line, col);
                                }
                            }
                            self.update_auto_scroll_band(col, row);
                        }
                    }
                    MouseEventKind::Moved => {
                        if self.handle_dialog_mouse(mouse_event)? {
                            return Ok(());
                        }
                        let col = mouse_event.column;
                        let row = mouse_event.row;
                        let changed = if let Some(sv) = self.session_view.as_mut() {
                            sv.set_hovered_message(sv.message_at_screen(col, row))
                        } else {
                            false
                        };
                        self.event_caused_change = changed;
                    }
                    MouseEventKind::Up(_) => {
                        let was_click = self.selection.is_click();
                        self.selection.finalize();
                        // Pin the content-space endpoint to the release point so
                        // transcript copy matches the visible selection even when
                        // the final position arrived only on the Up event.
                        let line = self.transcript_line_for_row(mouse_event.row);
                        if let (Some(ts), Some(line)) = (self.transcript_selection.as_mut(), line) {
                            ts.update_cursor(line, mouse_event.column);
                        }
                        self.auto_scroll.stop();
                        self.drag_pointer = None;
                        if let Some(sv) = self.session_view.as_mut() {
                            sv.set_follow_suspended(false);
                        }
                        if was_click {
                            // A plain click (no drag) on a transcript message
                            // opens Message Actions; a drag selects text.
                            if let Some(msg_id) = self
                                .session_view
                                .as_mut()
                                .and_then(|sv| sv.take_pending_message_click())
                            {
                                self.clear_selection();
                                self.open_message_actions(&msg_id);
                            }
                        } else if let Some(sv) = self.session_view.as_mut() {
                            sv.clear_pending_message_click();
                        }
                    }
                    _ => {}
                }
            }
            Event::Paste(text) => {
                self.paste_into_active_input(&text);
            }
            Event::Custom(event) => match event {
                CustomEvent::ServerLost => {
                    // The server stopped answering after a successful
                    // connection. Leave the loop so the terminal is restored and
                    // the CLI can print the exact resume command instead of
                    // leaving the TUI frozen on a dead backend.
                    let lost_session = self.current_perf_session_id();
                    self.emit_perf_event("server_lost", lost_session.as_deref());
                    self.server_lost = true;
                    self.state = AppState::Exiting;
                    self.event_caused_change = true;
                }
                CustomEvent::StateChanged(StateChange::PermissionReplied {
                    session_id,
                    request_id: _,
                }) => {
                    // External replies (Watchdog, another client) must close the
                    // matching TUI prompt immediately, even while a turn is
                    // streaming and full transcript syncs are coalesced. A child
                    // (`task`) permission ask surfaces in its parent TUI, so
                    // refresh when the replied session is the active session or
                    // one of its descendants; unrelated sessions stay untouched.
                    if let Route::Session { session_id: active } = self.context.current_route() {
                        if active == *session_id
                            || is_session_or_descendant(session_id, &active, |candidate| {
                                self.session_parent_id(candidate)
                            })
                        {
                            let _ = self.sync_pending_interactions(&active);
                            self.sync_prompt_spinner_state();
                            self.event_caused_change = true;
                        }
                    }
                }
                CustomEvent::StateChanged(StateChange::SessionCloseRequested { session_id }) => {
                    if session_close_matches_active(
                        self.current_session_id().as_deref(),
                        session_id,
                    ) {
                        self.state = AppState::Exiting;
                        self.event_caused_change = true;
                    }
                }
                CustomEvent::StateChanged(StateChange::SessionUpdated(session_id)) => {
                    trace::record_session_updated();
                    if let Route::Session { session_id: active } = self.context.current_route() {
                        if active == *session_id {
                            if can_start_stream_sync(self.last_session_sync, Instant::now()) {
                                let _ = self.sync_session_from_server(session_id);
                                self.pending_session_sync = None;
                            } else {
                                self.pending_session_sync = Some(session_id.to_string());
                            }
                        }
                    }
                    self.sync_prompt_spinner_state();
                }
                CustomEvent::StateChanged(StateChange::PartDelta {
                    session_id,
                    message_id,
                    field,
                    offset,
                    delta,
                }) => {
                    // Apply the append to the in-memory transcript at token rate
                    // so output appears continuously instead of in refetch
                    // chunks. A gap (unknown message or missing prefix) falls
                    // back to a coalesced full refetch.
                    if let Route::Session { session_id: active } = self.context.current_route() {
                        if active == *session_id {
                            let applied =
                                self.context.session.write().append_part_delta(
                                    session_id, message_id, field, *offset, delta,
                                );
                            if applied {
                                self.event_caused_change = true;
                            } else {
                                self.pending_session_sync = Some(session_id.to_string());
                            }
                        }
                    }
                }
                CustomEvent::StateChanged(StateChange::SessionStatusBusy(session_id)) => {
                    // FUTURE-PROOFING-018: capture the trace-counter baseline for
                    // this turn so Idle can emit correlated client metrics.
                    trace::perf_turn_begin();
                    // A newly busy session means any prior confirmed interrupt has
                    // been resolved (cancelled turn drained or a queued turn
                    // started), so the pending latch can be released.
                    self.prompt.clear_interrupt_confirmation();
                    self.set_session_status(session_id, SessionStatus::Running);
                    self.sync_prompt_spinner_state();
                }
                CustomEvent::StateChanged(StateChange::SessionStatusIdle(session_id)) => {
                    self.set_session_status(session_id, SessionStatus::Idle);
                    // The turn ended; pull the final transcript immediately so the
                    // completed content appears without waiting for the periodic
                    // sync. This is a single refetch, not the streaming storm.
                    if let Route::Session { session_id: active } = self.context.current_route() {
                        if active == *session_id {
                            let _ = self.sync_session_from_server(session_id);
                            self.pending_session_sync = None;
                        }
                    }
                    let ctx = self.perf_context(Some(&session_id));
                    trace::perf_turn_end(&session_id, &ctx);
                    self.sync_prompt_spinner_state();
                }
                CustomEvent::StateChanged(StateChange::SessionStatusRetrying {
                    session_id,
                    attempt,
                    message,
                    next,
                }) => {
                    self.set_session_status(
                        session_id,
                        SessionStatus::Retrying {
                            message: message.clone(),
                            attempt: *attempt,
                            next: *next,
                        },
                    );
                    self.sync_prompt_spinner_state();
                }
                CustomEvent::StateChanged(StateChange::FallbackUsed {
                    session_id,
                    message,
                }) => {
                    let _ = session_id;
                    self.settings_view.set_last_fallback(message.clone());
                    self.toast.show(ToastVariant::Warning, &message, 8_000);
                }
                CustomEvent::UpdateChecked(outcome) => {
                    self.update_check_in_flight = false;
                    match outcome {
                        CheckOutcome::Available(update) => {
                            if self.applied_update_rev.as_deref() == Some(update.rev.as_str()) {
                                self.pending_update = None;
                                self.context.set_update_notice(None);
                                if self.update_dialog.is_open() {
                                    self.update_dialog
                                        .set_installed("Installed. Restart the session to apply.");
                                }
                                self.event_caused_change = true;
                                return Ok(());
                            }
                            let hotkey = self.context.keybind.read().print("update_check");
                            self.pending_update = Some(update.clone());
                            if update.dismissed {
                                self.context.set_update_notice(None);
                            } else {
                                let display_version = update::display_version(&update.version);
                                self.context.set_update_notice(Some(UpdateNotice {
                                    version: display_version.to_string(),
                                    rev: update.rev.clone(),
                                    hotkey: hotkey.clone(),
                                }));
                                self.toast.show(
                                    ToastVariant::Info,
                                    &format!(
                                        "Update available: {} ({}) - press {}",
                                        display_version,
                                        short_rev(&update.rev),
                                        hotkey
                                    ),
                                    6000,
                                );
                            }
                            if self.update_dialog.is_open() {
                                self.update_dialog.set_available(Some(update.clone()));
                            }
                        }
                        other => {
                            self.pending_update = None;
                            self.context.set_update_notice(None);
                            if self.update_dialog.is_open() {
                                self.update_dialog.set_available(None);
                                let status = match other {
                                    CheckOutcome::NotArtifact => Some(
                                        "This build is not managed by ort-install; update checks are unavailable."
                                            .to_string(),
                                    ),
                                    CheckOutcome::Disabled => Some(
                                        "Update checks are disabled by OPENCODE_RUST_UPDATE_CHECK."
                                            .to_string(),
                                    ),
                                    CheckOutcome::Unknown => Some(
                                        "Could not check for updates (offline, rate limited, or no token)."
                                            .to_string(),
                                    ),
                                    _ => None,
                                };
                                self.update_dialog.set_status(status);
                            }
                        }
                    }
                    self.event_caused_change = true;
                }
                CustomEvent::UpdateInstallFinished { rev, report } => {
                    self.apply_update_install_report(rev.clone(), report.clone());
                }
                CustomEvent::BootstrapLoaded(data) => {
                    self.apply_bootstrap_data((**data).clone());
                    self.event_caused_change = true;
                }
                CustomEvent::AuxRefreshLoaded(data) => {
                    self.aux_refresh_in_flight = false;
                    self.apply_bootstrap_data((**data).clone());
                    self.event_caused_change = true;
                }
                CustomEvent::InitialSessionLoaded { session_id, result } => {
                    self.apply_initial_session_snapshot(session_id, result.clone());
                }
                _ => {}
            },
            Event::Tick => {
                let mut tick_changed = false;
                tick_changed |= self.tick_auto_scroll();
                tick_changed |= self.toast.tick(TICK_RATE_MS);
                tick_changed |= self.prompt.tick_spinner(TICK_RATE_MS);
                tick_changed |= self.sync_prompt_spinner_state();
                if let Some(level) = self.memory.maybe_sample(Instant::now()) {
                    tick_changed = true;
                    match level {
                        MemoryLevel::Warning => {
                            self.emit_perf_event("memory_pressure_warning", None)
                        }
                        MemoryLevel::Critical => {
                            self.emit_perf_event("memory_pressure_critical", None)
                        }
                        MemoryLevel::Normal => {}
                    }
                    if let Some(banner) = self.memory.banner() {
                        let toast_variant = match level {
                            MemoryLevel::Warning => ToastVariant::Warning,
                            MemoryLevel::Critical => ToastVariant::Error,
                            MemoryLevel::Normal => ToastVariant::Info,
                        };
                        let toast_ms = match level {
                            MemoryLevel::Warning => 10_000,
                            MemoryLevel::Critical => 20_000,
                            MemoryLevel::Normal => 3_000,
                        };
                        self.toast.show(toast_variant, &banner.text, toast_ms);
                    }
                }
                if self.update_config.enabled
                    && self.update_config.interval.as_secs() > 0
                    && !self.update_check_in_flight
                    && self.last_update_check.elapsed() >= self.update_config.interval
                {
                    let _ = self.start_update_check(false);
                }

                if self.pending_initial_submit && !self.prompt.get_input().trim().is_empty() {
                    self.pending_initial_submit = false;
                    self.submit_prompt()?;
                    tick_changed = true;
                }

                let route = self.context.current_route();
                if let Route::Session { session_id } = route {
                    if self.pending_session_sync.as_deref() == Some(session_id.as_str())
                        && can_start_stream_sync(self.last_session_sync, Instant::now())
                    {
                        if self.sync_session_from_server(&session_id).is_ok() {
                            tick_changed = true;
                            self.pending_session_sync = None;
                        }
                    }
                    // While a turn is streaming, in-place `message.part.delta`
                    // appends keep the transcript current; a periodic full
                    // refetch during the stream could reset the local text to a
                    // slightly older server snapshot and drop already-rendered
                    // deltas. The idle sync and structural updates cover
                    // completion, so only poll periodically when not running.
                    let streaming = matches!(
                        self.context.session.read().status(&session_id),
                        SessionStatus::Running
                    );
                    if !streaming && self.last_session_sync.elapsed() >= Duration::from_secs(2) {
                        if self.sync_session_from_server(&session_id).is_ok() {
                            tick_changed = true;
                        }
                    }
                } else {
                    self.pending_session_sync = None;
                    self.permission_prompt.close();
                    self.question_prompt.close();
                    self.pending_question_flow = None;
                    self.context.set_pending_permissions(0);
                }
                if aux_refresh_due(self.last_aux_sync.elapsed(), self.aux_refresh_in_flight) {
                    self.last_aux_sync = Instant::now();
                    self.aux_refresh_in_flight = true;
                    self.spawn_aux_refresh_fetch();
                }
                self.event_caused_change = tick_changed;
            }
            _ => {}
        }

        Ok(())
    }

    /// Dialog layers that should render a full-screen modal backdrop. The inline slash
    /// command menu is intentionally excluded: it is a lightweight completion popup, not
    /// a modal, and dimming the whole screen while it is open makes the prompt look
    /// disabled and the app look frozen.
    fn has_modal_dialog_layer(&self) -> bool {
        self.alert_dialog.is_open()
            || self.update_dialog.is_open()
            || self.help_dialog.is_open()
            || self.status_dialog.is_open()
            || self.session_rename_dialog.is_open()
            || self.session_export_dialog.is_open()
            || self.prompt_stash_dialog.is_open()
            || self.skill_list_dialog.is_open()
            || self.command_palette.is_open()
            || self.model_select.is_open()
            || self.agent_select.is_open()
            || self.session_list_dialog.is_open()
            || self.theme_list_dialog.is_open()
            || self.mcp_dialog.is_open()
            || self.timeline_dialog.is_open()
            || self.message_actions_dialog.is_open()
            || self.fork_dialog.is_open()
            || self.provider_dialog.is_open()
            || self.tag_dialog.is_open()
    }

    fn has_open_dialog_layer(&self) -> bool {
        self.has_modal_dialog_layer() || self.slash_popup.is_open()
    }

    fn close_top_dialog(&mut self) -> bool {
        if self.update_dialog.is_open() {
            self.update_dialog.close();
            return true;
        }
        if self.alert_dialog.is_open() {
            self.pending_settings_confirmation = None;
            self.alert_dialog.close();
            return true;
        }
        if self.help_dialog.is_open() {
            self.help_dialog.close();
            return true;
        }
        if self.status_dialog.is_open() {
            self.status_dialog.close();
            return true;
        }
        if self.session_rename_dialog.is_open() {
            self.session_rename_dialog.close();
            return true;
        }
        if self.session_export_dialog.is_open() {
            self.session_export_dialog.close();
            return true;
        }
        if self.prompt_stash_dialog.is_open() {
            self.prompt_stash_dialog.close();
            return true;
        }
        if self.skill_list_dialog.is_open() {
            self.skill_list_dialog.close();
            return true;
        }
        if self.slash_popup.is_open() {
            self.slash_popup.close();
            return true;
        }
        if self.command_palette.is_open() {
            self.command_palette.close();
            return true;
        }
        if self.model_select.is_open() {
            self.model_select.close();
            return true;
        }
        if self.agent_select.is_open() {
            self.agent_select.close();
            return true;
        }
        if self.session_list_dialog.is_open() {
            self.session_list_dialog.close();
            return true;
        }
        if self.theme_list_dialog.is_open() {
            let initial = self.theme_list_dialog.initial_theme_id().to_string();
            let _ = self.context.set_theme_by_name(&initial);
            self.theme_list_dialog.close();
            return true;
        }
        if self.mcp_dialog.is_open() {
            self.mcp_dialog.close();
            return true;
        }
        if self.timeline_dialog.is_open() {
            self.timeline_dialog.close();
            return true;
        }
        if self.message_actions_dialog.is_open() {
            self.message_actions_dialog.close();
            return true;
        }
        if self.fork_dialog.is_open() {
            self.fork_dialog.close();
            return true;
        }
        if self.provider_dialog.is_open() {
            self.provider_dialog.close();
            return true;
        }
        if self.tag_dialog.is_open() {
            self.tag_dialog.close();
            return true;
        }
        false
    }

    fn scroll_active_dialog(&mut self, up: bool) {
        if self.prompt_stash_dialog.is_open() {
            if up {
                self.prompt_stash_dialog.move_up();
            } else {
                self.prompt_stash_dialog.move_down();
            }
            return;
        }
        if self.skill_list_dialog.is_open() {
            if up {
                self.skill_list_dialog.move_up();
            } else {
                self.skill_list_dialog.move_down();
            }
            return;
        }
        if self.slash_popup.is_open() {
            if up {
                self.slash_popup.move_up();
            } else {
                self.slash_popup.move_down();
            }
            return;
        }
        if self.command_palette.is_open() {
            if up {
                self.command_palette.move_up();
            } else {
                self.command_palette.move_down();
            }
            return;
        }
        if self.model_select.is_open() {
            if up {
                self.model_select.move_up();
            } else {
                self.model_select.move_down();
            }
            return;
        }
        if self.agent_select.is_open() {
            if up {
                self.agent_select.move_up();
            } else {
                self.agent_select.move_down();
            }
            return;
        }
        if self.session_list_dialog.is_open() {
            if self.session_list_dialog.is_renaming() {
                return;
            }
            if up {
                self.session_list_dialog.move_up();
            } else {
                self.session_list_dialog.move_down();
            }
            return;
        }
        if self.theme_list_dialog.is_open() {
            if up {
                self.theme_list_dialog.move_up();
            } else {
                self.theme_list_dialog.move_down();
            }
            if let Some(theme_id) = self.theme_list_dialog.selected_theme_id() {
                let _ = self.context.set_theme_by_name(&theme_id);
            }
            return;
        }
        if self.mcp_dialog.is_open() {
            if up {
                self.mcp_dialog.move_up();
            } else {
                self.mcp_dialog.move_down();
            }
            return;
        }
        if self.timeline_dialog.is_open() {
            if up {
                self.timeline_dialog.move_up();
            } else {
                self.timeline_dialog.move_down();
            }
            return;
        }
        if self.message_actions_dialog.is_open() {
            if up {
                self.message_actions_dialog.move_up();
            } else {
                self.message_actions_dialog.move_down();
            }
            return;
        }
        if self.fork_dialog.is_open() {
            if up {
                self.fork_dialog.move_up();
            } else {
                self.fork_dialog.move_down();
            }
            return;
        }
        if self.provider_dialog.is_open() {
            if up {
                self.provider_dialog.move_up();
            } else {
                self.provider_dialog.move_down();
            }
            return;
        }
        if self.tag_dialog.is_open() {
            if up {
                self.tag_dialog.move_up();
            } else {
                self.tag_dialog.move_down();
            }
        }
    }

    fn handle_dialog_mouse(
        &mut self,
        mouse_event: &crossterm::event::MouseEvent,
    ) -> anyhow::Result<bool> {
        use crossterm::event::{MouseButton, MouseEventKind};

        if !self.has_open_dialog_layer() {
            return Ok(false);
        }

        match mouse_event.kind {
            MouseEventKind::ScrollUp => {
                self.scroll_active_dialog(true);
                self.event_caused_change = true;
                Ok(true)
            }
            MouseEventKind::ScrollDown => {
                self.scroll_active_dialog(false);
                self.event_caused_change = true;
                Ok(true)
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let area = self.terminal.size()?;
                let col = mouse_event.column;
                let row = mouse_event.row;

                // Message Actions and Fork are mouse-operable: a click on a row
                // selects and fires it, a click inside the frame is swallowed,
                // and only a backdrop click closes the dialog.
                if self.message_actions_dialog.is_open() {
                    if let Some(index) = self.message_actions_dialog.row_at(area, col, row) {
                        let enabled = self.message_actions_dialog.select_row(index);
                        if enabled {
                            self.confirm_selected_message_action();
                        }
                        self.event_caused_change = true;
                        return Ok(true);
                    }
                    if self.message_actions_dialog.contains(area, col, row) {
                        self.event_caused_change = false;
                        return Ok(true);
                    }
                }

                if self.fork_dialog.is_open() {
                    if let Some(index) = self.fork_dialog.row_at(area, col, row) {
                        self.fork_dialog.select_row(index);
                        self.confirm_selected_fork();
                        self.event_caused_change = true;
                        return Ok(true);
                    }
                    if self.fork_dialog.contains(area, col, row) {
                        self.event_caused_change = false;
                        return Ok(true);
                    }
                }

                self.event_caused_change = self.close_top_dialog();
                Ok(true)
            }
            MouseEventKind::Moved
            | MouseEventKind::Down(_)
            | MouseEventKind::Drag(_)
            | MouseEventKind::Up(_) => {
                self.event_caused_change = false;
                Ok(true)
            }
            _ => {
                self.event_caused_change = false;
                Ok(true)
            }
        }
    }

    fn handle_dialog_key(&mut self, key: KeyEvent) -> anyhow::Result<bool> {
        if self.update_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.update_dialog.close(),
                KeyCode::Enter => self.start_update_install(),
                KeyCode::Char('r') | KeyCode::Char('R')
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    if self.start_update_check(true) {
                        self.update_dialog.set_checking(true);
                    } else if !self.update_config.enabled {
                        self.update_dialog.set_status(Some(
                            "Update checks are disabled by OPENCODE_RUST_UPDATE_CHECK.".to_string(),
                        ));
                    }
                }
                KeyCode::Char('d') | KeyCode::Char('D')
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.dismiss_update();
                }
                _ => {}
            }
            return Ok(true);
        }
        if self.alert_dialog.is_open() {
            if self.pending_settings_confirmation.is_some() {
                match key.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                        self.alert_dialog.close();
                        self.confirm_pending_settings_action();
                    }
                    KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                        self.pending_settings_confirmation = None;
                        self.alert_dialog.close();
                    }
                    _ => {}
                }
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.alert_dialog.close();
                }
                KeyCode::Char('c')
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && !self.alert_dialog.message().is_empty() =>
                {
                    let _ = Clipboard::write_text(self.alert_dialog.message());
                }
                _ => {}
            }
            return Ok(true);
        }
        if self.help_dialog.is_open() {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                self.help_dialog.close();
            }
            return Ok(true);
        }
        if self.status_dialog.is_open() {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                self.status_dialog.close();
            }
            return Ok(true);
        }
        if self.session_rename_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.session_rename_dialog.close(),
                KeyCode::Backspace => self.session_rename_dialog.handle_backspace(),
                KeyCode::Delete => self.session_rename_dialog.handle_delete(),
                KeyCode::Left => {
                    if key.modifiers.contains(KeyModifiers::ALT) {
                        self.session_rename_dialog.move_word_left();
                    } else {
                        self.session_rename_dialog.move_left();
                    }
                }
                KeyCode::Right => {
                    if key.modifiers.contains(KeyModifiers::ALT) {
                        self.session_rename_dialog.move_word_right();
                    } else {
                        self.session_rename_dialog.move_right();
                    }
                }
                KeyCode::Home => self.session_rename_dialog.move_home(),
                KeyCode::End => self.session_rename_dialog.move_end(),
                KeyCode::Enter => {
                    if let Some((session_id, title)) = self.session_rename_dialog.confirm() {
                        if let Some(client) = self.context.get_api_client() {
                            match client.update_session_title(&session_id, &title) {
                                Ok(session) => {
                                    self.apply_updated_session(&session);
                                    let _ = self.sync_session_from_server(&session_id);
                                }
                                Err(err) => {
                                    self.alert_dialog.set_message(&format!(
                                        "Failed to rename session `{}`:\n{}",
                                        session_id, err
                                    ));
                                    self.alert_dialog.open();
                                }
                            }
                        }
                    }
                }
                KeyCode::Char(c) => {
                    if key.modifiers.contains(KeyModifiers::ALT) {
                        match c {
                            'b' | 'B' => self.session_rename_dialog.move_word_left(),
                            'f' | 'F' => self.session_rename_dialog.move_word_right(),
                            _ => {}
                        }
                    } else if !key.modifiers.contains(KeyModifiers::CONTROL) {
                        self.session_rename_dialog.handle_input(c);
                    }
                }
                _ => {}
            }
            return Ok(true);
        }
        if self.session_export_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.session_export_dialog.close(),
                KeyCode::Backspace => self.session_export_dialog.handle_backspace(),
                KeyCode::Delete => self.session_export_dialog.handle_delete(),
                KeyCode::Left => {
                    self.session_export_dialog
                        .move_left(key.modifiers.contains(KeyModifiers::ALT));
                }
                KeyCode::Right => {
                    self.session_export_dialog
                        .move_right(key.modifiers.contains(KeyModifiers::ALT));
                }
                KeyCode::Home => self.session_export_dialog.move_home(),
                KeyCode::End => self.session_export_dialog.move_end(),
                KeyCode::Tab => self.session_export_dialog.focus_next(),
                KeyCode::BackTab => self.session_export_dialog.focus_prev(),
                KeyCode::Up => self.session_export_dialog.focus_prev(),
                KeyCode::Down => self.session_export_dialog.focus_next(),
                KeyCode::Enter => {
                    if let Some(session_id) = self.session_export_dialog.session_id() {
                        let filename = self.session_export_dialog.filename().trim();
                        if filename.is_empty() {
                            self.alert_dialog
                                .set_message("Filename cannot be empty for export.");
                            self.alert_dialog.open();
                        } else {
                            let options = self.transcript_options_from_export_dialog();
                            match self.export_session_to_file(session_id, filename, options) {
                                Ok(path) => {
                                    let display_path = export_path_display(&path);
                                    self.alert_dialog.set_message(&format!(
                                        "Session exported to:\n{}",
                                        display_path
                                    ));
                                    self.alert_dialog.open();
                                    self.session_export_dialog.close();
                                }
                                Err(err) => {
                                    self.alert_dialog.set_message(&format!(
                                        "Failed to export session:\n{}",
                                        err
                                    ));
                                    self.alert_dialog.open();
                                }
                            }
                        }
                    }
                }
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let Some(session_id) = self.session_export_dialog.session_id() {
                        let options = self.transcript_options_from_export_dialog();
                        match self.build_session_transcript(session_id, options) {
                            Some(text) => {
                                if let Err(err) = Clipboard::write_text(&text) {
                                    self.alert_dialog.set_message(&format!(
                                        "Failed to copy transcript to clipboard:\n{}",
                                        err
                                    ));
                                    self.alert_dialog.open();
                                } else {
                                    self.alert_dialog
                                        .set_message("Session transcript copied to clipboard.");
                                    self.alert_dialog.open();
                                }
                            }
                            None => {
                                self.alert_dialog
                                    .set_message("No transcript available for current session.");
                                self.alert_dialog.open();
                            }
                        }
                    }
                }
                KeyCode::Char(c) => {
                    if key.modifiers.contains(KeyModifiers::ALT) {
                        match c {
                            'b' | 'B' => self.session_export_dialog.move_left(true),
                            'f' | 'F' => self.session_export_dialog.move_right(true),
                            _ => {}
                        }
                    } else if !key.modifiers.contains(KeyModifiers::CONTROL) {
                        self.session_export_dialog.handle_input(c);
                    }
                }
                _ => {}
            }
            return Ok(true);
        }
        if self.prompt_stash_dialog.is_open() {
            if let Some(edit) = TextEdit::from_key(key) {
                self.prompt_stash_dialog.apply_edit(edit);
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => self.prompt_stash_dialog.close(),
                KeyCode::Up => self.prompt_stash_dialog.move_up(),
                KeyCode::Down => self.prompt_stash_dialog.move_down(),
                KeyCode::Enter => {
                    if let Some(index) = self.prompt_stash_dialog.selected_index() {
                        if self.prompt.load_stash(index) {
                            self.prompt_stash_dialog.close();
                        }
                    }
                }
                KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let Some(index) = self.prompt_stash_dialog.selected_index() {
                        if self.prompt.remove_stash(index) {
                            let entries = self
                                .prompt
                                .stash_entries()
                                .iter()
                                .cloned()
                                .map(|entry| StashItem {
                                    input: entry.input,
                                    created_at: entry.created_at,
                                })
                                .collect::<Vec<_>>();
                            self.prompt_stash_dialog.set_entries(entries);
                        }
                    }
                }
                _ => {}
            }
            return Ok(true);
        }
        if self.skill_list_dialog.is_open() {
            if let Some(edit) = TextEdit::from_key(key) {
                self.skill_list_dialog.apply_edit(edit);
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => self.skill_list_dialog.close(),
                KeyCode::Up => self.skill_list_dialog.move_up(),
                KeyCode::Down => self.skill_list_dialog.move_down(),
                KeyCode::Enter => {
                    if let Some(skill) = self.skill_list_dialog.selected_skill() {
                        self.prompt.set_input(format!("/{} ", skill));
                        self.skill_list_dialog.close();
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.slash_popup.is_open() {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                // Let global control shortcuts (Ctrl-C clear, Ctrl-D quit, ...) keep
                // working while the inline menu is open; swallowing them made the TUI
                // look hard-locked with no way out.
                return Ok(false);
            }
            if let Some(edit) = TextEdit::from_key(key) {
                if matches!(edit, TextEdit::Backspace) && self.slash_popup.query().is_empty() {
                    self.slash_popup.close();
                } else {
                    self.slash_popup.apply_edit(edit);
                }
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => self.slash_popup.close(),
                KeyCode::Up => self.slash_popup.move_up(),
                KeyCode::Down => self.slash_popup.move_down(),
                KeyCode::Enter => {
                    self.slash_popup.select_current();
                    if let Some(action) = self.slash_popup.take_action() {
                        self.execute_command_action(action)?;
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.command_palette.is_open() {
            if let Some(edit) = TextEdit::from_key(key) {
                self.command_palette.apply_edit(edit);
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => self.command_palette.close(),
                KeyCode::Up => self.command_palette.move_up(),
                KeyCode::Down => self.command_palette.move_down(),
                KeyCode::Enter => {
                    let action = self.command_palette.selected_action();
                    self.command_palette.close();
                    if let Some(action) = action {
                        self.execute_command_action(action)?;
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.model_select.is_open() {
            if let Some(edit) = TextEdit::from_key(key) {
                self.model_select.apply_edit(edit);
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => self.model_select.close(),
                KeyCode::Up => self.model_select.move_up(),
                KeyCode::Down => self.model_select.move_down(),
                KeyCode::Enter => {
                    if let Some(model) = self.model_select.selected_model() {
                        let model_ref = format!("{}/{}", model.provider, model.id);
                        self.select_session_model(model_ref, Some(model.provider.clone()));
                    }
                    self.model_select.close();
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.agent_select.is_open() {
            match key.code {
                KeyCode::Esc => self.agent_select.close(),
                KeyCode::Up => self.agent_select.move_up(),
                KeyCode::Down => self.agent_select.move_down(),
                KeyCode::Enter => {
                    if let Some(agent) = self.agent_select.selected_agent() {
                        self.context.set_agent(agent.name.clone());
                    }
                    self.agent_select.close();
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.session_list_dialog.is_open() {
            if self.session_list_dialog.is_renaming() {
                match key.code {
                    KeyCode::Esc => self.session_list_dialog.cancel_rename(),
                    KeyCode::Backspace => self.session_list_dialog.handle_rename_backspace(),
                    KeyCode::Delete => self.session_list_dialog.handle_rename_delete(),
                    KeyCode::Left => {
                        if key.modifiers.contains(KeyModifiers::ALT) {
                            self.session_list_dialog.rename_move_word_left();
                        } else {
                            self.session_list_dialog.rename_move_left();
                        }
                    }
                    KeyCode::Right => {
                        if key.modifiers.contains(KeyModifiers::ALT) {
                            self.session_list_dialog.rename_move_word_right();
                        } else {
                            self.session_list_dialog.rename_move_right();
                        }
                    }
                    KeyCode::Home => self.session_list_dialog.rename_move_home(),
                    KeyCode::End => self.session_list_dialog.rename_move_end(),
                    KeyCode::Enter => {
                        if let Some((session_id, title)) = self.session_list_dialog.confirm_rename()
                        {
                            if let Some(client) = self.context.get_api_client() {
                                match client.update_session_title(&session_id, &title) {
                                    Ok(session) => {
                                        self.apply_updated_session(&session);
                                        if self.active_session_id.as_deref()
                                            == Some(session_id.as_str())
                                        {
                                            let _ = self.sync_session_from_server(&session_id);
                                        }
                                    }
                                    Err(err) => {
                                        self.alert_dialog.set_message(&format!(
                                            "Failed to rename session `{}`:\n{}",
                                            session_id, err
                                        ));
                                        self.alert_dialog.open();
                                    }
                                }
                            }
                        }
                    }
                    KeyCode::Char(c) => {
                        if key.modifiers.contains(KeyModifiers::ALT) {
                            match c {
                                'b' | 'B' => self.session_list_dialog.rename_move_word_left(),
                                'f' | 'F' => self.session_list_dialog.rename_move_word_right(),
                                _ => {}
                            }
                        } else if !key.modifiers.contains(KeyModifiers::CONTROL) {
                            self.session_list_dialog.handle_rename_input(c);
                        }
                    }
                    _ => {}
                }
                return Ok(true);
            }

            if let Some(edit) = TextEdit::from_key(key) {
                if self.session_list_dialog.apply_edit(edit) {
                    self.refresh_session_list_dialog();
                }
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => self.session_list_dialog.close(),
                KeyCode::Up => self.session_list_dialog.move_up(),
                KeyCode::Down => self.session_list_dialog.move_down(),
                KeyCode::Enter => {
                    let target = self.session_list_dialog.selected_session_id();
                    self.session_list_dialog.close();
                    if let Some(session_id) = target {
                        self.context.navigate(Route::Session {
                            session_id: session_id.clone(),
                        });
                        self.ensure_session_view(&session_id);
                        let _ = self.sync_session_from_server(&session_id);
                        self.apply_session_model(&session_id);
                    }
                }
                KeyCode::Char('r') if self.matches_keybind("session_rename", key) => {
                    let _ = self.session_list_dialog.start_rename_selected();
                }
                KeyCode::Char('d') if self.matches_keybind("session_delete", key) => {
                    if let Some(state) = self.session_list_dialog.trigger_delete_selected() {
                        match state {
                            SessionDeleteState::Armed(_) => {}
                            SessionDeleteState::Confirmed(session_id) => {
                                if let Some(client) = self.context.get_api_client() {
                                    if let Err(err) = client.delete_session(&session_id) {
                                        self.alert_dialog.set_message(&format!(
                                            "Failed to delete session `{}`:\n{}",
                                            session_id, err
                                        ));
                                        self.alert_dialog.open();
                                    } else {
                                        if self.active_session_id.as_deref()
                                            == Some(session_id.as_str())
                                        {
                                            self.context.navigate(Route::Home);
                                            self.active_session_id = None;
                                            self.session_view = None;
                                            self.restore_default_model_selection();
                                        }
                                        self.refresh_session_list_dialog();
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.theme_list_dialog.is_open() {
            if let Some(edit) = TextEdit::from_key(key) {
                if self.theme_list_dialog.apply_edit(edit) {
                    if let Some(theme_id) = self.theme_list_dialog.selected_theme_id() {
                        let _ = self.context.set_theme_by_name(&theme_id);
                    }
                }
                return Ok(true);
            }
            match key.code {
                KeyCode::Esc => {
                    let initial = self.theme_list_dialog.initial_theme_id().to_string();
                    let _ = self.context.set_theme_by_name(&initial);
                    self.theme_list_dialog.close();
                }
                KeyCode::Up => {
                    self.theme_list_dialog.move_up();
                    if let Some(theme_id) = self.theme_list_dialog.selected_theme_id() {
                        let _ = self.context.set_theme_by_name(&theme_id);
                    }
                }
                KeyCode::Down => {
                    self.theme_list_dialog.move_down();
                    if let Some(theme_id) = self.theme_list_dialog.selected_theme_id() {
                        let _ = self.context.set_theme_by_name(&theme_id);
                    }
                }
                KeyCode::Enter => {
                    if let Some(theme_id) = self.theme_list_dialog.selected_theme_id() {
                        let _ = self.context.set_theme_by_name(&theme_id);
                    }
                    self.theme_list_dialog.close();
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.mcp_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.mcp_dialog.close(),
                KeyCode::Up => self.mcp_dialog.move_up(),
                KeyCode::Down => self.mcp_dialog.move_down(),
                KeyCode::Char('r') => {
                    let _ = self.refresh_mcp_dialog();
                }
                KeyCode::Char('a') => {
                    if let Some(item) = self.mcp_dialog.selected_item() {
                        if let Some(client) = self.context.get_api_client() {
                            match client.start_mcp_auth(&item.name) {
                                Ok(auth) => {
                                    self.alert_dialog.set_message(&format!(
                                        "MCP `{}` auth started:\n{}\n\nComplete OAuth, then reconnect.",
                                        item.name, auth.authorization_url
                                    ));
                                    self.alert_dialog.open();
                                }
                                Err(err) => {
                                    self.alert_dialog.set_message(&format!(
                                        "Failed to start MCP auth `{}`:\n{}",
                                        item.name, err
                                    ));
                                    self.alert_dialog.open();
                                }
                            }
                            let _ = client.authenticate_mcp(&item.name);
                            let _ = self.refresh_mcp_dialog();
                        }
                    }
                }
                KeyCode::Char('x') => {
                    if let Some(item) = self.mcp_dialog.selected_item() {
                        if let Some(client) = self.context.get_api_client() {
                            if let Err(err) = client.remove_mcp_auth(&item.name) {
                                self.alert_dialog.set_message(&format!(
                                    "Failed to clear MCP auth `{}`:\n{}",
                                    item.name, err
                                ));
                                self.alert_dialog.open();
                            }
                            let _ = self.refresh_mcp_dialog();
                        }
                    }
                }
                KeyCode::Enter => {
                    if let Some(item) = self.mcp_dialog.selected_item() {
                        if let Some(client) = self.context.get_api_client() {
                            let result = if item.status == "connected" {
                                client.disconnect_mcp(&item.name)
                            } else {
                                client.connect_mcp(&item.name)
                            };
                            if let Err(err) = result {
                                self.alert_dialog.set_message(&format!(
                                    "Failed to toggle MCP `{}`:\n{}",
                                    item.name, err
                                ));
                                self.alert_dialog.open();
                            }
                            let _ = self.refresh_mcp_dialog();
                        }
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.timeline_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.timeline_dialog.close(),
                KeyCode::Up => self.timeline_dialog.move_up(),
                KeyCode::Down => self.timeline_dialog.move_down(),
                KeyCode::Home => self.timeline_dialog.select_first(),
                KeyCode::End => self.timeline_dialog.select_last(),
                KeyCode::PageUp => self.timeline_dialog.page_up(),
                KeyCode::PageDown => self.timeline_dialog.page_down(),
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    if let Some(msg_id) = self.timeline_dialog.selected_message_id() {
                        let msg_id = msg_id.to_string();
                        self.timeline_dialog.close();
                        self.open_message_actions(&msg_id);
                    }
                }
                KeyCode::Enter => {
                    if let Some(msg_id) = self.timeline_dialog.selected_message_id() {
                        let msg_id = msg_id.to_string();
                        self.timeline_dialog.close();
                        self.jump_to_message(&msg_id);
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.message_actions_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.message_actions_dialog.close(),
                KeyCode::Up => self.message_actions_dialog.move_up(),
                KeyCode::Down => self.message_actions_dialog.move_down(),
                KeyCode::Enter => self.confirm_selected_message_action(),
                _ => {}
            }
            return Ok(true);
        }

        if self.fork_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.fork_dialog.close(),
                KeyCode::Up => self.fork_dialog.move_up(),
                KeyCode::Down => self.fork_dialog.move_down(),
                KeyCode::Enter => self.confirm_selected_fork(),
                _ => {}
            }
            return Ok(true);
        }

        if self.provider_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.provider_dialog.close(),
                KeyCode::Up => self.provider_dialog.move_up(),
                KeyCode::Down => self.provider_dialog.move_down(),
                KeyCode::Enter => {
                    if let Some(provider) = self.provider_dialog.selected_provider() {
                        self.provider_dialog.selected_provider = Some(provider.clone());
                        self.provider_dialog.input_mode = true;
                    }
                }
                _ => {}
            }
            return Ok(true);
        }

        if self.tag_dialog.is_open() {
            match key.code {
                KeyCode::Esc => self.tag_dialog.close(),
                KeyCode::Up => self.tag_dialog.move_up(),
                KeyCode::Down => self.tag_dialog.move_down(),
                KeyCode::Char(' ') => self.tag_dialog.toggle_selection(),
                KeyCode::Enter => self.tag_dialog.close(),
                _ => {}
            }
            return Ok(true);
        }

        Ok(false)
    }

    fn execute_command_action(&mut self, action: CommandAction) -> anyhow::Result<()> {
        match action {
            CommandAction::SubmitPrompt => self.submit_prompt()?,
            CommandAction::ClearPrompt => self.prompt.clear_with_retention(),
            CommandAction::PasteClipboard => self.paste_clipboard_to_prompt(),
            CommandAction::CopyPrompt => self.copy_prompt_to_clipboard(),
            CommandAction::CutPrompt => self.cut_prompt_to_clipboard(),
            CommandAction::HistoryPrevious => self.prompt.history_previous_entry(),
            CommandAction::HistoryNext => self.prompt.history_next_entry(),
            CommandAction::ToggleSidebar => self.context.toggle_sidebar(),
            CommandAction::ToggleHeader => self.context.toggle_header(),
            CommandAction::ToggleScrollbar => self.context.toggle_scrollbar(),
            CommandAction::ScrollToBottom => {
                let older_page = self
                    .current_session_id()
                    .and_then(|id| {
                        self.context
                            .session
                            .read()
                            .transcript_window(&id)
                            .map(|window| (id, window.has_newer))
                    })
                    .filter(|(_, has_newer)| *has_newer)
                    .map(|(id, _)| id);
                if let Some(session_id) = older_page {
                    let _ = self.request_page_load(&session_id, PageLoadKind::Latest);
                } else if let Some(sv) = self.session_view.as_mut() {
                    sv.scroll_to_bottom();
                }
            }
            CommandAction::SwitchSession => {
                self.refresh_session_list_dialog();
                self.session_list_dialog
                    .open(self.active_session_id.as_deref());
            }
            CommandAction::RenameSession => {
                self.open_session_rename_dialog();
            }
            CommandAction::ExportSession => {
                self.open_session_export_dialog();
            }
            CommandAction::SessionChildFirst => {
                self.navigate_session_child_first();
            }
            CommandAction::SessionParent => {
                self.navigate_session_parent();
            }
            CommandAction::SessionChildCycle => {
                self.navigate_session_child_cycle(1);
            }
            CommandAction::SessionChildCycleReverse => {
                self.navigate_session_child_cycle(-1);
            }
            CommandAction::PromptStashPush => {
                if self.prompt.stash_current() {
                    self.alert_dialog.set_message("Prompt stashed.");
                    self.alert_dialog.open();
                } else {
                    self.alert_dialog
                        .set_message("Prompt is empty, nothing to stash.");
                    self.alert_dialog.open();
                }
            }
            CommandAction::PromptStashList => {
                self.open_prompt_stash_dialog();
            }
            CommandAction::PromptSkillList => {
                self.open_skill_list_dialog();
            }
            CommandAction::InsertSkill(name) => {
                self.prompt.set_input(format!("/{} ", name));
            }
            CommandAction::SwitchTheme => {
                self.refresh_theme_list_dialog();
                let current_theme = self.context.current_theme_name();
                self.theme_list_dialog.open(&current_theme);
            }
            CommandAction::CycleVariant => {
                self.cycle_model_variant();
            }
            CommandAction::ToggleAppearance => {
                let _ = self.context.toggle_theme_mode();
            }
            CommandAction::ViewStatus => {
                self.refresh_status_dialog();
                self.status_dialog.open();
            }
            CommandAction::ToggleMcp => {
                let _ = self.refresh_mcp_dialog();
                self.mcp_dialog.open();
            }
            CommandAction::ToggleTips => {
                self.context.toggle_tips_hidden();
            }
            CommandAction::TogglePrompt => {
                self.context.toggle_prompt_hidden();
            }
            CommandAction::SwitchModel => {
                self.refresh_model_dialog();
                self.model_select.open();
            }
            CommandAction::SwitchAgent => {
                self.refresh_agent_dialog();
                self.agent_select.open();
            }
            CommandAction::NewSession => {
                self.context.navigate(Route::Home);
                self.active_session_id = None;
                self.session_view = None;
                self.restore_default_model_selection();
            }
            CommandAction::ShowHelp => {
                self.help_dialog.open();
            }
            CommandAction::ToggleCommandPalette => {
                self.sync_command_palette_labels();
                self.command_palette.open();
            }
            CommandAction::ToggleTimestamps => {
                self.context.toggle_timestamps();
            }
            CommandAction::ToggleThinking => {
                self.context.toggle_thinking();
            }
            CommandAction::ToggleToolCalls => {
                self.context.toggle_tool_calls();
            }
            CommandAction::ToggleToolDetails => {
                self.context.toggle_tool_details();
            }
            CommandAction::ToggleTerminalOutput => {
                self.context.toggle_terminal_output();
            }
            CommandAction::ToggleDensity => {
                self.context.toggle_message_density();
            }
            CommandAction::ToggleSemanticHighlight => {
                self.context.toggle_semantic_highlight();
            }
            CommandAction::ExternalEditor => {}
            CommandAction::ShareSession => {
                self.handle_share_session();
            }
            CommandAction::UnshareSession => {
                self.handle_unshare_session();
            }
            CommandAction::ForkSession => {
                self.handle_fork_session();
            }
            CommandAction::MessageActions => {
                self.handle_message_actions_command();
            }
            CommandAction::CancelQueuedPrompt => {
                self.cancel_latest_queued_prompt();
            }
            CommandAction::CompactSession => {
                self.handle_compact_session();
            }
            CommandAction::Timeline => {
                self.handle_open_timeline();
            }
            CommandAction::ListSessions | CommandAction::OpenSessionList => {
                self.refresh_session_list_dialog();
                self.session_list_dialog
                    .open(self.active_session_id.as_deref());
            }
            CommandAction::CopySession => {
                self.handle_copy_session();
            }
            CommandAction::OpenStash => {
                self.open_prompt_stash_dialog();
            }
            CommandAction::OpenSkills => {
                self.open_skill_list_dialog();
            }
            CommandAction::OpenThemeList => {
                self.refresh_theme_list_dialog();
                let current_theme = self.context.current_theme_name();
                self.theme_list_dialog.open(&current_theme);
            }
            CommandAction::CheckForUpdates => {
                self.open_update_dialog();
            }
            CommandAction::ShowStatus => {
                self.refresh_status_dialog();
                self.status_dialog.open();
            }
            CommandAction::OpenSettings => self.open_provider_settings(),
            CommandAction::ManageMcp | CommandAction::OpenMcpList => {
                let _ = self.refresh_mcp_dialog();
                self.mcp_dialog.open();
            }
            CommandAction::OpenModelList => {
                self.refresh_model_dialog();
                self.model_select.open();
            }
            CommandAction::OpenAgentList => {
                self.refresh_agent_dialog();
                self.agent_select.open();
            }
            CommandAction::Exit => self.state = AppState::Exiting,
            CommandAction::Detach => self.state = AppState::Detaching,
        }

        Ok(())
    }

    /// Route pasted text to the question answer field when a question is open,
    /// otherwise to the session prompt (which may collapse it to a summary).
    fn paste_into_active_input(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.question_prompt.is_open {
            self.question_prompt.insert_text(text);
        } else {
            self.prompt.paste_text(text);
        }
    }

    fn paste_clipboard_to_prompt(&mut self) {
        match Clipboard::read_text() {
            Ok(text) => self.paste_into_active_input(&text),
            Err(err) => {
                self.alert_dialog
                    .set_message(&format!("Failed to read clipboard:\n{}", err));
                self.alert_dialog.open();
            }
        }
    }

    fn copy_prompt_to_clipboard(&mut self) {
        let content = self.prompt.get_input().trim();
        if content.is_empty() {
            return;
        }
        if let Err(err) = Clipboard::write_text(content) {
            self.alert_dialog
                .set_message(&format!("Failed to write clipboard:\n{}", err));
            self.alert_dialog.open();
        }
    }

    fn cut_prompt_to_clipboard(&mut self) {
        let content = self.prompt.get_input().trim();
        if content.is_empty() {
            return;
        }
        if let Err(err) = Clipboard::write_text(content) {
            self.alert_dialog
                .set_message(&format!("Failed to write clipboard:\n{}", err));
            self.alert_dialog.open();
            return;
        }
        self.prompt.clear();
    }

    /// Text for the current screen/transcript selection, or `None` when the
    /// selection is empty (for example a plain click with no drag) or only
    /// whitespace. Callers use this to copy only when there is real content.
    fn selection_text(&self) -> Option<String> {
        if !self.selection.is_active() {
            return None;
        }

        // Transcript selections use content coordinates, which lets copy span a
        // session that auto-scrolled (FEAT-072) and lets fenced code blocks copy
        // their raw source instead of the wrapped, gutter-prefixed screen text.
        let text = if self.transcript_selection.is_some() {
            self.transcript_selection_text()
        } else {
            let lines = self.screen_lines.clone();
            clean_selection_text(
                self.selection
                    .get_selected_text(|row| lines.get(row as usize).cloned())
                    .as_str(),
            )
        };

        if text.trim().is_empty() {
            None
        } else {
            Some(text)
        }
    }

    /// Copy the current screen selection to clipboard and show a toast.
    fn copy_selection(&mut self) {
        let Some(text) = self.selection_text() else {
            return;
        };
        self.write_selection_to_clipboard(&text);
        self.clear_selection();
    }

    /// Build clipboard text for a transcript selection.
    ///
    /// Normal rows keep the column-clipping/cleanup behavior. Fenced code rows
    /// emit their source line verbatim; the frame and soft-wrap continuation
    /// rows are skipped. If the selection starts inside a wrapped continuation,
    /// the parent source line is included once.
    fn transcript_selection_text(&self) -> String {
        let Some(ts) = self.transcript_selection.as_ref() else {
            return String::new();
        };
        compose_transcript_selection(ts, &self.transcript_lines, &self.transcript_copy_rows)
    }

    fn write_selection_to_clipboard(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match Clipboard::write_text(text) {
            Ok(()) => {
                self.toast
                    .show(ToastVariant::Info, "Copied to clipboard", 2000);
            }
            Err(err) => {
                self.toast
                    .show(ToastVariant::Error, &format!("Copy failed: {}", err), 3000);
            }
        }
    }

    /// Clear the visible selection and any transcript-selection auto-scroll
    /// bookkeeping.
    fn clear_selection(&mut self) {
        self.selection.clear();
        self.transcript_selection = None;
        self.transcript_lines.clear();
        self.transcript_copy_rows.clear();
        self.auto_scroll.stop();
        self.drag_pointer = None;
        if let Some(sv) = self.session_view.as_mut() {
            sv.set_follow_suspended(false);
        }
    }

    /// Map a screen row in the transcript pane to an absolute content line.
    /// Rows outside the pane are clamped to its first/last visible line so a
    /// drag held at an edge keeps extending the selection.
    fn transcript_line_for_row(&self, row: u16) -> Option<usize> {
        let sv = self.session_view.as_ref()?;
        let area = sv.messages_area()?;
        if area.height == 0 {
            return None;
        }
        let bottom = area.y.saturating_add(area.height - 1);
        let clamped = row.clamp(area.y, bottom);
        Some(sv.scroll_offset() + usize::from(clamped - area.y))
    }

    /// Recompute the auto-scroll edge band from the held pointer.
    fn update_auto_scroll_band(&mut self, col: u16, row: u16) {
        let area = self.session_view.as_ref().and_then(|sv| sv.messages_area());
        match area {
            Some(area) if self.transcript_selection.is_some() => {
                self.auto_scroll
                    .update_pointer(col, row, area.x, area.y, area.width, area.height);
            }
            _ => self.auto_scroll.stop(),
        }
    }

    /// Advance edge auto-scroll by one tick. Returns true when the transcript
    /// actually moved so the frame redraws with the new content and highlight.
    fn tick_auto_scroll(&mut self) -> bool {
        if !matches!(self.context.current_route(), Route::Session { .. })
            || !self.selection.is_selecting()
            || !self.auto_scroll.is_active()
        {
            return false;
        }
        let Some((pointer_col, pointer_row)) = self.drag_pointer else {
            return false;
        };
        let (direction, lines) = self.auto_scroll.step(TICK_RATE_MS);
        if direction == 0 {
            return false;
        }

        let Some(sv) = self.session_view.as_mut() else {
            self.auto_scroll.stop();
            return false;
        };
        let offset = sv.scroll_offset();
        let max_offset = sv.scroll_limits().1;
        let Some(next_offset) = next_scroll_offset(direction, lines, offset, max_offset) else {
            self.auto_scroll.stop();
            return false;
        };
        if next_offset == offset {
            return false;
        }
        if direction < 0 {
            sv.scroll_up_by(offset - next_offset);
        } else {
            sv.scroll_down_by(next_offset - offset);
        }

        if let Some(area) = sv.messages_area() {
            if area.height > 0 {
                let bottom = area.y.saturating_add(area.height - 1);
                let clamped = pointer_row.clamp(area.y, bottom);
                let line = sv.scroll_offset() + usize::from(clamped - area.y);
                if let Some(ts) = self.transcript_selection.as_mut() {
                    ts.update_cursor(line, pointer_col);
                }
            }
        }
        true
    }

    /// Merge the freshly painted transcript viewport into the content-line
    /// buffer so a copy can include lines that have scrolled out of view.
    fn merge_transcript_lines(&mut self) {
        let Some(sv) = self.session_view.as_ref() else {
            return;
        };
        let Some(area) = sv.messages_area() else {
            return;
        };
        let offset = sv.scroll_offset();
        for row in area.y..area.y.saturating_add(area.height) {
            let Some(line) = self.screen_lines.get(row as usize) else {
                continue;
            };
            let content_line = offset.saturating_add(usize::from(row - area.y));
            self.transcript_lines.insert(content_line, line.clone());
            if let Some(copy_row) = sv.copy_row(content_line) {
                self.transcript_copy_rows
                    .insert(content_line, copy_row.clone());
            }
        }
    }

    fn current_session_id(&self) -> Option<String> {
        match self.context.current_route() {
            Route::Session { session_id } => Some(session_id),
            _ => self.active_session_id.clone(),
        }
    }

    /// Navigate to a session route and load it, matching the session-list
    /// Enter path. Used by subagent child navigation.
    fn navigate_to_session(&mut self, session_id: &str) {
        self.context.navigate(Route::Session {
            session_id: session_id.to_string(),
        });
        self.ensure_session_view(session_id);
        let _ = self.sync_session_from_server(session_id);
        self.apply_session_model(session_id);
        self.refresh_session_family(session_id);
    }

    fn session_parent_id(&self, session_id: &str) -> Option<String> {
        self.context
            .session
            .read()
            .sessions
            .get(session_id)
            .and_then(|session| session.parent_id.clone())
    }

    /// Enter the first child of the current session. Mirrors the reference
    /// `moveFirstChild`: from a childless session it is a no-op, and from a
    /// child session it falls back to the first sibling.
    fn navigate_session_child_first(&mut self) {
        let Some(current) = self.current_session_id() else {
            return;
        };
        let Some(client) = self.context.get_api_client() else {
            return;
        };

        let children = client.get_session_children(&current).unwrap_or_default();
        let direct: Vec<String> = children.into_iter().map(|session| session.id).collect();
        let target = if !direct.is_empty() {
            select_first_child(&direct)
        } else {
            self.session_parent_id(&current).and_then(|parent| {
                client
                    .get_session_children(&parent)
                    .ok()
                    .map(|siblings| {
                        let ids: Vec<String> =
                            siblings.into_iter().map(|session| session.id).collect();
                        select_first_sibling(&ids, &current)
                    })
                    .flatten()
            })
        };

        if let Some(target) = target {
            if target != current {
                self.navigate_to_session(&target);
            }
        }
    }

    fn navigate_session_parent(&mut self) {
        let Some(current) = self.current_session_id() else {
            return;
        };
        if let Some(parent) = self.session_parent_id(&current) {
            self.navigate_to_session(&parent);
        }
    }

    /// Cycle sibling child sessions. `direction` is +1 for the reference's
    /// "next child" (right) and -1 for "previous child" (left); it matches the
    /// reference's `findIndex(current) - direction` order.
    fn navigate_session_child_cycle(&mut self, direction: i32) {
        let Some(current) = self.current_session_id() else {
            return;
        };
        let Some(parent) = self.session_parent_id(&current) else {
            return;
        };
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        let siblings: Vec<String> = client
            .get_session_children(&parent)
            .unwrap_or_default()
            .into_iter()
            .map(|session| session.id)
            .collect();
        if let Some(target) = cycle_sibling(&siblings, &current, direction) {
            if target != current {
                self.navigate_to_session(&target);
            }
        }
    }

    /// Cache the parent's children and the session's own children so the
    /// subagent footer can show label and position without per-frame requests.
    fn refresh_session_family(&mut self, session_id: &str) {
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        let parent_id = self.session_parent_id(session_id);
        let mut session_ctx = self.context.session.write();
        if let Some(parent_id) = parent_id {
            if let Ok(siblings) = client.get_session_children(&parent_id) {
                for sibling in siblings {
                    session_ctx
                        .sessions
                        .entry(sibling.id.clone())
                        .or_insert_with(|| map_api_session(&sibling));
                }
            }
        }
        if let Ok(children) = client.get_session_children(session_id) {
            for child in children {
                session_ctx
                    .sessions
                    .entry(child.id.clone())
                    .or_insert_with(|| map_api_session(&child));
            }
        }
    }

    fn apply_update_install_report(&mut self, rev: String, report: InstallReport) {
        let message = report.message;
        if report.success {
            self.applied_update_rev = Some(rev);
            self.pending_update = None;
            self.context.set_update_notice(None);
            self.toast.show(ToastVariant::Success, &message, 8000);
            if self.update_dialog.is_open() {
                self.update_dialog.set_installed(message);
            }
        } else {
            self.toast.show(
                ToastVariant::Error,
                &format!("Update failed: {}", message),
                8000,
            );
            if self.update_dialog.is_open() {
                self.update_dialog.set_status(Some(message));
            }
        }
        self.event_caused_change = true;
    }

    fn start_update_check(&mut self, force: bool) -> bool {
        if !self.update_config.enabled || self.update_check_in_flight {
            return false;
        }
        self.update_check_in_flight = true;
        self.last_update_check = Instant::now();
        let config = self.update_config.clone();
        let event_tx = self.event_tx.clone();
        thread::spawn(move || {
            let outcome = if force {
                update::check_now(&config)
            } else {
                update::check(&config)
            };
            let _ = event_tx.send(Event::Custom(CustomEvent::UpdateChecked(outcome)));
        });
        true
    }

    fn open_update_dialog(&mut self) {
        self.installed_info = update::installed_info(&self.update_config);
        self.update_dialog.open(
            &self.installed_info.version,
            self.installed_info.rev.as_deref(),
            self.update_config.channel,
            self.pending_update.clone(),
            self.update_check_in_flight,
        );
        if self.pending_update.is_none() && !self.update_check_in_flight {
            if self.start_update_check(true) {
                self.update_dialog.set_checking(true);
            } else if !self.update_config.enabled {
                self.update_dialog.set_status(Some(
                    "Update checks are disabled by OPENCODE_RUST_UPDATE_CHECK.".to_string(),
                ));
            }
        }
    }

    fn start_update_install(&mut self) {
        let Some(update) = self.pending_update.clone() else {
            return;
        };
        if !self.update_dialog.can_install() {
            return;
        }
        self.update_dialog.set_installing(true);
        let config = self.update_config.clone();
        let event_tx = self.event_tx.clone();
        let rev = update.rev.clone();
        thread::spawn(move || {
            let report = update::install(&config, &update);
            let _ = event_tx.send(Event::Custom(CustomEvent::UpdateInstallFinished {
                rev,
                report,
            }));
        });
    }

    fn dismiss_update(&mut self) {
        if let Some(update) = self.pending_update.take() {
            update::dismiss(&self.update_config, &update.rev);
            self.context.set_update_notice(None);
            self.update_dialog.close();
            self.toast
                .show(ToastVariant::Info, "Update notice dismissed.", 2200);
        }
    }

    fn open_session_rename_dialog(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog
                .set_message("No active session to rename.");
            self.alert_dialog.open();
            return;
        };

        let title = self
            .context
            .session
            .read()
            .sessions
            .get(&session_id)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "New Session".to_string());
        self.session_rename_dialog.open(session_id, title);
    }

    fn open_session_export_dialog(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog
                .set_message("No active session to export.");
            self.alert_dialog.open();
            return;
        };

        let title = self
            .context
            .session
            .read()
            .sessions
            .get(&session_id)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "New Session".to_string());
        let default_filename = default_export_filename(&title, &session_id);
        self.session_export_dialog
            .open(session_id, default_filename);
    }

    fn open_prompt_stash_dialog(&mut self) {
        let entries = self
            .prompt
            .stash_entries()
            .iter()
            .cloned()
            .map(|entry| StashItem {
                input: entry.input,
                created_at: entry.created_at,
            })
            .collect::<Vec<_>>();
        self.prompt_stash_dialog.set_entries(entries);
        self.prompt_stash_dialog.open();
    }

    fn open_skill_list_dialog(&mut self) {
        if let Err(err) = self.refresh_skill_list_dialog() {
            self.alert_dialog
                .set_message(&format!("Failed to refresh skills:\n{}", err));
            self.alert_dialog.open();
        }
        self.skill_list_dialog.open();
    }

    fn handle_share_session(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog.set_message("No active session to share.");
            self.alert_dialog.open();
            return;
        };
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        match client.share_session(&session_id) {
            Ok(response) => {
                let _ = Clipboard::write_text(&response.url);
                self.alert_dialog.set_message(&format!(
                    "Session shared. Link copied to clipboard:\n{}",
                    response.url
                ));
                self.alert_dialog.open();
            }
            Err(err) => {
                self.alert_dialog
                    .set_message(&format!("Failed to share session:\n{}", err));
                self.alert_dialog.open();
            }
        }
    }

    fn handle_unshare_session(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog
                .set_message("No active session to unshare.");
            self.alert_dialog.open();
            return;
        };
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        match client.unshare_session(&session_id) {
            Ok(_) => {
                self.alert_dialog
                    .set_message("Session sharing link revoked.");
                self.alert_dialog.open();
            }
            Err(err) => {
                self.alert_dialog
                    .set_message(&format!("Failed to unshare session:\n{}", err));
                self.alert_dialog.open();
            }
        }
    }

    fn handle_compact_session(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog
                .set_message("No active session to compact.");
            self.alert_dialog.open();
            return;
        };
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        match client.compact_session(&session_id) {
            Ok(response) => {
                let _ = self.sync_session_from_server(&session_id);
                let message = if response.compacted {
                    "Session compacted successfully.".to_string()
                } else {
                    "Nothing to compact: no history older than the latest prompt.".to_string()
                };
                self.alert_dialog.set_message(&message);
                self.alert_dialog.open();
            }
            Err(err) => {
                self.alert_dialog
                    .set_message(&format!("Failed to compact session:\n{}", err));
                self.alert_dialog.open();
            }
        }
    }

    fn handle_copy_session(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog.set_message("No active session to copy.");
            self.alert_dialog.open();
            return;
        };
        match self.build_session_transcript(&session_id, TranscriptOptions::default()) {
            Some(text) => {
                if let Err(err) = Clipboard::write_text(&text) {
                    self.alert_dialog
                        .set_message(&format!("Failed to copy transcript to clipboard:\n{}", err));
                    self.alert_dialog.open();
                } else {
                    self.alert_dialog
                        .set_message("Session transcript copied to clipboard.");
                    self.alert_dialog.open();
                }
            }
            None => {
                self.alert_dialog
                    .set_message("No transcript available for current session.");
                self.alert_dialog.open();
            }
        }
    }

    fn handle_open_timeline(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog
                .set_message("No active session for timeline.");
            self.alert_dialog.open();
            return;
        };
        let remote = self.context.get_api_client().and_then(|client| {
            client
                .get_message_timeline_with_size(&session_id)
                .ok()
                .map(|(entries, _bytes)| entries)
        });
        let entries = if let Some(entries) = remote {
            entries
                .into_iter()
                .map(|entry| TimelineEntry {
                    message_id: entry.id,
                    role: "user".to_string(),
                    preview: entry.preview,
                    timestamp: Utc
                        .timestamp_millis_opt(entry.created_at)
                        .single()
                        .map(|dt| dt.format("%H:%M:%S").to_string())
                        .unwrap_or_default(),
                })
                .collect()
        } else {
            let session_ctx = self.context.session.read();
            session_ctx
                .messages
                .get(&session_id)
                .map(|msgs| timeline_entries_from_messages(msgs))
                .unwrap_or_default()
        };
        self.timeline_dialog.open(entries);
    }

    fn handle_fork_session(&mut self) {
        self.open_fork_dialog(None);
    }

    /// Open the parity fork dialog: Full session first, then user messages
    /// newest first. `preselect` focuses a specific user message when the fork
    /// was reached from Message Actions.
    fn open_fork_dialog(&mut self, preselect: Option<&str>) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog.set_message("No active session to fork.");
            self.alert_dialog.open();
            return;
        };
        let mut entries = vec![ForkEntry {
            boundary: ForkBoundary::FullSession,
            preview: "Full session".to_string(),
            timestamp: String::new(),
        }];
        let remote = self.context.get_api_client().and_then(|client| {
            client
                .get_message_timeline_with_size(&session_id)
                .ok()
                .map(|(entries, _bytes)| entries)
        });
        if let Some(timeline) = remote {
            for entry in timeline.iter().rev() {
                let preview = entry.preview.chars().take(60).collect::<String>();
                entries.push(ForkEntry {
                    boundary: ForkBoundary::Before(entry.id.clone()),
                    preview,
                    timestamp: Utc
                        .timestamp_millis_opt(entry.created_at)
                        .single()
                        .map(|dt| dt.format("%H:%M:%S").to_string())
                        .unwrap_or_default(),
                });
            }
        } else {
            let session_ctx = self.context.session.read();
            if let Some(msgs) = session_ctx.messages.get(&session_id) {
                for message in msgs.iter().rev().filter(|m| m.role == MessageRole::User) {
                    let preview = message
                        .content
                        .chars()
                        .take(60)
                        .collect::<String>()
                        .replace('\n', " ");
                    entries.push(ForkEntry {
                        boundary: ForkBoundary::Before(message.id.clone()),
                        preview,
                        timestamp: message.created_at.format("%H:%M:%S").to_string(),
                    });
                }
            }
        }
        self.fork_dialog.open(session_id, entries, preselect);
    }

    /// Create the fork with an explicit boundary, switch the active session to
    /// the fork, and prefill the prompt from the selected user message.
    fn perform_fork(&mut self, session_id: &str, boundary: ForkBoundary) {
        let projected_prompt = match &boundary {
            ForkBoundary::Before(message_id) => self.user_message_content(session_id, message_id),
            ForkBoundary::FullSession => None,
        };
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        match client.fork_session(session_id, boundary) {
            Ok(new_session) => {
                self.cache_session_from_api(&new_session);
                self.context.navigate(Route::Session {
                    session_id: new_session.id.clone(),
                });
                self.ensure_session_view(&new_session.id);
                let _ = self.sync_session_from_server(&new_session.id);
                if let Some(prompt) = projected_prompt {
                    self.prompt.set_input(prompt);
                }
                self.toast
                    .show(ToastVariant::Success, "Forked session", 2400);
            }
            Err(err) => {
                self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to fork session: {}", err),
                    3000,
                );
            }
        }
    }

    /// Open Message Actions for `message_id` if it is actionable.
    ///
    /// Queued user prompts are actionable so the user can cancel them without
    /// interrupting the active run. Streaming/active assistant messages remain
    /// blocked.
    fn open_message_actions(&mut self, message_id: &str) {
        let Some(session_id) = self.current_session_id() else {
            return;
        };
        let message = self.message_by_id(&session_id, message_id);
        let Some(message) = message else {
            return;
        };
        let is_user = message.role == MessageRole::User;
        if self.session_message_is_active(&session_id, &message) {
            return;
        }
        if message.queued && !is_user {
            return;
        }
        let text = message_text(&message);
        let items = message_action_items(is_user, !text.trim().is_empty(), message.queued);
        if items.is_empty() {
            return;
        }
        self.message_actions_dialog
            .open(session_id, message_id.to_string(), items);
    }

    /// Keyboard entry point: act on the focused message, or the newest message
    /// when nothing has been focused yet.
    fn handle_message_actions_command(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.alert_dialog
                .set_message("No active session for message actions.");
            self.alert_dialog.open();
            return;
        };
        let focused = self
            .session_view
            .as_ref()
            .and_then(|sv| sv.focused_message().map(|s| s.to_string()));
        let message_id = focused.or_else(|| {
            self.context
                .session
                .read()
                .messages
                .get(&session_id)
                .and_then(|messages| {
                    messages
                        .iter()
                        .rev()
                        .find(|message| message.role == MessageRole::User)
                        .or_else(|| messages.last())
                })
                .map(|message| message.id.clone())
        });
        match message_id {
            Some(message_id) => self.open_message_actions(&message_id),
            None => {
                self.alert_dialog
                    .set_message("No messages in this session.");
                self.alert_dialog.open();
            }
        }
    }

    fn run_message_action(
        &mut self,
        action: MessageAction,
        session_id: String,
        message_id: String,
    ) {
        match action {
            MessageAction::JumpTo => self.jump_to_message(&message_id),
            MessageAction::Copy => self.handle_copy_message(&session_id, &message_id),
            MessageAction::Fork => self.open_fork_dialog(Some(&message_id)),
            MessageAction::CancelQueuedPrompt => {
                self.handle_cancel_queued_prompt(&session_id, &message_id)
            }
        }
    }

    /// Confirm the focused Message Actions row. Closes the dialog and runs the
    /// action when the row is enabled; a disabled row simply closes (keyboard
    /// Enter parity). Shared by the Enter key and mouse row clicks.
    fn confirm_selected_message_action(&mut self) {
        let action = self.message_actions_dialog.selected_action();
        let session_id = self
            .message_actions_dialog
            .session_id()
            .map(|s| s.to_string());
        let message_id = self
            .message_actions_dialog
            .message_id()
            .map(|s| s.to_string());
        self.message_actions_dialog.close();
        if let (Some(action), Some(session_id), Some(message_id)) = (action, session_id, message_id)
        {
            self.run_message_action(action, session_id, message_id);
        }
    }

    /// Confirm the selected fork entry. Shared by the Enter key and mouse row
    /// clicks.
    fn confirm_selected_fork(&mut self) {
        let session_id = self.fork_dialog.session_id().map(|s| s.to_string());
        let boundary = self.fork_dialog.selected_boundary();
        self.fork_dialog.close();
        if let (Some(sid), Some(boundary)) = (session_id, boundary) {
            self.perform_fork(&sid, boundary);
        }
    }

    /// Copy the full text of a selected message.
    fn handle_copy_message(&mut self, session_id: &str, message_id: &str) {
        let Some(message) = self.message_by_id(session_id, message_id) else {
            return;
        };
        let text = message_text(&message);
        if text.trim().is_empty() {
            self.toast
                .show(ToastVariant::Warning, "Message has no text to copy", 2400);
            return;
        }
        match Clipboard::write_text(&text) {
            Ok(()) => self
                .toast
                .show(ToastVariant::Info, "Copied to clipboard", 2000),
            Err(err) => {
                self.toast
                    .show(ToastVariant::Error, &format!("Copy failed: {}", err), 3000)
            }
        }
    }

    fn handle_cancel_queued_prompt(&mut self, session_id: &str, message_id: &str) {
        let Some(message) = self.message_by_id(session_id, message_id) else {
            self.toast.show(
                ToastVariant::Warning,
                "Queued prompt is no longer available",
                2400,
            );
            return;
        };
        if !message.queued || message.role != MessageRole::User {
            self.toast.show(
                ToastVariant::Warning,
                "Only waiting queued prompts can be cancelled",
                2400,
            );
            return;
        }
        let Some(client) = self.context.get_api_client() else {
            self.toast.show(ToastVariant::Error, "No API client", 2400);
            return;
        };
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        match client.cancel_queued_prompt(&sid, &mid) {
            Ok(value) => {
                let cancelled = value
                    .get("cancelled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if cancelled {
                    self.toast
                        .show(ToastVariant::Success, "Cancelled queued prompt", 2000);
                    let _ = self.sync_session_from_server(&sid);
                } else {
                    self.toast.show(
                        ToastVariant::Warning,
                        "Queued prompt was already sent or no longer queued",
                        3000,
                    );
                }
            }
            Err(err) => {
                self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to cancel queued prompt: {}", err),
                    3000,
                );
            }
        }
    }

    fn cancel_latest_queued_prompt(&mut self) {
        let Some(session_id) = self.current_session_id() else {
            self.toast
                .show(ToastVariant::Warning, "No active session", 2000);
            return;
        };
        let message_id = self
            .context
            .session
            .read()
            .messages
            .get(&session_id)
            .and_then(|messages| {
                messages
                    .iter()
                    .rev()
                    .find(|m| m.role == MessageRole::User && m.queued)
                    .map(|m| m.id.clone())
            });
        let Some(message_id) = message_id else {
            self.toast
                .show(ToastVariant::Warning, "No queued prompt to cancel", 2000);
            return;
        };
        self.handle_cancel_queued_prompt(&session_id, &message_id);
    }

    fn message_by_id(&self, session_id: &str, message_id: &str) -> Option<Message> {
        self.context
            .session
            .read()
            .messages
            .get(session_id)
            .and_then(|messages| messages.iter().find(|m| m.id == message_id))
            .cloned()
    }

    fn user_message_content(&self, session_id: &str, message_id: &str) -> Option<String> {
        self.message_by_id(session_id, message_id)
            .filter(|message| message.role == MessageRole::User)
            .map(|message| message.content)
    }

    /// True for the in-flight assistant turn, which must not open a stale
    /// Message Actions menu.
    fn session_message_is_active(&self, session_id: &str, message: &Message) -> bool {
        if message.role != MessageRole::Assistant {
            return false;
        }
        let session_ctx = self.context.session.read();
        if !matches!(session_ctx.status(session_id), SessionStatus::Running) {
            return false;
        }
        session_ctx
            .messages
            .get(session_id)
            .and_then(|messages| {
                messages
                    .iter()
                    .rev()
                    .find(|m| m.role == MessageRole::Assistant)
            })
            .is_some_and(|last| last.id == message.id && message.completed_at.is_none())
    }

    fn transcript_options_from_export_dialog(&self) -> TranscriptOptions {
        TranscriptOptions {
            include_thinking: self.session_export_dialog.include_thinking,
            include_tool_details: self.session_export_dialog.include_tool_details,
            include_assistant_metadata: self.session_export_dialog.include_metadata,
        }
    }

    fn build_session_transcript(
        &self,
        session_id: &str,
        options: TranscriptOptions,
    ) -> Option<String> {
        let messages = self.full_messages_for_transcript(session_id)?;
        self.build_session_transcript_from_messages(session_id, &messages, options)
    }

    /// Explicit copy/export actions still need the complete transcript; fetch
    /// it on demand instead of keeping full histories resident. Falls back to
    /// the loaded page when no API client is available (tests/local callers).
    fn full_messages_for_transcript(&self, session_id: &str) -> Option<Vec<Message>> {
        if let Some(client) = self.context.get_api_client() {
            if let Ok((messages, bytes)) = client.get_messages_with_size(session_id) {
                trace::record_sync(Duration::ZERO, Duration::ZERO, messages.len(), bytes);
                return Some(messages.iter().map(map_api_message).collect());
            }
        }
        self.context
            .session
            .read()
            .messages
            .get(session_id)
            .cloned()
    }

    fn build_session_transcript_from_messages(
        &self,
        session_id: &str,
        messages: &[Message],
        options: TranscriptOptions,
    ) -> Option<String> {
        let session_ctx = self.context.session.read();
        let session = session_ctx.sessions.get(session_id)?;

        let mut output = String::new();
        output.push_str(&format!("# {}\n\n", session.title));
        output.push_str(&format!("**Session ID:** {}\n", session.id));
        output.push_str(&format!(
            "**Created:** {}\n",
            session.created_at.to_rfc3339()
        ));
        output.push_str(&format!(
            "**Updated:** {}\n\n",
            session.updated_at.to_rfc3339()
        ));
        output.push_str("---\n\n");

        if messages.is_empty() {
            output.push_str("_No messages_\n");
            return Some(output);
        }

        if let Some(warning) =
            transcript_incompleteness_warning(messages, session_ctx.status(session_id))
        {
            output.push_str(&warning);
            output.push_str("---\n\n");
        }

        for message in messages {
            let rendered = format_transcript_message(message, options);
            if rendered.trim().is_empty() {
                continue;
            }
            output.push_str(&rendered);
            output.push_str("---\n\n");
        }

        Some(output)
    }

    fn export_session_to_file(
        &self,
        session_id: &str,
        filename: &str,
        options: TranscriptOptions,
    ) -> anyhow::Result<PathBuf> {
        let transcript = self
            .build_session_transcript(session_id, options)
            .ok_or_else(|| {
                anyhow::anyhow!("No transcript available for session `{}`", session_id)
            })?;

        let mut path = PathBuf::from(filename.trim());
        if path.as_os_str().is_empty() {
            anyhow::bail!("filename cannot be empty");
        }
        if path.is_relative() {
            path = std::env::current_dir()?.join(path);
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(&path, transcript)?;
        Ok(path)
    }

    fn submit_prompt(&mut self) -> anyhow::Result<()> {
        let shell_mode = self.prompt.is_shell_mode();
        let command = if shell_mode {
            None
        } else {
            input_command_action(self.prompt.get_input())
        };
        if let Some(action) = command {
            let _ = self.prompt.take_input();
            return self.execute_command_action(action);
        }
        let input = self.prompt.take_input();
        if input.trim().is_empty() {
            return Ok(());
        }
        trace::startup_send_accepted();

        let agent = selected_agent(&self.context);
        let model = self.selected_model_for_prompt();
        let variant = self.context.current_model_variant();
        if let Some(gate) = submit_gate(&self.context.server_state(), self.continue_settled) {
            match gate {
                SubmitGate::ServerFailed => {
                    let error = match self.context.server_state() {
                        ServerReadiness::Failed(error) => error,
                        _ => String::new(),
                    };
                    self.restore_prompt_input(&input);
                    self.alert_dialog
                        .set_message(&format!("Local server failed to start:\n{error}"));
                    self.alert_dialog.open();
                }
                SubmitGate::ServerConnecting | SubmitGate::SessionResolving => {
                    self.queue_pending_submit(PendingSubmit {
                        input,
                        shell_mode,
                        agent,
                        model,
                        variant,
                    });
                }
            }
            return Ok(());
        }
        self.deliver_prompt(input, shell_mode, agent, model, variant, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn deliver_prompt(
        &mut self,
        input: String,
        shell_mode: bool,
        agent: Option<String>,
        model: Option<String>,
        variant: Option<String>,
        restore_on_failure: bool,
    ) -> anyhow::Result<()> {
        self.context.hide_prompt();

        if shell_mode {
            return self.submit_shell_command(input);
        }

        let Some(client) = self.context.get_api_client() else {
            if restore_on_failure {
                self.restore_prompt_input(&input);
            }
            eprintln!("API client not initialized");
            return Ok(());
        };

        match self.context.current_route() {
            Route::Home => {
                let optimistic_session_id = self.create_optimistic_session();
                let _opt_id = self.append_optimistic_user_message(
                    &optimistic_session_id,
                    &input,
                    agent.clone(),
                    model.clone(),
                    variant.clone(),
                    false,
                );
                self.context.navigate(Route::Session {
                    session_id: optimistic_session_id.clone(),
                });
                self.ensure_session_view(&optimistic_session_id);
                self.set_session_status(&optimistic_session_id, SessionStatus::Running);
                self.prompt.set_spinner_task_kind(TaskKind::LlmRequest);
                self.prompt.set_spinner_active(true);
                // Render immediately so the user sees their message before network I/O.
                let _ = self.draw();

                let session = match client.create_session(None) {
                    Ok(session) => session,
                    Err(err) => {
                        self.remove_optimistic_session(&optimistic_session_id);
                        self.context.navigate(Route::Home);
                        self.active_session_id = None;
                        self.session_view = None;
                        self.prompt.set_spinner_active(false);
                        if restore_on_failure {
                            self.restore_prompt_input(&input);
                        }
                        self.alert_dialog
                            .set_message(&format!("Failed to create session:\n{}", err));
                        self.alert_dialog.open();
                        return Ok(());
                    }
                };
                self.promote_optimistic_session(&optimistic_session_id, &session);
                self.context.navigate(Route::Session {
                    session_id: session.id.clone(),
                });
                self.ensure_session_view(&session.id);
                if let Err(err) = client.send_prompt(
                    &session.id,
                    input.clone(),
                    agent.clone(),
                    model.clone(),
                    variant.clone(),
                ) {
                    let _ = client.delete_session(&session.id);
                    self.remove_optimistic_session(&session.id);
                    self.context.navigate(Route::Home);
                    self.active_session_id = None;
                    self.session_view = None;
                    self.sync_prompt_spinner_state();
                    if restore_on_failure {
                        self.restore_prompt_input(&input);
                    }
                    self.alert_dialog
                        .set_message(&format!("Failed to send prompt:\n{}", err));
                    self.alert_dialog.open();
                    return Ok(());
                }
                self.set_session_status(&session.id, SessionStatus::Running);
                self.prompt.set_spinner_task_kind(TaskKind::LlmRequest);
                self.prompt.set_spinner_active(true);
            }
            Route::Session { session_id } => {
                // Optimistic: show user message immediately before network call.
                // If a turn is already running, the server accepts this as a
                // queued prompt, so mark it pending until it is ingested.
                let queued = !matches!(
                    self.context.session.read().status(&session_id),
                    SessionStatus::Idle
                );
                let opt_id = self.append_optimistic_user_message(
                    &session_id,
                    &input,
                    agent.clone(),
                    model.clone(),
                    variant.clone(),
                    queued,
                );
                self.set_session_status(&session_id, SessionStatus::Running);
                self.prompt.set_spinner_task_kind(TaskKind::LlmRequest);
                self.prompt.set_spinner_active(true);
                self.ensure_session_view(&session_id);
                // Render immediately so the user sees their message before network I/O.
                let _ = self.draw();
                if let Err(err) = client.send_prompt(
                    &session_id,
                    input.clone(),
                    agent.clone(),
                    model.clone(),
                    variant.clone(),
                ) {
                    self.remove_optimistic_message(&session_id, &opt_id);
                    self.set_session_status(&session_id, SessionStatus::Idle);
                    self.sync_prompt_spinner_state();
                    if restore_on_failure {
                        self.restore_prompt_input(&input);
                    }
                    self.alert_dialog
                        .set_message(&format!("Failed to send prompt:\n{}", err));
                    self.alert_dialog.open();
                    return Ok(());
                }
                let viewing_older = self
                    .context
                    .session
                    .read()
                    .transcript_window(&session_id)
                    .is_some_and(|window| window.has_newer);
                if viewing_older {
                    let _ = self.request_page_load(&session_id, PageLoadKind::Latest);
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn submit_shell_command(&mut self, command: String) -> anyhow::Result<()> {
        let command = command.trim().to_string();
        if command.is_empty() {
            return Ok(());
        }

        let Some(client) = self.context.get_api_client() else {
            eprintln!("API client not initialized");
            return Ok(());
        };

        let user_line = format!("$ {}", command);
        let agent = selected_agent(&self.context);
        let model = self.selected_model_for_prompt();
        let variant = self.context.current_model_variant();

        match self.context.current_route() {
            Route::Home => {
                let optimistic_session_id = self.create_optimistic_session();
                let _opt_id = self.append_optimistic_user_message(
                    &optimistic_session_id,
                    &user_line,
                    agent.clone(),
                    model.clone(),
                    variant.clone(),
                    false,
                );
                self.context.navigate(Route::Session {
                    session_id: optimistic_session_id.clone(),
                });
                self.ensure_session_view(&optimistic_session_id);
                let _ = self.draw();

                let session = match client.create_session(None) {
                    Ok(session) => session,
                    Err(err) => {
                        self.remove_optimistic_session(&optimistic_session_id);
                        self.context.navigate(Route::Home);
                        self.active_session_id = None;
                        self.session_view = None;
                        self.alert_dialog
                            .set_message(&format!("Failed to create session:\n{}", err));
                        self.alert_dialog.open();
                        return Ok(());
                    }
                };
                self.promote_optimistic_session(&optimistic_session_id, &session);
                self.context.navigate(Route::Session {
                    session_id: session.id.clone(),
                });
                self.ensure_session_view(&session.id);

                if let Err(err) = client.execute_shell(&session.id, command.clone(), None) {
                    self.alert_dialog
                        .set_message(&format!("Failed to execute shell command:\n{}", err));
                    self.alert_dialog.open();
                    return Ok(());
                }

                self.set_session_status(&session.id, SessionStatus::Idle);
                let _ = self.sync_session_from_server(&session.id);
            }
            Route::Session { session_id } => {
                let opt_id = self.append_optimistic_user_message(
                    &session_id,
                    &user_line,
                    agent.clone(),
                    model.clone(),
                    variant.clone(),
                    false,
                );
                self.ensure_session_view(&session_id);
                let _ = self.draw();
                if let Err(err) = client.execute_shell(&session_id, command.clone(), None) {
                    self.remove_optimistic_message(&session_id, &opt_id);
                    self.alert_dialog
                        .set_message(&format!("Failed to execute shell command:\n{}", err));
                    self.alert_dialog.open();
                    return Ok(());
                }
                self.set_session_status(&session_id, SessionStatus::Idle);
                let _ = self.sync_session_from_server(&session_id);
            }
            _ => {}
        }

        self.sync_prompt_spinner_state();
        Ok(())
    }

    fn refresh_model_dialog(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            self.context.set_has_connected_provider(false);
            return;
        };

        let Ok(providers) = client.get_config_providers() else {
            self.context.set_has_connected_provider(false);
            return;
        };
        self.apply_provider_list(providers);
    }

    fn apply_provider_list(&mut self, providers: ProviderListResponse) {
        let setup = providers.setup.clone();
        let default_model = providers.default_model.clone();
        self.settings_view.set_provider_setup(setup.clone());
        let has_connected_provider = providers.providers.iter().any(|p| !p.models.is_empty());
        self.context
            .set_has_connected_provider(has_connected_provider);

        let mut available_models = HashSet::new();
        let mut variant_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut models = Vec::new();
        let mut context_providers = Vec::new();
        for provider in providers.providers {
            let provider_id = provider.id.clone();
            let provider_name = provider.name.clone();
            let mut provider_models = Vec::new();
            for model in provider.models {
                let model_id = model.id;
                let model_name = model.name;
                let model_context_window = model.context_window.unwrap_or(0);
                let model_ref = format!("{}/{}", provider_id, model_id);
                available_models.insert(model_ref.clone());
                let entry = variant_map.entry(model_ref).or_default();
                for variant in model.variants {
                    if !entry.iter().any(|value| value == &variant) {
                        entry.push(variant);
                    }
                }
                models.push(Model {
                    id: model_id.clone(),
                    name: model_name.clone(),
                    provider: provider_id.clone(),
                    context_window: model_context_window,
                });
                provider_models.push(crate::context::ModelInfo {
                    id: format!("{}/{}", provider_id, model_id),
                    name: model_name,
                    context_window: model_context_window,
                    max_output_tokens: 0,
                    supports_vision: false,
                    supports_tools: true,
                });
            }
            context_providers.push(crate::context::ProviderInfo {
                id: provider_id,
                name: provider_name,
                models: provider_models,
            });
        }
        *self.context.providers.write() = context_providers;
        models.sort_by(|a, b| {
            a.provider
                .cmp(&b.provider)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        for variants in variant_map.values_mut() {
            variants.sort();
        }
        self.model_select.set_models(models);
        self.available_models = available_models;
        self.model_variants = variant_map;
        self.model_variant_selection.retain(|model_key, variant| {
            let Some(available) = self.model_variants.get(model_key) else {
                return false;
            };
            match variant {
                Some(value) => available.iter().any(|item| item == value),
                None => true,
            }
        });
        self.sync_current_model_variant();

        let fallback_model = setup
            .effective_model
            .clone()
            .or_else(|| {
                default_model
                    .get("ollama")
                    .map(|model_id| format!("ollama/{}", model_id))
            })
            .or_else(|| {
                default_model
                    .iter()
                    .next()
                    .map(|(provider, model_id)| format!("{}/{}", provider, model_id))
            });
        self.base_model = fallback_model.clone();
        let model_missing = self.context.current_model.read().is_none();
        if model_missing {
            if let Some(model_ref) = fallback_model.as_ref() {
                self.set_active_model_selection(model_ref.clone(), provider_from_model(model_ref));
            }
        }

        self.settings_view.sync_from_context(&self.context);
        let current_model = self.context.current_model.read().clone();
        self.model_select.set_current_model(current_model);
    }

    fn open_provider_settings(&mut self) {
        self.refresh_model_dialog();
        let _ = self.refresh_settings_auth_state();
        self.settings_view.sync_from_context(&self.context);
        self.context.navigate(Route::Settings);
    }

    fn handle_settings_key(&mut self, key: KeyEvent) -> bool {
        if let Some(mode) = self.settings_view.input_mode() {
            if let Some(edit) = TextEdit::from_key(key) {
                self.settings_view.apply_edit(edit);
                return true;
            }
            match key.code {
                KeyCode::Esc => {
                    self.settings_view.cancel_input();
                    return true;
                }
                KeyCode::Enter if key.modifiers.is_empty() => {
                    let Some(client) = self.context.get_api_client() else {
                        self.toast
                            .show(ToastVariant::Error, "No API client available", 2200);
                        return true;
                    };
                    let input = self.settings_view.input_value();
                    let requires_input = match mode {
                        SettingsInputMode::OAuthCode => self.settings_view.oauth_requires_code(),
                        _ => true,
                    };
                    if requires_input && input.is_empty() {
                        self.toast
                            .show(ToastVariant::Warning, "Input cannot be empty", 2200);
                        return true;
                    }

                    let result = match mode {
                        SettingsInputMode::ApiKey => {
                            let provider_id = self
                                .settings_view
                                .selected_provider_ref(&self.context)
                                .unwrap_or_else(|| "openai".to_string());
                            client
                                .set_provider_api_key(&provider_id, input)
                                .map(|_| format!("{} API key saved", provider_id))
                        }
                        SettingsInputMode::OAuthCode => {
                            let code = if input.is_empty() { None } else { Some(input) };
                            client
                                .complete_provider_oauth(
                                    "openai",
                                    self.settings_view.oauth_method().unwrap_or(0),
                                    code,
                                )
                                .map(|_| "OpenAI login saved".to_string())
                        }
                        SettingsInputMode::OllamaBaseUrl => client
                            .patch_config(&crate::components::ollama_base_url_patch(input))
                            .map(|_| "Ollama host saved".to_string()),
                    };

                    match result {
                        Ok(message) => {
                            self.settings_view.cancel_input();
                            self.refresh_model_dialog();
                            let _ = self.refresh_settings_auth_state();
                            self.toast.show(ToastVariant::Success, &message, 2200);
                        }
                        Err(err) => {
                            self.toast.show(
                                ToastVariant::Error,
                                &format!("OpenAI auth failed: {}", err),
                                3200,
                            );
                        }
                    }
                    return true;
                }
                _ => return true,
            }
        }

        if self.settings_view.auth_method_selection().is_some() {
            match key.code {
                KeyCode::Esc => {
                    self.settings_view.cancel_auth_method_select();
                }
                KeyCode::Up => {
                    self.settings_view.move_auth_method_up();
                }
                KeyCode::Down => {
                    self.settings_view.move_auth_method_down();
                }
                KeyCode::Enter if key.modifiers.is_empty() => {
                    if let Some(method) = self.settings_view.selected_auth_method() {
                        self.begin_openai_auth_method(&method);
                    }
                }
                _ => {}
            }
            return true;
        }

        match key.code {
            KeyCode::Esc => {
                self.context.router.write().go_back();
                true
            }
            KeyCode::Up => {
                self.settings_view.move_up(&self.context);
                true
            }
            KeyCode::Down => {
                self.settings_view.move_down(&self.context);
                true
            }
            KeyCode::Left => {
                self.settings_view.move_left(&self.context);
                true
            }
            KeyCode::Right => {
                self.settings_view.move_right(&self.context);
                true
            }
            KeyCode::Char('r') if key.modifiers.is_empty() => {
                self.refresh_model_dialog();
                let _ = self.refresh_settings_auth_state();
                true
            }
            KeyCode::Char('f') if key.modifiers.is_empty() => {
                self.settings_view.cycle_hierarchy_slot();
                true
            }
            KeyCode::Char('s') if key.modifiers.is_empty() => {
                if let Some((model_ref, _)) = self.settings_view.selected_model_ref(&self.context) {
                    match self.settings_view.assign_selected_to_hierarchy(&model_ref) {
                        Ok(()) => self.save_settings_hierarchy(),
                        Err(err) => {
                            self.toast.show(ToastVariant::Error, &err, 3200);
                        }
                    }
                }
                true
            }
            KeyCode::Char('c') if key.modifiers.is_empty() => {
                match self.settings_view.clear_active_hierarchy_slot() {
                    Ok(true) => self.save_settings_hierarchy(),
                    Ok(false) => {
                        self.toast
                            .show(ToastVariant::Info, "Fallback slot is already empty", 2200);
                    }
                    Err(err) => {
                        self.toast.show(ToastVariant::Warning, &err, 2600);
                    }
                }
                true
            }
            KeyCode::Char('d') if key.modifiers.is_empty() => {
                self.pending_settings_confirmation =
                    Some(SettingsConfirmation::ResetWorkspaceDefault);
                self.alert_dialog.set_message(
                    "Clear the workspace default model pin from tracked opencode.jsonc?\n\nThis removes only the top-level \"model\" key; comments and other keys are preserved.",
                );
                self.alert_dialog.set_confirm(true);
                self.alert_dialog.open();
                true
            }
            KeyCode::Char('w') if key.modifiers.is_empty() => {
                if let Some((model_ref, _)) = self.settings_view.selected_model_ref(&self.context) {
                    self.pending_settings_confirmation =
                        Some(SettingsConfirmation::SetWorkspaceDefault {
                            model_ref: model_ref.clone(),
                        });
                    self.alert_dialog.set_message(&format!(
                        "Set workspace default model to {}?\n\nThis writes the top-level \"model\" key to tracked opencode.jsonc.",
                        model_ref
                    ));
                    self.alert_dialog.set_confirm(true);
                    self.alert_dialog.open();
                }
                true
            }
            KeyCode::Char('a') if key.modifiers.is_empty() => {
                let provider_id = self.settings_view.selected_provider_ref(&self.context);
                if provider_id.as_deref().is_some_and(|id| id != "ollama") {
                    self.settings_view.begin_api_key_input();
                }
                true
            }
            KeyCode::Char('u') if key.modifiers.is_empty() => {
                if self
                    .settings_view
                    .selected_provider_ref(&self.context)
                    .as_deref()
                    == Some("ollama")
                {
                    self.settings_view.begin_ollama_base_url_input();
                }
                true
            }
            KeyCode::Char('l') if key.modifiers.is_empty() => {
                if self
                    .settings_view
                    .selected_provider_ref(&self.context)
                    .as_deref()
                    == Some("openai")
                {
                    let methods = self.settings_view.openai_auth_methods().to_vec();
                    if methods.len() > 1 {
                        self.settings_view.begin_auth_method_select();
                    } else if methods.len() == 1 {
                        self.begin_openai_auth_method(&methods[0]);
                    } else {
                        self.start_openai_oauth(0);
                    }
                }
                true
            }
            KeyCode::Char('x') if key.modifiers.is_empty() => {
                let provider_id = self.settings_view.selected_provider_ref(&self.context);
                if let Some(provider_id) = provider_id.filter(|id| id != "ollama") {
                    if let Some(client) = self.context.get_api_client() {
                        match client.delete_provider_auth(&provider_id) {
                            Ok(_) => {
                                self.settings_view.cancel_input();
                                self.refresh_model_dialog();
                                let _ = self.refresh_settings_auth_state();
                                self.toast.show(
                                    ToastVariant::Success,
                                    &format!("{} auth cleared", provider_id),
                                    2200,
                                );
                            }
                            Err(err) => self.toast.show(
                                ToastVariant::Error,
                                &format!("Failed to clear {} auth: {}", provider_id, err),
                                3200,
                            ),
                        }
                    }
                }
                true
            }
            KeyCode::Enter if key.modifiers.is_empty() => {
                if let Some((model_ref, provider_id)) =
                    self.settings_view.selected_model_ref(&self.context)
                {
                    self.select_session_model(model_ref, Some(provider_id));
                }
                true
            }
            _ => false,
        }
    }

    fn begin_openai_auth_method(&mut self, method: &ProviderAuthMethodInfo) {
        if method.is_api() {
            self.settings_view.begin_api_key_input();
            return;
        }
        self.start_openai_oauth(method.index);
    }

    fn start_openai_oauth(&mut self, method_index: usize) {
        let Some(client) = self.context.get_api_client() else {
            self.toast
                .show(ToastVariant::Error, "No API client available", 2200);
            return;
        };
        match client.start_provider_oauth("openai", method_index) {
            Ok(prompt) => self.settings_view.begin_oauth_input(method_index, prompt),
            Err(err) => self.toast.show(
                ToastVariant::Error,
                &format!("Failed to start OpenAI login: {}", err),
                3200,
            ),
        }
    }

    fn refresh_settings_auth_state(&mut self) -> anyhow::Result<()> {
        let Some(client) = self.context.get_api_client() else {
            return Ok(());
        };

        let methods = client.get_provider_auth_methods()?;
        self.settings_view
            .set_openai_auth_methods(methods.get("openai").cloned().unwrap_or_default());
        Ok(())
    }

    fn save_settings_hierarchy(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            self.toast
                .show(ToastVariant::Error, "No API client available", 2200);
            return;
        };
        let (model, fallbacks) = match self.settings_view.hierarchy_save_fields() {
            Ok(fields) => fields,
            Err(err) => {
                self.toast.show(ToastVariant::Error, &err, 3200);
                return;
            }
        };
        match client.set_model_hierarchy(&model, &fallbacks) {
            Ok(result) => {
                self.settings_view
                    .apply_saved_hierarchy(&result.model, &result.fallback_models);
                self.refresh_model_dialog();
                let _ = self.refresh_settings_auth_state();
                if result.warnings.is_empty() {
                    self.toast.show(
                        ToastVariant::Success,
                        &format!("Fallback hierarchy saved to {}", result.path),
                        2600,
                    );
                } else {
                    self.toast.show(
                        ToastVariant::Warning,
                        &format!("Saved with warnings: {}", result.warnings.join("; ")),
                        5200,
                    );
                }
            }
            Err(err) => self.toast.show(
                ToastVariant::Error,
                &format!("Failed to save fallback hierarchy: {}", err),
                3600,
            ),
        }
    }

    fn refresh_agent_dialog(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            return;
        };

        let Ok(agents) = client.list_agents() else {
            return;
        };
        self.apply_agent_list(agents);
    }

    fn apply_agent_list(&mut self, agents: Vec<crate::api::AgentInfo>) {
        if agents.is_empty() {
            return;
        }

        let mut agent_names = Vec::new();
        let mapped = agents
            .into_iter()
            .map(|agent| {
                agent_names.push(agent.id.clone());
                Agent {
                    name: agent.id,
                    description: agent
                        .description
                        .unwrap_or_else(|| "No description".to_string()),
                    color: None,
                }
            })
            .collect::<Vec<_>>();
        self.agent_select.set_agents(mapped);
        let current = self.context.current_agent.read().clone();
        if !agent_names.iter().any(|name| name == &current) {
            if let Some(first) = agent_names.first() {
                self.context.set_agent(first.clone());
                self.sync_prompt_spinner_style();
            }
        }
        self.prompt.set_agent_suggestions(agent_names);
    }

    fn cycle_agent(&mut self, direction: i8) {
        self.refresh_agent_dialog();

        let agents = self.agent_select.agents();
        if agents.is_empty() {
            return;
        }

        let current = self.context.current_agent.read().clone();
        let current_index = agents
            .iter()
            .position(|agent| agent.name == current)
            .unwrap_or(0);

        let len = agents.len();
        let next_index = if direction >= 0 {
            (current_index + 1) % len
        } else if current_index == 0 {
            len - 1
        } else {
            current_index - 1
        };
        let next_agent = agents[next_index].name.clone();

        self.context.set_agent(next_agent);
        self.sync_prompt_spinner_style();
    }

    fn refresh_session_list_dialog(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            return;
        };

        let query = self.session_list_dialog.query().trim().to_string();
        let sessions_result = if query.is_empty() {
            client.list_workspace_sessions_filtered(None, None)
        } else {
            client.list_workspace_sessions_filtered(Some(&query), Some(30))
        };
        let Ok(sessions) = sessions_result else {
            return;
        };
        let status_map = client.get_session_status().unwrap_or_default();
        self.apply_session_list(sessions, status_map);
    }

    fn apply_session_list(
        &mut self,
        sessions: Vec<SessionInfo>,
        status_map: HashMap<String, SessionStatusInfo>,
    ) {
        {
            let mut session_ctx = self.context.session.write();
            for session in &sessions {
                if let Some(status) = status_map.get(&session.id) {
                    session_ctx.set_status(&session.id, map_api_run_status(status));
                }
            }
        }

        let items = sessions
            .into_iter()
            .map(|session| SessionItem {
                is_busy: status_map.get(&session.id).map(|s| s.busy).unwrap_or(false),
                id: session.id,
                title: session.title,
                directory: session.directory,
                parent_id: session.parent_id,
                updated_at: session.time.updated,
            })
            .collect::<Vec<_>>();
        self.session_list_dialog.set_sessions(items);
    }

    fn refresh_theme_list_dialog(&mut self) {
        let options = self
            .context
            .available_theme_names()
            .into_iter()
            .map(|name| ThemeOption {
                id: name.clone(),
                name: format_theme_option_label(&name),
            })
            .collect::<Vec<_>>();
        self.theme_list_dialog.set_options(options);
    }

    fn refresh_skill_list_dialog(&mut self) -> anyhow::Result<()> {
        let Some(client) = self.context.get_api_client() else {
            return Ok(());
        };
        let skills = client.list_skills()?;
        self.apply_skill_list(skills);
        Ok(())
    }

    fn apply_skill_list(&mut self, skills: Vec<SkillSummary>) {
        self.skill_list_dialog.set_skills(skills.clone());
        self.slash_popup.set_skills(skills.clone());
        self.prompt.set_skill_suggestions(skill_names(&skills));
    }

    fn sync_pending_interactions(&mut self, session_id: &str) -> anyhow::Result<()> {
        let Some(client) = self.context.get_api_client() else {
            self.permission_prompt.close();
            self.question_prompt.close();
            self.pending_question_flow = None;
            self.context.set_pending_permissions(0);
            return Ok(());
        };

        let permissions = client
            .list_session_permissions(session_id)?
            .into_iter()
            .map(|request| map_api_permission_request(&request))
            .collect::<Vec<_>>();
        self.context.set_pending_permissions(permissions.len());
        self.permission_prompt.set_requests(permissions);

        let question = client.list_questions(session_id)?.into_iter().next();
        self.sync_question_prompt(question, session_id);
        Ok(())
    }

    fn sync_question_prompt(&mut self, question: Option<ApiQuestionInfo>, active_session_id: &str) {
        let Some(question) = question else {
            self.question_prompt.close();
            self.pending_question_flow = None;
            return;
        };

        if self
            .pending_question_flow
            .as_ref()
            .map(|flow| flow.id.as_str())
            == Some(question.id.as_str())
        {
            return;
        }

        if question.questions.is_empty() {
            self.question_prompt.close();
            self.pending_question_flow = None;
            return;
        }

        let from_subagent = question.session_id != active_session_id;
        let flow = PendingQuestionFlow {
            id: question.id,
            session_id: question.session_id,
            from_subagent,
            answers: Vec::new(),
            current_index: 0,
            steps: question.questions,
            reviewing: false,
            submitting: false,
        };
        self.pending_question_flow = Some(flow);
        self.open_current_question_step();
    }

    /// Render the flow's current question, the multi-question review screen, or
    /// submit the collected answers when every question has been answered.
    fn open_current_question_step(&mut self) {
        let (index, step_count) = match self.pending_question_flow.as_ref() {
            Some(flow) => (flow.current_index, flow.steps.len()),
            None => {
                self.question_prompt.close();
                return;
            }
        };

        if index < step_count {
            let (prompt, answer) = self
                .pending_question_flow
                .as_ref()
                .map(|flow| {
                    (
                        Self::question_prompt_for_step(flow, index),
                        flow.answers.get(index).cloned(),
                    )
                })
                .expect("flow checked above");
            self.question_prompt.ask(prompt);
            // BUG-058: re-open an answered question with its stored selection so
            // it can be edited instead of only reaching the tail.
            if let Some(answer) = answer {
                self.question_prompt.apply_answer(&answer);
            }
            if step_count > 1 {
                self.question_prompt.set_nav_hint(Some(format!(
                    "Tab/Shift+Tab to change question ({}/{})",
                    index + 1,
                    step_count
                )));
            }
            return;
        }

        if step_count > 1 {
            self.open_question_review();
        } else {
            self.submit_question_flow();
        }
    }

    fn question_prompt_for_step(flow: &PendingQuestionFlow, index: usize) -> QuestionRequest {
        let step = &flow.steps[index];
        let prompt_type = if step.options.is_empty() {
            QuestionType::Text
        } else if step.multiple {
            QuestionType::MultipleChoice
        } else {
            QuestionType::SingleChoice
        };
        let body = step
            .header
            .as_ref()
            .map(|header| format!("{}\n\n{}", header, step.question))
            .unwrap_or_else(|| step.question.clone());
        let question = if flow.from_subagent {
            format!("Asked by a subagent\n\n{body}")
        } else {
            body
        };
        QuestionRequest {
            id: flow.id.clone(),
            question,
            question_type: prompt_type,
            options: step
                .options
                .iter()
                .map(|option| QuestionOption {
                    id: option.label.clone(),
                    label: option.label.clone(),
                    description: option.description.clone().unwrap_or_default(),
                })
                .collect(),
            custom: step.custom,
        }
    }

    fn open_question_review(&mut self) {
        let Some((request_id, summary)) = self.pending_question_flow.as_ref().map(|flow| {
            let summary = flow
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| {
                    let answer = flow
                        .answers
                        .get(index)
                        .filter(|answers| !answers.is_empty())
                        .map(|answers| answers.join(", "))
                        .unwrap_or_else(|| "Unanswered".to_string());
                    format!("{}\n  -> {}", step.question, answer)
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            (flow.id.clone(), summary)
        }) else {
            self.question_prompt.close();
            return;
        };

        let prompt = QuestionRequest {
            id: request_id,
            question: format!("Review your answers:\n\n{}", summary),
            question_type: QuestionType::Review,
            options: vec![
                QuestionOption {
                    id: "Submit answers".to_string(),
                    label: "Submit answers".to_string(),
                    description: String::new(),
                },
                QuestionOption {
                    id: "Go back".to_string(),
                    label: "Go back".to_string(),
                    description: String::new(),
                },
            ],
            custom: false,
        };
        self.question_prompt.ask(prompt);
        self.question_prompt.set_nav_hint(Some(
            "Tab/Shift+Tab to revisit a question, Enter to submit".to_string(),
        ));
        // Pre-select "Submit answers" so the common path is a single keypress.
        self.question_prompt.toggle_selected();
        if let Some(flow) = self.pending_question_flow.as_mut() {
            flow.reviewing = true;
        }
    }

    fn advance_question_flow(&mut self, answer: Vec<String>) {
        let Some(mut flow) = self.pending_question_flow.take() else {
            self.question_prompt.close();
            return;
        };

        if flow.reviewing {
            flow.reviewing = false;
            let action = answer.first().map(String::as_str);
            if action == Some("Go back") {
                // BUG-058: go back to the last question but keep all answers so
                // they can be edited in place (Tab reaches the others).
                flow.current_index = flow.steps.len().saturating_sub(1);
                self.pending_question_flow = Some(flow);
                self.open_current_question_step();
            } else {
                self.pending_question_flow = Some(flow);
                self.submit_question_flow();
            }
            return;
        }

        // BUG-058: answers are index-addressed, so editing an earlier question
        // replaces its value instead of appending/popping the tail.
        flow.store_answer(flow.current_index, answer);
        flow.current_index += 1;
        self.pending_question_flow = Some(flow);
        self.open_current_question_step();
    }

    /// BUG-058: move between question steps (and the review step) while a
    /// request is pending. Tab/Shift+Tab mirror vanilla tab navigation.
    fn navigate_question_flow(&mut self, delta: isize) {
        let Some(mut flow) = self.pending_question_flow.take() else {
            return;
        };

        if flow.reviewing {
            if delta < 0 {
                flow.reviewing = false;
                flow.current_index = flow.steps.len().saturating_sub(1);
                self.pending_question_flow = Some(flow);
                self.open_current_question_step();
            } else {
                self.pending_question_flow = Some(flow);
            }
            return;
        }

        // With a single question there is nowhere else to go; Enter answers.
        if flow.steps.len() <= 1 {
            self.pending_question_flow = Some(flow);
            return;
        }

        // BUG-058: step_count questions plus the review step (index = len).
        flow.current_index = clamped_question_index(flow.current_index, delta, flow.steps.len());
        self.pending_question_flow = Some(flow);
        self.open_current_question_step();
    }

    fn submit_question_flow(&mut self) {
        if self
            .pending_question_flow
            .as_ref()
            .is_some_and(|flow| flow.submitting)
        {
            return;
        }

        let Some(client) = self.context.get_api_client() else {
            self.toast
                .show(ToastVariant::Error, "No API client available", 2200);
            return;
        };

        let Some((session_id, request_id, answers)) =
            self.pending_question_flow.as_mut().map(|flow| {
                flow.submitting = true;
                (
                    flow.session_id.clone(),
                    flow.id.clone(),
                    flow.answers.clone(),
                )
            })
        else {
            self.question_prompt.close();
            return;
        };

        match client.reply_question(&session_id, &request_id, answers) {
            Ok(_) => {
                self.pending_question_flow = None;
                self.question_prompt.close();
                self.toast
                    .show(ToastVariant::Success, "Question answered", 1800);
            }
            Err(err) => {
                self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to answer question: {}", err),
                    3200,
                );
                // Error recovery: keep every answer and re-open the review (or
                // the single question) so the user can retry without losing
                // edits made to earlier questions.
                if let Some(flow) = self.pending_question_flow.as_mut() {
                    flow.submitting = false;
                    flow.reviewing = flow.steps.len() > 1;
                    if flow.steps.len() <= 1 {
                        flow.current_index = 0;
                    }
                }
                if self
                    .pending_question_flow
                    .as_ref()
                    .is_some_and(|flow| flow.reviewing)
                {
                    self.open_question_review();
                } else {
                    self.open_current_question_step();
                }
            }
        }
    }

    fn reject_question_flow(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            self.toast
                .show(ToastVariant::Error, "No API client available", 2200);
            return;
        };
        let Some(flow) = self.pending_question_flow.take() else {
            self.question_prompt.close();
            return;
        };

        match client.reject_question(&flow.session_id, &flow.id) {
            Ok(_) => {
                self.question_prompt.close();
                self.toast
                    .show(ToastVariant::Info, "Question rejected", 1800);
            }
            Err(err) => {
                self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to reject question: {}", err),
                    3200,
                );
                self.pending_question_flow = Some(flow);
            }
        }
    }

    fn respond_to_permission(&mut self, request_id: &str, reply: &str, message: Option<String>) {
        let Some(client) = self.context.get_api_client() else {
            self.toast
                .show(ToastVariant::Error, "No API client available", 2200);
            return;
        };

        match client.reply_permission(request_id, reply, message) {
            Ok(result) => match reply {
                "reject" => self
                    .toast
                    .show(ToastVariant::Info, "Permission rejected", 1800),
                "permanent" => {
                    if let Some(error) = result.error.as_deref() {
                        self.toast.show(
                            ToastVariant::Error,
                            &format!("Permission approved, but saving it failed: {error}"),
                            3200,
                        );
                    } else {
                        let feedback = match result.path.as_deref() {
                            Some(path) => format!("Permanently allowed - wrote {path}"),
                            None => "Permission approved permanently".to_string(),
                        };
                        self.toast.show(ToastVariant::Info, &feedback, 3200);
                    }
                }
                _ => self
                    .toast
                    .show(ToastVariant::Info, "Permission approved", 1800),
            },
            Err(err) => self.toast.show(
                ToastVariant::Error,
                &format!("Failed to reply to permission request: {}", err),
                3200,
            ),
        }
    }

    fn apply_lsp_servers(&mut self, servers: Vec<crate::api::LspServerStatusInfo>) {
        let statuses = servers
            .into_iter()
            .map(|server| crate::context::LspStatus {
                id: server.id,
                root: server.root,
                status: if server.status.eq_ignore_ascii_case("error") {
                    crate::context::LspConnectionStatus::Error
                } else {
                    crate::context::LspConnectionStatus::Connected
                },
            })
            .collect::<Vec<_>>();
        *self.context.lsp_status.write() = statuses;
    }

    fn message_role_label(role: &MessageRole) -> &'static str {
        match role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
        }
    }

    /// Short stall heuristic for the status dialog, mirroring `opencode session
    /// inspect` using the TUI's in-memory session data.
    fn session_diagnostic_verdict(running: bool, last: &Message) -> StatusLine {
        if !running {
            return StatusLine::muted("Verdict: session is not running");
        }
        match last.role {
        MessageRole::User => StatusLine::warning(
            "Verdict: last persisted message is a user prompt with no reply - turn may be stalled",
        ),
        MessageRole::Assistant => {
            if let Some(error) = &last.error {
                StatusLine::error(format!("Verdict: last assistant turn errored: {}", error))
            } else if last.finish.is_some() || last.completed_at.is_some() {
                StatusLine::success("Verdict: last assistant turn completed")
            } else {
                StatusLine::warning(
                    "Verdict: last assistant turn has no completion record - possible stall",
                )
            }
        }
        MessageRole::System => StatusLine::muted("Verdict: last message is a system message"),
    }
    }

    fn refresh_status_dialog(&mut self) {
        let formatters = self
            .context
            .get_api_client()
            .and_then(|client| client.get_formatters().ok())
            .unwrap_or_default();
        let route_label = match self.context.current_route() {
            Route::Home => "home".to_string(),
            Route::Session { session_id } => format!("session ({})", session_id),
            Route::Settings => "settings".to_string(),
            Route::Help => "help".to_string(),
        };
        let session_ctx = self.context.session.read();
        let mcp_servers = self.context.mcp_servers.read();
        let lsp_status = self.context.lsp_status.read();
        let connected_mcp = mcp_servers
            .iter()
            .filter(|s| matches!(s.status, McpConnectionStatus::Connected))
            .count();
        let mut lines = vec![
            StatusLine::title("Runtime"),
            StatusLine::normal(format!("Route: {}", route_label)),
            StatusLine::normal(format!(
                "Directory: {}",
                self.context.directory.read().as_str()
            )),
            StatusLine::normal(format!(
                "Agent: {}",
                self.context.current_agent.read().as_str()
            )),
            StatusLine::normal(format!(
                "Theme: {}",
                format_theme_option_label(&self.context.current_theme_name())
            )),
            StatusLine::normal(format!("Loaded sessions: {}", session_ctx.sessions.len())),
            StatusLine::muted(""),
        ];

        lines.push(StatusLine::title("Session Diagnostics"));
        let diagnostics_session_id = session_ctx
            .current_session_id
            .clone()
            .or_else(|| self.active_session_id.clone());
        match diagnostics_session_id {
            None => lines.push(StatusLine::muted("- No active session")),
            Some(session_id) => {
                if let Some(session) = session_ctx.sessions.get(&session_id) {
                    lines.push(StatusLine::normal(format!("Session: {}", session.id)));
                    lines.push(StatusLine::normal(format!("Title: {}", session.title)));
                }
                let status = session_ctx.status(&session_id);
                let status_text = match status {
                    SessionStatus::Idle => "idle".to_string(),
                    SessionStatus::Running => "running".to_string(),
                    SessionStatus::Retrying { attempt, .. } => {
                        format!("retrying (attempt {})", attempt)
                    }
                };
                lines.push(StatusLine::normal(format!("Status: {}", status_text)));

                if let Some(messages) = session_ctx.messages.get(&session_id) {
                    let user = messages
                        .iter()
                        .filter(|m| m.role == MessageRole::User)
                        .count();
                    let assistant = messages
                        .iter()
                        .filter(|m| m.role == MessageRole::Assistant)
                        .count();
                    let parts: usize = messages.iter().map(|m| m.parts.len()).sum();
                    let output_tokens: u64 = messages.iter().map(|m| m.tokens.output).sum();
                    lines.push(StatusLine::normal(format!(
                        "Messages: {} (user={}, assistant={}), parts={}, output_tokens={}",
                        messages.len(),
                        user,
                        assistant,
                        parts,
                        output_tokens,
                    )));
                    match messages.last() {
                        None => lines.push(StatusLine::muted("Last message: none")),
                        Some(last) => {
                            lines.push(StatusLine::normal(format!(
                                "Last message: {} at {}",
                                Self::message_role_label(&last.role),
                                last.created_at.format("%Y-%m-%d %H:%M:%S"),
                            )));
                            lines.push(Self::session_diagnostic_verdict(
                                matches!(status, SessionStatus::Running),
                                last,
                            ));
                        }
                    }
                }
            }
        }
        if let Some(trace_path) = trace::trace_path() {
            lines.push(StatusLine::muted(format!("Trace: {}", trace_path)));
        }
        lines.push(StatusLine::muted(""));
        lines.push(StatusLine::title(format!(
            "MCP Servers ({}, connected: {})",
            mcp_servers.len(),
            connected_mcp
        )));
        if mcp_servers.is_empty() {
            lines.push(StatusLine::muted("- No MCP servers"));
        } else {
            for server in mcp_servers.iter() {
                let status_text = match server.status {
                    McpConnectionStatus::Connected => "connected",
                    McpConnectionStatus::Disconnected => "disconnected",
                    McpConnectionStatus::Failed => "failed",
                    McpConnectionStatus::NeedsAuth => "needs authentication",
                    McpConnectionStatus::NeedsClientRegistration => "needs client ID",
                    McpConnectionStatus::Disabled => "disabled",
                };
                let base = format!("- {}: {}", server.name, status_text);
                match server.status {
                    McpConnectionStatus::Connected => lines.push(StatusLine::success(base)),
                    McpConnectionStatus::NeedsAuth
                    | McpConnectionStatus::NeedsClientRegistration => {
                        lines.push(StatusLine::warning(base))
                    }
                    McpConnectionStatus::Failed => {
                        let text = if let Some(error) = &server.error {
                            format!("{} ({})", base, error)
                        } else {
                            base
                        };
                        lines.push(StatusLine::error(text));
                    }
                    _ => lines.push(StatusLine::muted(base)),
                }
            }
        }

        lines.push(StatusLine::muted(""));
        lines.push(StatusLine::title(format!(
            "LSP Servers ({})",
            lsp_status.len()
        )));
        if lsp_status.is_empty() {
            lines.push(StatusLine::muted("- No LSP servers"));
        } else {
            for server in lsp_status.iter() {
                lines.push(StatusLine::success(format!("- {}", server.id)));
            }
        }

        lines.push(StatusLine::muted(""));
        lines.push(StatusLine::title(format!(
            "Formatters ({})",
            formatters.len()
        )));
        if formatters.is_empty() {
            lines.push(StatusLine::muted("- No formatters"));
        } else {
            for formatter in formatters {
                lines.push(StatusLine::success(format!("- {}", formatter)));
            }
        }
        self.status_dialog.set_status_lines(lines);
    }

    fn refresh_mcp_dialog(&mut self) -> anyhow::Result<()> {
        let Some(client) = self.context.get_api_client() else {
            return Ok(());
        };
        let servers = client.get_mcp_status()?;
        self.apply_mcp_servers(servers);
        Ok(())
    }

    fn apply_mcp_servers(&mut self, servers: Vec<McpStatusInfo>) {
        let mcp_items = servers
            .iter()
            .map(|server| McpItem {
                name: server.name.clone(),
                status: server.status.clone(),
                tools: server.tools,
                resources: server.resources,
                error: server.error.clone(),
            })
            .collect::<Vec<_>>();
        self.mcp_dialog.set_items(mcp_items);

        let statuses = servers
            .into_iter()
            .map(|server| {
                let status = map_mcp_status(&server);
                McpServerStatus {
                    name: server.name,
                    status,
                    error: server.error,
                }
            })
            .collect::<Vec<_>>();
        *self.context.mcp_servers.write() = statuses;
    }

    /// Restore the provider/model a resumed session last ran on.
    ///
    /// `--continue` and `--session` reopen a stored session, but without this
    /// the first turn silently reverted to the workspace/config default. Each
    /// assistant turn persists `model_provider`/`model_id`, so the newest
    /// recorded model is the durable source of truth for the session.
    ///
    /// An explicit `--model` always wins, so a resumed session can still be
    /// deliberately moved to a different model.
    fn apply_session_model(&mut self, session_id: &str) {
        let recorded = {
            let session_ctx = self.context.session.read();
            session_ctx
                .messages
                .get(session_id)
                .and_then(|messages| session_model_from_messages(messages))
        };
        let target = if self.explicit_model_override {
            self.base_model.clone()
        } else {
            recorded.or_else(|| self.base_model.clone())
        };
        let Some(model_ref) = target else {
            return;
        };
        if self.context.current_model.read().as_deref() == Some(model_ref.as_str()) {
            return;
        }
        // The session's own model is authoritative even if the current provider
        // setup no longer lists it: silently moving the session to a different
        // model is the bug this fixes. If the model is genuinely unavailable the
        // send path reports it instead of hiding the change.
        self.set_active_model_selection(model_ref.clone(), provider_from_model(&model_ref));
    }

    fn restore_default_model_selection(&mut self) {
        let Some(model_ref) = self.base_model.clone() else {
            return;
        };
        if self.context.current_model.read().as_deref() == Some(model_ref.as_str()) {
            return;
        }
        self.set_active_model_selection(model_ref.clone(), provider_from_model(&model_ref));
    }

    /// Pick a model for the current session only. The next assistant turn
    /// records it on the session; config is never modified by the picker.
    fn select_session_model(&mut self, model_ref: String, provider: Option<String>) {
        self.set_active_model_selection(model_ref.clone(), provider);
        self.refresh_model_dialog();
        let _ = self.refresh_settings_auth_state();
        self.toast.show(
            ToastVariant::Info,
            &format!("Model set for this session: {}", model_ref),
            2200,
        );
    }

    fn confirm_pending_settings_action(&mut self) {
        let Some(action) = self.pending_settings_confirmation.take() else {
            return;
        };
        let Some(client) = self.context.get_api_client() else {
            self.toast
                .show(ToastVariant::Error, "No API client available", 2200);
            return;
        };
        match action {
            SettingsConfirmation::SetWorkspaceDefault { model_ref } => {
                match client.set_workspace_default_model(&model_ref) {
                    Ok(_) => {
                        self.refresh_model_dialog();
                        let _ = self.refresh_settings_auth_state();
                        self.toast.show(
                            ToastVariant::Success,
                            &format!("Workspace default set to {} (opencode.jsonc)", model_ref),
                            2400,
                        );
                    }
                    Err(err) => self.toast.show(
                        ToastVariant::Error,
                        &format!("Failed to set workspace default: {}", err),
                        3200,
                    ),
                }
            }
            SettingsConfirmation::ResetWorkspaceDefault => match client.reset_model_selection() {
                Ok(reset) => {
                    self.refresh_model_dialog();
                    let _ = self.refresh_settings_auth_state();
                    let message = if reset {
                        "Workspace default model cleared from opencode.jsonc"
                    } else {
                        "No workspace default model pin to clear"
                    };
                    self.toast.show(ToastVariant::Success, message, 2400);
                }
                Err(err) => self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to clear workspace default: {}", err),
                    3200,
                ),
            },
        }
    }

    fn set_active_model_selection(&mut self, model_ref: String, provider: Option<String>) {
        let (model_key, explicit_variant) =
            parse_model_ref_selection(&model_ref, &self.available_models, &self.model_variants);
        let resolved_provider = provider.or_else(|| provider_from_model(&model_key));
        self.context
            .set_model_selection(model_key.clone(), resolved_provider);
        self.context.set_model_variants(
            self.model_variants
                .get(&model_key)
                .cloned()
                .unwrap_or_default(),
        );
        if let Some(variant) = explicit_variant {
            self.model_variant_selection
                .insert(model_key.clone(), Some(variant.clone()));
            self.context.set_model_variant(Some(variant));
            return;
        }
        let variant = self
            .model_variant_selection
            .get(&model_key)
            .cloned()
            .flatten();
        self.context.set_model_variant(variant);
    }

    fn sync_current_model_variant(&mut self) {
        let Some(model_ref) = self.context.current_model.read().clone() else {
            self.context.set_model_variant(None);
            self.context.set_model_variants(Vec::new());
            return;
        };
        let (model_key, explicit_variant) =
            parse_model_ref_selection(&model_ref, &self.available_models, &self.model_variants);
        self.context.set_model_variants(
            self.model_variants
                .get(&model_key)
                .cloned()
                .unwrap_or_default(),
        );
        if let Some(explicit) = explicit_variant {
            self.model_variant_selection
                .insert(model_key.clone(), Some(explicit.clone()));
            self.context.set_model_variant(Some(explicit));
            return;
        }
        let selected = self
            .model_variant_selection
            .get(&model_key)
            .cloned()
            .flatten();
        let available = self.model_variants.get(&model_key);
        let valid = selected.filter(|value| {
            available
                .map(|items| items.iter().any(|item| item == value))
                .unwrap_or(false)
        });
        if valid.is_none() {
            self.model_variant_selection.insert(model_key, None);
        }
        self.context.set_model_variant(valid);
    }

    fn cycle_model_variant(&mut self) {
        let Some(model_ref) = self.context.current_model.read().clone() else {
            return;
        };
        let (model_key, explicit_variant) =
            parse_model_ref_selection(&model_ref, &self.available_models, &self.model_variants);
        let Some(variants) = self.model_variants.get(&model_key).cloned() else {
            self.model_variant_selection.remove(&model_key);
            self.context.set_model_variant(None);
            return;
        };
        if variants.is_empty() {
            self.model_variant_selection.insert(model_key, None);
            self.context.set_model_variant(None);
            return;
        }

        let current = self
            .model_variant_selection
            .get(&model_key)
            .cloned()
            .flatten()
            .or(explicit_variant);
        let next = match current {
            None => Some(variants[0].clone()),
            Some(current_value) => {
                let index = variants.iter().position(|item| item == &current_value);
                match index {
                    Some(idx) if idx + 1 < variants.len() => Some(variants[idx + 1].clone()),
                    _ => None,
                }
            }
        };
        self.model_variant_selection.insert(model_key, next.clone());
        self.context.set_model_variant(next);
    }

    fn selected_model_for_prompt(&self) -> Option<String> {
        let model = self.context.current_model.read().clone()?;
        let (base, inline_variant) =
            parse_model_ref_selection(&model, &self.available_models, &self.model_variants);
        let variant = self.context.current_model_variant();

        let resolved = if let Some(variant) = variant {
            let candidate = format!("{base}/{variant}");
            if self.available_models.contains(&candidate) {
                candidate
            } else {
                model.clone()
            }
        } else if inline_variant.is_some() && self.available_models.contains(&base) {
            base
        } else {
            model.clone()
        };

        Some(resolved)
    }

    fn ensure_session_view(&mut self, session_id: &str) {
        if self.active_session_id.as_deref() == Some(session_id) {
            return;
        }

        self.active_session_id = Some(session_id.to_string());
        self.session_view = Some(SessionView::new(
            self.context.clone(),
            session_id.to_string(),
        ));
    }

    fn cache_session_from_api(&self, session: &SessionInfo) {
        let mut session_ctx = self.context.session.write();
        session_ctx.upsert_session(map_api_session(session));
    }

    fn apply_updated_session(&mut self, session: &SessionInfo) {
        let mapped = map_api_session(session);
        let active = self.active_session_id.as_deref() == Some(session.id.as_str())
            || self.current_session_id().as_deref() == Some(session.id.as_str());

        {
            let mut session_ctx = self.context.session.write();
            session_ctx.sessions.insert(session.id.clone(), mapped);
            session_ctx.messages.entry(session.id.clone()).or_default();
            session_ctx
                .session_status
                .entry(session.id.clone())
                .or_insert(SessionStatus::Idle);
            if active {
                session_ctx.current_session_id = Some(session.id.clone());
            }
        }

        if active {
            let _ = crate::set_session_title(&session.title);
        }

        if self.session_list_dialog.is_open() {
            self.session_list_dialog.update_session_title(
                &session.id,
                session.title.clone(),
                session.time.updated,
            );
        }
    }

    fn create_optimistic_session(&mut self) -> String {
        let now = Utc::now();
        let session_id = format!("local_session_{}", now.timestamp_millis());
        let session = Session {
            id: session_id.clone(),
            title: "New Session".to_string(),
            created_at: now,
            updated_at: now,
            parent_id: None,
            share: None,
        };

        let mut session_ctx = self.context.session.write();
        session_ctx.upsert_session(session);
        session_ctx.messages.entry(session_id.clone()).or_default();
        session_ctx.set_status(&session_id, SessionStatus::Idle);
        session_id
    }

    fn remove_optimistic_session(&mut self, session_id: &str) {
        let mut session_ctx = self.context.session.write();
        session_ctx.sessions.remove(session_id);
        session_ctx.messages.remove(session_id);
        session_ctx.clear_transcript_window(session_id);
        session_ctx.session_status.remove(session_id);
        session_ctx.session_diff.remove(session_id);
        session_ctx.todos.remove(session_id);
        if session_ctx.current_session_id.as_deref() == Some(session_id) {
            session_ctx.current_session_id = None;
        }
    }

    fn promote_optimistic_session(&mut self, optimistic_session_id: &str, session: &SessionInfo) {
        let mut session_ctx = self.context.session.write();
        let optimistic_messages = session_ctx
            .messages
            .remove(optimistic_session_id)
            .unwrap_or_default();
        let optimistic_status = session_ctx.session_status.remove(optimistic_session_id);
        let optimistic_diff = session_ctx.session_diff.remove(optimistic_session_id);
        let optimistic_todos = session_ctx.todos.remove(optimistic_session_id);
        session_ctx.sessions.remove(optimistic_session_id);

        let real_session_id = session.id.clone();
        session_ctx.upsert_session(map_api_session(session));
        if !optimistic_messages.is_empty() {
            session_ctx
                .messages
                .insert(real_session_id.clone(), optimistic_messages);
        }
        if let Some(status) = optimistic_status {
            session_ctx
                .session_status
                .insert(real_session_id.clone(), status);
        }
        if let Some(diff) = optimistic_diff {
            session_ctx
                .session_diff
                .insert(real_session_id.clone(), diff);
        }
        if let Some(todos) = optimistic_todos {
            session_ctx.todos.insert(real_session_id.clone(), todos);
        }
    }

    fn append_optimistic_user_message(
        &mut self,
        session_id: &str,
        content: &str,
        agent: Option<String>,
        model: Option<String>,
        variant: Option<String>,
        queued: bool,
    ) -> String {
        let now = Utc::now();
        let id = format!("local_user_{}", now.timestamp_millis());
        let message = Message {
            id: id.clone(),
            role: MessageRole::User,
            content: content.to_string(),
            created_at: now,
            agent,
            model,
            mode: variant,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued,
            acknowledged: false,
            parts: vec![ContextMessagePart::Text {
                text: content.to_string(),
            }],
        };

        let mut session_ctx = self.context.session.write();
        session_ctx
            .messages
            .entry(session_id.to_string())
            .or_default();
        session_ctx.add_message(session_id, message);
        if let Some(session) = session_ctx.sessions.get_mut(session_id) {
            session.updated_at = now;
        }
        id
    }

    fn remove_optimistic_message(&mut self, session_id: &str, msg_id: &str) {
        let mut session_ctx = self.context.session.write();
        if let Some(msgs) = session_ctx.messages.get_mut(session_id) {
            msgs.retain(|m| m.id != msg_id);
        }
    }

    fn start_deferred_startup_work(&mut self) {
        if self.startup_work_started {
            return;
        }
        self.startup_work_started = true;
        self.refresh_theme_list_dialog();
        self.spawn_bootstrap_fetch();
        self.maybe_start_initial_history();
    }

    fn server_ready(&self) -> bool {
        matches!(self.context.server_state(), ServerReadiness::Ready)
    }

    fn maybe_start_initial_history(&mut self) {
        if !self.server_ready() {
            return;
        }
        let Some(session_id) = self.initial_session_id.clone() else {
            return;
        };
        if self.initial_history_requested.as_deref() == Some(session_id.as_str()) {
            return;
        }
        self.initial_history_requested = Some(session_id.clone());
        self.spawn_initial_session_load(session_id);
    }

    fn handle_server_startup_failure(&mut self, error: &str) {
        self.server_failure_surfaced = true;
        self.restore_pending_submits_to_prompt();
        if let Some(session_id) = self.initial_session_id.clone() {
            let running = self
                .context
                .session
                .read()
                .transcript_window(&session_id)
                .is_some_and(|window| window.loading.is_some());
            if running {
                self.context
                    .session
                    .write()
                    .fail_transcript_load(&session_id, "local server failed to start".to_string());
            }
        }
        trace::line(format_args!(
            "STARTUP server_failed={}",
            error.lines().next().unwrap_or("unknown")
        ));
        self.toast
            .show(ToastVariant::Error, "Local server failed to start", 4000);
        self.alert_dialog
            .set_message(&format!("Local server failed to start:\n{error}"));
        self.alert_dialog.open();
    }

    fn submit_gated(&self) -> bool {
        submit_gate(&self.context.server_state(), self.continue_settled).is_some()
    }

    fn queue_pending_submit(&mut self, pending: PendingSubmit) {
        self.pending_submits.push_back(pending);
        self.context.set_prompt_queued(true);
        self.event_caused_change = true;
    }

    fn restore_prompt_input(&mut self, input: &str) {
        let existing = self.prompt.get_input().to_string();
        let restored = merge_restored_input(&existing, input);
        self.prompt.set_input(restored);
        self.context.show_prompt();
        self.event_caused_change = true;
    }

    fn restore_pending_submits_to_prompt(&mut self) {
        let mut restored = String::new();
        for pending in self.pending_submits.drain(..) {
            if !restored.is_empty() {
                restored.push('\n');
            }
            restored.push_str(&pending.input);
        }
        self.context.set_prompt_queued(false);
        if !restored.is_empty() {
            self.restore_prompt_input(&restored);
        }
    }

    fn drain_pending_submits(&mut self) -> anyhow::Result<()> {
        if self.submit_gated() {
            return Ok(());
        }
        while let Some(pending) = self.pending_submits.pop_front() {
            if self.submit_gated() {
                self.pending_submits.push_front(pending);
                self.context.set_prompt_queued(true);
                break;
            }
            self.context
                .set_prompt_queued(!self.pending_submits.is_empty());
            self.deliver_prompt(
                pending.input,
                pending.shell_mode,
                pending.agent,
                pending.model,
                pending.variant,
                true,
            )?;
        }
        self.context.set_prompt_queued(false);
        Ok(())
    }

    fn sync_startup_state(&mut self) -> anyhow::Result<bool> {
        let mut changed = false;
        if !self.continue_settled {
            if let Some(shared) = self.continue_resolution.clone() {
                let state = shared
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone();
                match state {
                    SessionResolution::Pending => {}
                    SessionResolution::Resolved(session) => {
                        self.continue_settled = true;
                        self.continue_resolution = None;
                        self.context.set_session_resolving(false);
                        trace::startup_phase("session_resolved");
                        changed = true;
                        match session {
                            Some(session_id) => {
                                self.initial_session_id = Some(session_id.clone());
                                self.context.navigate(Route::Session {
                                    session_id: session_id.clone(),
                                });
                                self.context.session.write().begin_transcript_load(
                                    &session_id,
                                    TranscriptLoadKind::Initial,
                                );
                                self.ensure_session_view(&session_id);
                                self.maybe_start_initial_history();
                            }
                            None => {
                                self.toast.show(
                                    ToastVariant::Info,
                                    "No previous session to continue; starting a new session",
                                    2400,
                                );
                            }
                        }
                    }
                    SessionResolution::Failed(error) => {
                        self.continue_settled = true;
                        self.continue_resolution = None;
                        self.context.set_session_resolving(false);
                        trace::startup_phase("session_resolved");
                        changed = true;
                        self.restore_pending_submits_to_prompt();
                        self.toast.show(
                            ToastVariant::Error,
                            &format!("Failed to resolve previous session: {error}"),
                            4000,
                        );
                        self.alert_dialog
                            .set_message(&format!("Failed to resolve previous session:\n{error}"));
                        self.alert_dialog.open();
                    }
                }
            } else {
                self.continue_settled = true;
            }
        }
        if let Some(shared) = self.server_readiness.clone() {
            let state = shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            match state {
                ServerReadiness::Connecting => {
                    if self.context.server_state() != ServerReadiness::Connecting {
                        self.context.set_server_state(ServerReadiness::Connecting);
                        changed = true;
                    }
                }
                ServerReadiness::Ready => {
                    if self.context.server_state() != ServerReadiness::Ready {
                        self.context.set_server_state(ServerReadiness::Ready);
                        changed = true;
                    }
                    if !self.startup_work_started {
                        self.start_deferred_startup_work();
                        changed = true;
                    }
                    self.maybe_start_initial_history();
                }
                ServerReadiness::Failed(error) => {
                    if self.context.server_state() != ServerReadiness::Failed(error.clone()) {
                        self.context
                            .set_server_state(ServerReadiness::Failed(error.clone()));
                        changed = true;
                    }
                    if !self.server_failure_surfaced {
                        self.handle_server_startup_failure(&error);
                        changed = true;
                    }
                }
            }
        } else {
            if !self.startup_work_started {
                self.start_deferred_startup_work();
                changed = true;
            }
            self.maybe_start_initial_history();
        }
        if !self.submit_gated() && !self.pending_submits.is_empty() {
            self.drain_pending_submits()?;
            changed = true;
        }
        Ok(changed)
    }

    fn spawn_bootstrap_fetch(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        let event_tx = self.event_tx.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let mut data = BootstrapData::default();
            let mut budget_exhausted = false;

            if bootstrap_call_allowed(started.elapsed()) {
                data.providers = Some(
                    client
                        .get_config_providers()
                        .map_err(|error| error.to_string()),
                );
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.agents = Some(client.list_agents().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.skills = Some(client.list_skills().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.sessions = Some(
                    client
                        .list_workspace_sessions_filtered(None, None)
                        .map_err(|error| error.to_string()),
                );
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.session_status = Some(
                    client
                        .get_session_status()
                        .map_err(|error| error.to_string()),
                );
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.lsp = Some(client.get_lsp_servers().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.mcp = Some(client.get_mcp_status().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            let workspace_dir = std::env::current_dir()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            data.git_branch = detect_git_branch(&workspace_dir);
            data.budget_exhausted = budget_exhausted;
            if budget_exhausted {
                trace::line(format_args!(
                    "BOOTSTRAP deferred refresh budget reached after {:.0}ms; skipped remaining prefetch",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
            }
            let _ = event_tx.send(Event::Custom(CustomEvent::BootstrapLoaded(Box::new(data))));
        });
    }

    fn spawn_aux_refresh_fetch(&mut self) {
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        let event_tx = self.event_tx.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let mut data = BootstrapData::default();
            let mut budget_exhausted = false;

            if bootstrap_call_allowed(started.elapsed()) {
                data.sessions = Some(
                    client
                        .list_workspace_sessions_filtered(None, None)
                        .map_err(|error| error.to_string()),
                );
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.session_status = Some(
                    client
                        .get_session_status()
                        .map_err(|error| error.to_string()),
                );
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.skills = Some(client.list_skills().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.lsp = Some(client.get_lsp_servers().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            if bootstrap_call_allowed(started.elapsed()) {
                data.mcp = Some(client.get_mcp_status().map_err(|error| error.to_string()));
            } else {
                budget_exhausted = true;
            }
            let workspace_dir = std::env::current_dir()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            data.git_branch = detect_git_branch(&workspace_dir);
            data.budget_exhausted = budget_exhausted;
            if budget_exhausted {
                trace::line(format_args!(
                    "BOOTSTRAP periodic aux refresh budget reached after {:.0}ms; skipped remaining prefetch",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
            }
            let _ = event_tx.send(Event::Custom(CustomEvent::AuxRefreshLoaded(Box::new(data))));
        });
    }

    fn spawn_initial_session_load(&mut self, session_id: String) {
        let Some(client) = self.context.get_api_client() else {
            self.context
                .session
                .write()
                .fail_transcript_load(&session_id, "no server connection".to_string());
            return;
        };
        let event_tx = self.event_tx.clone();
        thread::spawn(move || {
            let result = fetch_initial_session_snapshot(&client, &session_id).map(Box::new);
            let _ = event_tx.send(Event::Custom(CustomEvent::InitialSessionLoaded {
                session_id,
                result,
            }));
        });
    }

    fn apply_bootstrap_data(&mut self, data: BootstrapData) {
        let BootstrapData {
            providers,
            agents,
            skills,
            sessions,
            session_status,
            lsp,
            mcp,
            git_branch,
            budget_exhausted,
        } = data;
        let mut failed: Vec<String> = Vec::new();

        match providers {
            Some(Ok(providers)) => self.apply_provider_list(providers),
            Some(Err(error)) => {
                self.context.set_has_connected_provider(false);
                failed.push(format!("providers: {error}"));
            }
            None => {}
        }
        match agents {
            Some(Ok(agents)) => self.apply_agent_list(agents),
            Some(Err(error)) => failed.push(format!("agents: {error}")),
            None => {}
        }
        match skills {
            Some(Ok(skills)) => self.apply_skill_list(skills),
            Some(Err(error)) => failed.push(format!("skills: {error}")),
            None => {}
        }
        let status_map = match session_status {
            Some(Ok(map)) => map,
            Some(Err(error)) => {
                failed.push(format!("session status: {error}"));
                HashMap::new()
            }
            None => HashMap::new(),
        };
        if let Some(result) = sessions {
            match result {
                Ok(sessions) => {
                    if self.session_list_dialog.query().trim().is_empty() {
                        self.apply_session_list(sessions, status_map);
                    }
                }
                Err(error) => failed.push(format!("sessions: {error}")),
            }
        }
        match lsp {
            Some(Ok(servers)) => self.apply_lsp_servers(servers),
            Some(Err(error)) => failed.push(format!("lsp: {error}")),
            None => {}
        }
        match mcp {
            Some(Ok(servers)) => self.apply_mcp_servers(servers),
            Some(Err(error)) => failed.push(format!("mcp: {error}")),
            None => {}
        }
        *self.context.git_branch.write() = git_branch;

        if !failed.is_empty() {
            let summary = failed.join("; ");
            trace::line(format_args!(
                "BOOTSTRAP deferred refresh degraded: {}",
                summary
            ));
            self.toast.show(
                ToastVariant::Warning,
                "Some background data is unavailable; retrying",
                2400,
            );
        } else if budget_exhausted {
            trace::line(format_args!(
                "BOOTSTRAP deferred refresh stopped at budget; remaining data loads on tick"
            ));
        }
    }

    fn apply_initial_session_snapshot(
        &mut self,
        session_id: &str,
        result: Result<Box<InitialSessionSnapshot>, String>,
    ) {
        match result {
            Ok(snapshot) => {
                let InitialSessionSnapshot {
                    session,
                    paged,
                    full_messages,
                    full_bytes,
                    get_session,
                    get_messages,
                    permissions,
                    question,
                } = *snapshot;
                let message_count;
                {
                    let mut session_ctx = self.context.session.write();
                    session_ctx.upsert_session(map_api_session(&session));
                    if let Some(page) = paged {
                        message_count = page.messages.len();
                        let mapped: Vec<Message> =
                            page.messages.iter().map(map_api_message).collect();
                        session_ctx.set_paged_messages(
                            session_id,
                            mapped,
                            page.before,
                            page.after,
                            page.has_older,
                            page.has_newer,
                            page.total_count,
                        );
                    } else {
                        let full = full_messages.unwrap_or_default();
                        message_count = full.len();
                        let mapped: Vec<Message> = full.iter().map(map_api_message).collect();
                        session_ctx.set_messages(session_id, mapped);
                        session_ctx.finish_transcript_load(session_id);
                    }
                }
                trace::record_sync(get_session, get_messages, message_count, full_bytes);
                trace::set_loaded_pages(if message_count == 0 { 0 } else { 1 });
                trace::set_cache_entries(if message_count == 0 { 0 } else { 1 }, full_bytes as u64);
                self.context.set_pending_permissions(permissions.len());
                self.permission_prompt.set_requests(
                    permissions
                        .into_iter()
                        .map(|request| map_api_permission_request(&request))
                        .collect(),
                );
                self.sync_question_prompt(question, session_id);
                self.last_session_sync = Instant::now();
                if matches!(
                    self.context.current_route(),
                    Route::Session { session_id: active } if active == session_id
                ) {
                    self.apply_session_model(session_id);
                    self.emit_perf_event("resume", Some(session_id));
                }
                self.event_caused_change = true;
            }
            Err(error) => {
                self.context
                    .session
                    .write()
                    .fail_transcript_load(session_id, error.clone());
                self.event_caused_change = true;
                self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to load session: {error}"),
                    4000,
                );
                self.alert_dialog
                    .set_message(&format!("Failed to load session:\n{error}"));
                self.alert_dialog.open();
            }
        }
    }

    fn sync_session_from_server(&mut self, session_id: &str) -> anyhow::Result<()> {
        let Some(client) = self.context.get_api_client() else {
            return Ok(());
        };

        let get_session_started = Instant::now();
        let session = client.get_session(session_id)?;
        let get_session_elapsed = get_session_started.elapsed();
        let viewing_older_page = self
            .context
            .session
            .read()
            .transcript_window(session_id)
            .is_some_and(|window| window.has_newer);
        if viewing_older_page {
            // The user is reading an older page. Refresh session metadata
            // without replacing the page under them; newer pages load when
            // they scroll down or jump via the timeline.
            let mut session_ctx = self.context.session.write();
            session_ctx.upsert_session(map_api_session(&session));
            drop(session_ctx);
            trace::record_sync(get_session_elapsed, Duration::ZERO, 0, 0);
        } else {
            let get_messages_started = Instant::now();
            match client.get_message_page_with_size(
                session_id,
                TRANSCRIPT_PAGE_LIMIT,
                None,
                None,
                None,
            ) {
                Ok((page, bytes)) => {
                    let get_messages_elapsed = get_messages_started.elapsed();
                    trace::record_sync(
                        get_session_elapsed,
                        get_messages_elapsed,
                        page.messages.len(),
                        bytes,
                    );
                    trace::set_loaded_pages(if page.messages.is_empty() { 0 } else { 1 });
                    trace::set_cache_entries(
                        if page.messages.is_empty() { 0 } else { 1 },
                        bytes as u64,
                    );
                    let mapped: Vec<Message> = page.messages.iter().map(map_api_message).collect();
                    let mut session_ctx = self.context.session.write();
                    session_ctx.upsert_session(map_api_session(&session));
                    session_ctx.set_paged_messages(
                        session_id,
                        mapped,
                        page.before,
                        page.after,
                        page.has_older,
                        page.has_newer,
                        page.total_count,
                    );
                }
                Err(_) => {
                    // Compatibility fallback for an older server without the
                    // paged endpoint: this still works, but loads full history.
                    let (messages, bytes) = client.get_messages_with_size(session_id)?;
                    let get_messages_elapsed = get_messages_started.elapsed();
                    trace::record_sync(
                        get_session_elapsed,
                        get_messages_elapsed,
                        messages.len(),
                        bytes,
                    );
                    let mut session_ctx = self.context.session.write();
                    session_ctx.upsert_session(map_api_session(&session));
                    session_ctx.clear_transcript_window(session_id);
                    session_ctx.set_messages(
                        session_id,
                        messages
                            .iter()
                            .map(map_api_message)
                            .collect::<Vec<Message>>(),
                    );
                }
            }
        }

        self.sync_pending_interactions(session_id)?;

        self.last_session_sync = Instant::now();
        Ok(())
    }

    fn request_page_load(&mut self, session_id: &str, kind: PageLoadKind) -> bool {
        if self.pending_page_load.is_some() {
            return false;
        }
        let load_kind = match &kind {
            PageLoadKind::Latest => TranscriptLoadKind::Newer,
            PageLoadKind::Older => TranscriptLoadKind::Older,
            PageLoadKind::Newer => TranscriptLoadKind::Newer,
            PageLoadKind::Jump(_) => TranscriptLoadKind::Jump,
        };
        let started = {
            let mut session_ctx = self.context.session.write();
            if !session_ctx.begin_transcript_load(session_id, load_kind) {
                return false;
            }
            true
        };
        if started {
            self.pending_page_load = Some(PendingPageLoad {
                session_id: session_id.to_string(),
                kind,
                queued_at: Instant::now(),
            });
            self.event_caused_change = true;
            true
        } else {
            false
        }
    }

    fn capture_scroll_edge_page_request(&mut self) {
        let Some(edge) = self
            .session_view
            .as_mut()
            .and_then(|view| view.take_scroll_edge_request())
        else {
            return;
        };
        let Some(session_id) = self.current_session_id() else {
            return;
        };
        let allowed = {
            let session_ctx = self.context.session.read();
            session_ctx
                .transcript_window(&session_id)
                .is_some_and(|window| match edge {
                    ScrollEdgeRequest::Older => window.has_older,
                    ScrollEdgeRequest::Newer => window.has_newer,
                })
        };
        if !allowed {
            return;
        }
        let kind = match edge {
            ScrollEdgeRequest::Older => PageLoadKind::Older,
            ScrollEdgeRequest::Newer => PageLoadKind::Newer,
        };
        let _ = self.request_page_load(&session_id, kind);
    }

    fn jump_to_message(&mut self, message_id: &str) {
        let Some(session_id) = self.current_session_id() else {
            return;
        };
        let already_loaded = {
            let session_ctx = self.context.session.read();
            session_ctx
                .messages
                .get(&session_id)
                .is_some_and(|messages| messages.iter().any(|m| m.id == message_id))
        };
        if already_loaded {
            if let Some(ref mut view) = self.session_view {
                view.scroll_to_message(message_id);
            }
            self.event_caused_change = true;
            return;
        }
        if self.pending_page_load.is_none() {
            let _ = self.request_page_load(&session_id, PageLoadKind::Jump(message_id.to_string()));
        }
    }

    fn process_pending_page_load(&mut self) -> bool {
        let Some(request) = self.pending_page_load.take() else {
            return false;
        };
        let Some(client) = self.context.get_api_client() else {
            let mut session_ctx = self.context.session.write();
            session_ctx
                .fail_transcript_load(&request.session_id, "no server connection".to_string());
            return true;
        };
        let window = {
            let session_ctx = self.context.session.read();
            session_ctx.transcript_window(&request.session_id).cloned()
        };
        let (before, after, around) = match &request.kind {
            PageLoadKind::Latest => (None, None, None),
            PageLoadKind::Older => (
                window.as_ref().and_then(|state| state.before.clone()),
                None,
                None,
            ),
            PageLoadKind::Newer => (
                None,
                window.as_ref().and_then(|state| state.after.clone()),
                None,
            ),
            PageLoadKind::Jump(message_id) => (None, None, Some(message_id.clone())),
        };
        if matches!(request.kind, PageLoadKind::Older) && before.is_none() {
            let mut session_ctx = self.context.session.write();
            session_ctx.fail_transcript_load(
                &request.session_id,
                "older page cursor unavailable".to_string(),
            );
            return true;
        }
        if matches!(request.kind, PageLoadKind::Newer) && after.is_none() {
            let mut session_ctx = self.context.session.write();
            session_ctx.fail_transcript_load(
                &request.session_id,
                "newer page cursor unavailable".to_string(),
            );
            return true;
        }

        trace::record_page_request();
        let load_started = Instant::now();
        let result = client.get_message_page_with_size(
            &request.session_id,
            TRANSCRIPT_PAGE_LIMIT,
            before.as_deref(),
            after.as_deref(),
            around.as_deref(),
        );
        match result {
            Ok((page, bytes)) => {
                let elapsed = load_started.elapsed();
                trace::record_page_loaded(bytes, elapsed);
                trace::record_loading_wait(request.queued_at.elapsed());
                if matches!(request.kind, PageLoadKind::Jump(_)) {
                    trace::record_timeline_jump(request.queued_at.elapsed());
                }
                let pages = if page.messages.is_empty() { 0 } else { 1 };
                trace::set_loaded_pages(pages);
                trace::set_cache_entries(pages, bytes as u64);
                let mapped: Vec<Message> = page.messages.iter().map(map_api_message).collect();
                {
                    let mut session_ctx = self.context.session.write();
                    session_ctx.set_paged_messages(
                        &request.session_id,
                        mapped,
                        page.before,
                        page.after,
                        page.has_older,
                        page.has_newer,
                        page.total_count,
                    );
                }
                if self.current_session_id().as_deref() == Some(request.session_id.as_str()) {
                    if let Some(ref mut view) = self.session_view {
                        match &request.kind {
                            PageLoadKind::Latest => view.set_pending_scroll(PendingScroll::Bottom),
                            PageLoadKind::Older => view.set_pending_scroll(PendingScroll::Bottom),
                            PageLoadKind::Newer => view.set_pending_scroll(PendingScroll::Top),
                            PageLoadKind::Jump(message_id) => {
                                view.set_pending_scroll(PendingScroll::Message(message_id.clone()))
                            }
                        }
                    }
                }
                self.event_caused_change = true;
            }
            Err(err) => {
                trace::record_load_error();
                trace::record_loading_wait(request.queued_at.elapsed());
                {
                    let mut session_ctx = self.context.session.write();
                    session_ctx.fail_transcript_load(&request.session_id, err.to_string());
                }
                self.toast.show(
                    ToastVariant::Error,
                    &format!("Failed to load transcript page: {}", err),
                    3000,
                );
                self.event_caused_change = true;
            }
        }
        true
    }

    fn current_perf_session_id(&self) -> Option<String> {
        match self.context.current_route() {
            Route::Session { session_id } => Some(session_id),
            _ => self
                .last_session_id
                .clone()
                .or_else(|| self.active_session_id.clone()),
        }
    }

    fn perf_context(&self, session_id: Option<&str>) -> trace::PerfTurnContext {
        use opencode_util::perf::{endpoint_kind_for_provider, repo_name_from_directory, PerfTags};
        let session_ctx = self.context.session.read();
        let history = session_id
            .map(|id| session_ctx.history_stats(id))
            .unwrap_or_default();
        let messages_model = session_id
            .and_then(|id| session_ctx.messages.get(id))
            .and_then(|messages| session_model_from_messages(messages));
        drop(session_ctx);

        let directory = self.context.directory.read().clone();
        let workspace_repo = repo_name_from_directory(&directory);
        let model_ref = self.context.current_model.read().clone().or(messages_model);
        let provider = self
            .context
            .current_provider
            .read()
            .clone()
            .or_else(|| model_ref.as_deref().and_then(provider_from_model));
        let model_id = model_ref.map(|model| {
            model
                .split_once('/')
                .or_else(|| model.split_once(':'))
                .map(|(_, id)| id.to_string())
                .unwrap_or(model)
        });
        let agent = self.context.current_agent.read().clone();
        let tags = PerfTags {
            hostname: Some(opencode_util::perf::hostname()),
            harness: Some("ort".to_string()),
            build_version: Some(opencode_util::perf::build_version()),
            build_commit: opencode_util::perf::build_commit(),
            model_id,
            provider_id: provider.clone(),
            workspace_repo,
            directory: (!directory.is_empty()).then_some(directory),
            agent_role: (!agent.is_empty()).then(|| agent.clone()),
            plan_mode: (!agent.is_empty()).then(|| agent == "plan"),
            thinking: None,
            endpoint_kind: provider
                .as_deref()
                .map(|provider| endpoint_kind_for_provider(provider).to_string()),
            target_endpoint_host: None,
        };
        trace::PerfTurnContext { tags, history }
    }

    fn emit_perf_event(&self, event: &str, session_id: Option<&str>) {
        let session_id = session_id
            .map(str::to_string)
            .or_else(|| self.current_perf_session_id());
        let ctx = self.perf_context(session_id.as_deref());
        trace::perf_event(event, session_id.as_deref(), &ctx);
    }

    fn set_session_status(&mut self, session_id: &str, status: SessionStatus) {
        let mut session_ctx = self.context.session.write();
        session_ctx.set_status(session_id, status);
    }

    fn refresh_session_status_from_server(&mut self, session_id: &str) {
        let Some(client) = self.context.get_api_client() else {
            return;
        };
        let Ok(status_map) = client.get_session_status() else {
            return;
        };
        if let Some(info) = status_map.get(session_id) {
            self.set_session_status(session_id, map_api_run_status(info));
        }
    }

    fn sync_prompt_spinner_style(&mut self) {
        let theme = self.context.theme.read().clone();
        let agent = self.context.current_agent.read().clone();
        self.prompt
            .set_spinner_color(agent_color_from_name(&theme, &agent));
    }

    fn sync_prompt_spinner_state(&mut self) -> bool {
        let before_active = self.prompt.spinner_active();
        let before_kind = self.prompt.spinner_task_kind();

        // While a question or permission prompt is open the run is parked on the
        // user's answer. Do not render it as an active "thinking" turn.
        let awaiting_input = self.permission_prompt.is_open || self.question_prompt.is_open;
        self.context.set_awaiting_input(awaiting_input);

        let Route::Session { session_id } = self.context.current_route() else {
            self.prompt.set_spinner_active(false);
            self.prompt.clear_interrupt_confirmation();
            return before_active != self.prompt.spinner_active()
                || before_kind != self.prompt.spinner_task_kind();
        };

        let status = {
            let session_ctx = self.context.session.read();
            session_ctx.status(&session_id).clone()
        };
        let is_active = !matches!(status, SessionStatus::Idle) && !awaiting_input;
        self.prompt.set_spinner_active(is_active);
        if !is_active {
            self.prompt.clear_interrupt_confirmation();
            return before_active != self.prompt.spinner_active()
                || before_kind != self.prompt.spinner_task_kind();
        }

        let task_kind = self.infer_spinner_task_kind(&session_id, &status);
        if self.prompt.spinner_task_kind() != task_kind {
            self.prompt.set_spinner_task_kind(task_kind);
        }

        before_active != self.prompt.spinner_active()
            || before_kind != self.prompt.spinner_task_kind()
    }

    fn infer_spinner_task_kind(&self, session_id: &str, status: &SessionStatus) -> TaskKind {
        if matches!(status, SessionStatus::Retrying { .. }) {
            return TaskKind::LlmResponse;
        }

        let session_ctx = self.context.session.read();
        let Some(messages) = session_ctx.messages.get(session_id) else {
            return TaskKind::LlmRequest;
        };
        let Some(last_message) = messages.last() else {
            return TaskKind::LlmRequest;
        };

        match last_message.role {
            MessageRole::User => TaskKind::LlmRequest,
            MessageRole::Assistant => infer_task_kind_from_message(last_message),
            MessageRole::System => TaskKind::LlmResponse,
        }
    }

    fn matches_keybind(&self, keybind_name: &str, key: KeyEvent) -> bool {
        self.context
            .keybind
            .read()
            .match_key(keybind_name, key.code, key.modifiers)
    }

    fn sync_command_palette_labels(&mut self) {
        let show_thinking = *self.context.show_thinking.read();
        let show_tool_calls = *self.context.show_tool_calls.read();
        let show_tool_details = *self.context.show_tool_details.read();
        let show_terminal_output = *self.context.show_terminal_output.read();
        let density = *self.context.message_density.read();
        let semantic_hl = *self.context.semantic_highlight.read();
        let show_header = *self.context.show_header.read();
        let show_scrollbar = *self.context.show_scrollbar.read();
        let tips_hidden = *self.context.tips_hidden.read();
        let prompt_hidden = *self.context.prompt_hidden.read();
        self.command_palette.sync_visibility_labels(
            show_thinking,
            show_tool_calls,
            show_tool_details,
            show_terminal_output,
            density,
            semantic_hl,
            show_header,
            show_scrollbar,
            tips_hidden,
            prompt_hidden,
        );
    }

    fn draw(&mut self) -> anyhow::Result<()> {
        self.context
            .set_pending_permissions(self.permission_prompt.pending_count());
        self.context
            .set_awaiting_input(self.permission_prompt.is_open || self.question_prompt.is_open);

        let route = self.context.current_route();
        if let Route::Session { session_id } = &route {
            self.ensure_session_view(session_id);
            if self.last_session_id.as_deref() != Some(session_id.as_str()) {
                self.last_session_id = Some(session_id.clone());
                std::env::set_var("OPENCODE_TUI_ACTIVE_SESSION", session_id);
            }
        } else {
            self.active_session_id = None;
            self.session_view = None;
        }
        let memory_banner = self.memory.banner();

        let context = self.context.clone();
        let prompt = &self.prompt;
        let route_for_draw = route.clone();
        let show_modal_overlay = self.has_modal_dialog_layer()
            || self.permission_prompt.is_open
            || self.question_prompt.is_open;
        let mut session_view = self.session_view.as_mut();
        let theme = self.context.theme.read().clone();
        let command_palette = &self.command_palette;
        let model_select = &self.model_select;
        let agent_select = &self.agent_select;
        let session_list_dialog = &self.session_list_dialog;
        let theme_list_dialog = &self.theme_list_dialog;
        let status_dialog = &self.status_dialog;
        let mcp_dialog = &self.mcp_dialog;
        let help_dialog = &self.help_dialog;
        let alert_dialog = &self.alert_dialog;
        let session_rename_dialog = &self.session_rename_dialog;
        let session_export_dialog = &self.session_export_dialog;
        let prompt_stash_dialog = &self.prompt_stash_dialog;
        let skill_list_dialog = &self.skill_list_dialog;
        let timeline_dialog = &self.timeline_dialog;
        let message_actions_dialog = &self.message_actions_dialog;
        let fork_dialog = &self.fork_dialog;
        let provider_dialog = &self.provider_dialog;
        let tag_dialog = &self.tag_dialog;
        let update_dialog = &self.update_dialog;
        let permission_prompt = &self.permission_prompt;
        let question_prompt = &self.question_prompt;
        let slash_popup = &self.slash_popup;
        let settings_view = &self.settings_view;
        let toast = &self.toast;
        let selection = &self.selection;
        let transcript_selection = self.transcript_selection.as_ref();

        let mut captured_lines: Vec<String> = Vec::new();

        self.terminal.draw(|frame| {
            let area = frame.size();
            if area.width < 10 || area.height < 10 {
                return;
            }

            let mut prompt_anchor: Option<ratatui::layout::Rect> = None;
            match route_for_draw {
                Route::Home => {
                    let home = HomeView::new(context.clone());
                    prompt_anchor = home.render_with_prompt(frame, area, prompt);
                }
                Route::Session { .. } => {
                    if let Some(view) = session_view.as_mut() {
                        prompt_anchor = view.render(frame, area, prompt);
                    } else {
                        let home = HomeView::new(context.clone());
                        prompt_anchor = home.render_with_prompt(frame, area, prompt);
                    }
                }
                Route::Settings => {
                    settings_view.render(frame, area, prompt, &context);
                }
                _ => {
                    let home = HomeView::new(context.clone());
                    prompt_anchor = home.render_with_prompt(frame, area, prompt);
                }
            }

            let transcript_area = session_view.as_ref().and_then(|view| view.messages_area());
            let transcript_scroll_offset = session_view
                .as_ref()
                .map(|view| view.scroll_offset())
                .unwrap_or(0);

            if show_modal_overlay {
                let modal_backdrop = ratatui::widgets::Block::default()
                    .style(ratatui::style::Style::default().bg(theme.background_menu));
                frame.render_widget(modal_backdrop, area);
            }

            // Persistent memory-pressure banner. Sits just above the prompt when
            // one is visible, otherwise on the bottom edge, so it never covers
            // the prompt or dialogs it does not need to.
            if let Some(banner) = memory_banner.as_ref() {
                let width = area.width.saturating_sub(4).max(8);
                let height = memory_banner_height(&banner.text, width);
                let x = area.x + (area.width.saturating_sub(width)) / 2;
                let y = match prompt_anchor {
                    Some(anchor) if anchor.y >= area.y.saturating_add(height) => {
                        anchor.y.saturating_sub(height)
                    }
                    Some(_) => area.y,
                    None => area.bottom().saturating_sub(height),
                };
                let banner_area = ratatui::layout::Rect {
                    x,
                    y,
                    width,
                    height,
                };
                render_memory_banner(frame, banner_area, &theme, banner.level, &banner.text);
            }

            // Anchor the inline slash menu to the prompt it was opened from. When the
            // prompt is not rendered (e.g. hidden while scrolled up), fall back to the
            // bottom edge so the menu stays near the input.
            let slash_anchor = prompt_anchor.unwrap_or_else(|| {
                ratatui::layout::Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1)
            });
            slash_popup.render(frame, slash_anchor, &theme);
            command_palette.render(frame, area, &theme);
            model_select.render(frame, area, &theme);
            agent_select.render(frame, area, &theme);
            session_list_dialog.render(frame, area, &theme);
            theme_list_dialog.render(frame, area, &theme);
            status_dialog.render(frame, area, &theme);
            mcp_dialog.render(frame, area, &theme);
            help_dialog.render(frame, area, &theme);
            alert_dialog.render(frame, area, &theme);
            session_rename_dialog.render(frame, area, &theme);
            session_export_dialog.render(frame, area, &theme);
            prompt_stash_dialog.render(frame, area, &theme);
            skill_list_dialog.render(frame, area, &theme);
            timeline_dialog.render(frame, area, &theme);
            message_actions_dialog.render(frame, area, &theme);
            fork_dialog.render(frame, area, &theme);
            provider_dialog.render(frame, area, &theme);
            tag_dialog.render(frame, area, &theme);
            update_dialog.render(frame, area, &theme);
            permission_prompt.render(frame, area, &theme);
            question_prompt.render(frame, area, &theme);

            // Render toast notification (top-right corner)
            if toast.is_visible() {
                let toast_width = 60u16.min(area.width.saturating_sub(4));
                let toast_height = toast.desired_height(toast_width);
                let base_x = area.x + area.width.saturating_sub(toast_width.saturating_add(2));
                let max_x = area.x + area.width.saturating_sub(toast_width);
                let toast_x = base_x.saturating_add(toast.slide_offset()).min(max_x);
                let toast_area = ratatui::layout::Rect {
                    x: toast_x,
                    y: 2.min(area.height.saturating_sub(1)),
                    width: toast_width,
                    height: toast_height.min(area.height.saturating_sub(2)),
                };
                toast.render(frame, toast_area, &theme);
            }

            // Snapshot the rendered buffer for text selection (before highlight overlay)
            let buf = frame.buffer_mut();
            captured_lines.clear();
            for y in area.y..area.y + area.height {
                let mut line = String::with_capacity(area.width as usize);
                for x in area.x..area.x + area.width {
                    let cell = buf.get(x, y);
                    line.push_str(cell.symbol());
                }
                let trimmed = line.trim_end().to_string();
                captured_lines.push(trimmed);
            }

            // Render selection highlight — invert colors on non-empty cells,
            // matching standard terminal selection behavior (like opentui).
            if selection.is_active() {
                use ratatui::style::Color;
                for y in area.y..area.y + area.height {
                    for x in area.x..area.x + area.width {
                        let selected = screen_cell_is_selected(
                            x,
                            y,
                            transcript_area,
                            transcript_scroll_offset,
                            transcript_selection,
                            selection,
                        );
                        if !selected {
                            continue;
                        }
                        // Code-fence frame rows stay visible but are not part of
                        // the selection, so do not invert them. This makes it
                        // obvious which rows will be copied.
                        if transcript_selection.is_some()
                            && session_view
                                .as_ref()
                                .is_some_and(|sv| sv.is_code_chrome_screen_row(y))
                        {
                            continue;
                        }
                        let cell = buf.get(x, y);
                        let sym = cell.symbol();
                        // Only highlight cells with visible text content
                        if sym.is_empty() || sym.chars().all(|c| c == ' ') {
                            continue;
                        }
                        let cell = buf.get_mut(x, y);
                        // Resolve Reset to concrete terminal defaults before swapping.
                        // Reset fg = terminal default foreground (typically white/light).
                        // Reset bg = terminal default background (typically black/dark).
                        let fg = if cell.fg == Color::Reset {
                            Color::White
                        } else {
                            cell.fg
                        };
                        let bg = if cell.bg == Color::Reset {
                            Color::Black
                        } else {
                            cell.bg
                        };
                        cell.fg = bg;
                        cell.bg = fg;
                    }
                }
            }
        })?;

        self.screen_lines = captured_lines;
        if self.transcript_selection.is_some() {
            self.merge_transcript_lines();
        }
        Ok(())
    }
}

/// Whether a rendered screen cell lies inside the active selection.
///
/// Transcript selections are anchored in content-line coordinates so the
/// highlight stays on the selected text as the transcript scrolls. Screen
/// coordinate selections are only used for non-transcript surfaces.
fn screen_cell_is_selected(
    x: u16,
    y: u16,
    transcript_area: Option<ratatui::layout::Rect>,
    transcript_scroll_offset: usize,
    transcript_selection: Option<&ContentSelection>,
    screen_selection: &Selection,
) -> bool {
    if let (Some(ts), Some(area)) = (transcript_selection, transcript_area) {
        if y < area.y || y >= area.y.saturating_add(area.height) {
            return false;
        }
        let line = transcript_scroll_offset.saturating_add(usize::from(y - area.y));
        return ts.is_selected(line, x);
    }
    screen_selection.is_selected(y, x)
}

/// Build clipboard text for a transcript selection from accumulated content
/// lines and their copy plan.
///
/// Normal rows keep column clipping and trailing-whitespace cleanup. Fenced
/// code rows emit their raw source line; frame and soft-wrap continuation rows
/// are skipped. A selection that starts inside a wrapped continuation includes
/// the parent source line once.
fn compose_transcript_selection(
    ts: &ContentSelection,
    lines: &HashMap<usize, String>,
    copy_rows: &HashMap<usize, CopyRow>,
) -> String {
    let (r0, _, r1, _) = ts.bounds();
    let mut emitted_code_starts: HashSet<usize> = HashSet::new();
    let mut out: Vec<String> = Vec::new();

    for row in r0..=r1 {
        match copy_rows.get(&row) {
            Some(CopyRow::CodeChrome) => continue,
            Some(CopyRow::CodeStart(raw)) => {
                if emitted_code_starts.insert(row) {
                    // Source code preserves authored indentation and spacing.
                    out.push(raw.clone());
                }
                continue;
            }
            Some(CopyRow::CodeContinuation) => {
                if let Some((start_row, raw)) = code_start_for_continuation(row, copy_rows) {
                    if emitted_code_starts.insert(start_row) {
                        out.push(raw);
                    }
                }
                continue;
            }
            _ => {}
        }

        let Some(line) = lines.get(&row) else {
            continue;
        };
        let Some(selected) = ts.selected_text_for_line(row, line) else {
            continue;
        };
        let selected = selected.trim_end();
        out.push(clean_selection_line(selected).to_string());
    }

    out.join("\n")
}

/// Walk backwards from a wrapped code continuation row to the source line that
/// produced it. Stops at the block frame.
fn code_start_for_continuation(
    row: usize,
    copy_rows: &HashMap<usize, CopyRow>,
) -> Option<(usize, String)> {
    let mut cursor = row;
    while cursor > 0 {
        cursor -= 1;
        match copy_rows.get(&cursor) {
            Some(CopyRow::CodeStart(raw)) => return Some((cursor, raw.clone())),
            Some(CopyRow::CodeChrome) => return None,
            _ => {}
        }
    }
    None
}

fn clean_selection_text(text: &str) -> String {
    text.lines()
        .map(clean_selection_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn clean_selection_line(line: &str) -> &str {
    let trimmed = line.trim_start_matches(' ');
    let Some(first) = trimmed.chars().next() else {
        return "";
    };

    if matches!(first, '│' | '┃' | '▸') {
        return trimmed
            .trim_start_matches(['│', '┃', '▸', ' '])
            .trim_start_matches(' ');
    }

    if line.len().saturating_sub(trimmed.len()) == 2 {
        return trimmed;
    }

    line
}

fn prompt_should_handle_key(key: KeyEvent) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        return matches!(
            key.code,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('b')
                | KeyCode::Char('B')
                | KeyCode::Char('f')
                | KeyCode::Char('F')
        );
    }
    true
}

fn skill_names(skills: &[SkillSummary]) -> Vec<String> {
    skills.iter().map(|skill| skill.name.clone()).collect()
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = terminal::restore();
    }
}

fn unresolved_tool_calls(messages: &[Message]) -> Vec<(String, String)> {
    let mut calls: Vec<(String, String)> = Vec::new();
    let mut resolved: HashSet<String> = HashSet::new();
    for message in messages {
        for part in &message.parts {
            match part {
                ContextMessagePart::ToolCall { id, name, .. } => {
                    calls.push((id.clone(), name.clone()));
                }
                ContextMessagePart::ToolResult { id, .. } => {
                    resolved.insert(id.clone());
                }
                _ => {}
            }
        }
    }
    calls
        .into_iter()
        .filter(|(id, _)| !resolved.contains(id))
        .collect()
}

fn transcript_incompleteness_warning(
    messages: &[Message],
    status: &SessionStatus,
) -> Option<String> {
    let unresolved = unresolved_tool_calls(messages);
    let running = !matches!(status, SessionStatus::Idle);
    if !running && unresolved.is_empty() {
        return None;
    }

    let mut output = String::new();
    output.push_str(
        "> **Warning:** This transcript was exported while the session was still in progress. ",
    );
    if !unresolved.is_empty() {
        let names = unresolved
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        output.push_str(&format!(
            "{} tool call(s) have no recorded result ({}), so this export may be incomplete. ",
            unresolved.len(),
            names
        ));
    }
    output.push_str("Re-export after the run finishes for a complete transcript.\n\n");
    Some(output)
}

fn format_transcript_message(message: &Message, options: TranscriptOptions) -> String {
    let mut output = String::new();
    match message.role {
        MessageRole::User => output.push_str("## User\n\n"),
        MessageRole::Assistant => output.push_str(&assistant_header(message, options)),
        MessageRole::System => output.push_str("## System\n\n"),
    }

    let mut tool_names = HashMap::new();
    let mut wrote_body = false;
    for part in &message.parts {
        let rendered = format_transcript_part(part, options, &mut tool_names);
        if rendered.is_empty() {
            continue;
        }
        wrote_body = true;
        output.push_str(&rendered);
    }

    if !wrote_body {
        if message.content.trim().is_empty() {
            output.push_str("_Empty message_\n\n");
        } else {
            output.push_str(&message.content);
            output.push_str("\n\n");
        }
    }

    output
}

fn assistant_header(message: &Message, options: TranscriptOptions) -> String {
    if !options.include_assistant_metadata {
        return "## Assistant\n\n".to_string();
    }

    let mut parts = Vec::new();
    if let Some(agent) = message
        .agent
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        parts.push(title_case(agent));
    }
    if let Some(model) = message
        .model
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        parts.push(model.to_string());
    }
    if let Some(completed_at) = message.completed_at {
        let duration_ms = completed_at
            .signed_duration_since(message.created_at)
            .num_milliseconds();
        if duration_ms > 0 {
            parts.push(format_duration(duration_ms));
        }
    }

    if parts.is_empty() {
        "## Assistant\n\n".to_string()
    } else {
        format!("## Assistant ({})\n\n", parts.join(" · "))
    }
}

fn format_transcript_part(
    part: &ContextMessagePart,
    options: TranscriptOptions,
    tool_names: &mut HashMap<String, String>,
) -> String {
    match part {
        ContextMessagePart::Text { text } => {
            if text.trim().is_empty() {
                String::new()
            } else {
                format!("{}\n\n", text)
            }
        }
        ContextMessagePart::Reasoning { text } => {
            if options.include_thinking && !text.trim().is_empty() {
                format!("_Thinking:_\n\n{}\n\n", text)
            } else {
                String::new()
            }
        }
        ContextMessagePart::File { path, .. } => format!("**File:** `{}`\n\n", path),
        ContextMessagePart::Image { url } => format!("**Image:** {}\n\n", url),
        ContextMessagePart::Compaction { summary } => {
            if summary.trim().is_empty() {
                "_Session compacted._\n\n".to_string()
            } else {
                format!("_Session compacted._\n\n{}\n\n", summary)
            }
        }
        ContextMessagePart::ToolCall {
            id,
            name,
            arguments,
        } => {
            tool_names.insert(id.clone(), name.clone());
            let mut output = format!("**Tool: {}**\n", name);
            if options.include_tool_details && !arguments.trim().is_empty() {
                output.push_str("\n**Input:**\n```json\n");
                output.push_str(arguments);
                output.push_str("\n```\n");
            }
            output.push('\n');
            output
        }
        ContextMessagePart::ToolResult {
            id,
            result,
            is_error,
        } => {
            if !options.include_tool_details || result.trim().is_empty() {
                return String::new();
            }
            let label = if *is_error { "Error" } else { "Output" };
            let mut output = String::new();
            if !tool_names.contains_key(id) {
                output.push_str("**Tool**\n\n");
            }
            output.push_str(&format!("**{}:**\n```\n{}\n```\n\n", label, result));
            output
        }
    }
}

fn format_duration(duration_ms: i64) -> String {
    format!("{:.1}s", duration_ms as f64 / 1000.0)
}

fn title_case(input: &str) -> String {
    input
        .split(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            let Some(first) = chars.next() else {
                return String::new();
            };
            let mut word = String::new();
            word.extend(first.to_uppercase());
            word.push_str(&chars.as_str().to_ascii_lowercase());
            word
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// First direct child by ascending id, matching the reference `children()`
/// sort. Returns `None` for an empty child list.
fn select_first_child(children: &[String]) -> Option<String> {
    let mut sorted: Vec<&String> = children.iter().collect();
    sorted.sort();
    sorted.first().map(|id| id.to_string())
}

/// First sibling by ascending id that is not the current session. Used when
/// `session_child_first` is invoked from within a child session, mirroring the
/// reference's `children().find((x) => !!x.parentID)` common case.
fn select_first_sibling(siblings: &[String], current: &str) -> Option<String> {
    let mut sorted: Vec<&String> = siblings.iter().collect();
    sorted.sort();
    sorted
        .into_iter()
        .find(|id| id.as_str() != current)
        .map(|id| id.to_string())
}

/// Cycle siblings by ascending id. `direction` is +1 for the reference's
/// "next child" and -1 for "previous child". The reference computes
/// `index - direction`, so "next" moves toward the lower index; this matches
/// that ordering exactly.
fn cycle_sibling(siblings: &[String], current: &str, direction: i32) -> Option<String> {
    if siblings.len() <= 1 {
        return None;
    }
    let mut sorted: Vec<&String> = siblings.iter().collect();
    sorted.sort();
    let index = sorted.iter().position(|id| id.as_str() == current)?;
    let len = sorted.len() as i32;
    let next = ((index as i32 - direction) % len + len) % len;
    sorted.get(next as usize).map(|id| id.to_string())
}

fn map_api_session(session: &SessionInfo) -> Session {
    Session {
        id: session.id.clone(),
        title: session.title.clone(),
        created_at: Utc
            .timestamp_millis_opt(session.time.created)
            .single()
            .unwrap_or_else(Utc::now),
        updated_at: Utc
            .timestamp_millis_opt(session.time.updated)
            .single()
            .unwrap_or_else(Utc::now),
        parent_id: session.parent_id.clone(),
        share: None,
    }
}

fn map_api_message(message: &MessageInfo) -> Message {
    let parts: Vec<ContextMessagePart> = message
        .parts
        .iter()
        .filter_map(map_api_message_part)
        .collect();

    Message {
        id: message.id.clone(),
        role: match message.role.as_str() {
            "assistant" => MessageRole::Assistant,
            "system" => MessageRole::System,
            _ => MessageRole::User,
        },
        content: parts
            .iter()
            .map(message_part_text)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        created_at: Utc
            .timestamp_millis_opt(message.created_at)
            .single()
            .unwrap_or_else(Utc::now),
        completed_at: message
            .completed_at
            .and_then(|ts| Utc.timestamp_millis_opt(ts).single()),
        agent: message.agent.clone(),
        model: message.model.clone(),
        mode: message.mode.clone(),
        finish: message.finish.clone(),
        error: message.error.clone(),
        cost: message.cost,
        tokens: TokenUsage {
            input: message.tokens.input,
            output: message.tokens.output,
            reasoning: message.tokens.reasoning,
            cache_read: message.tokens.cache_read,
            cache_write: message.tokens.cache_write,
        },
        queued: message.queued,
        acknowledged: false,
        parts,
    }
}

fn map_api_message_part(part: &crate::api::MessagePart) -> Option<ContextMessagePart> {
    if part.part_type == "compaction" {
        let summary = part.text.clone().unwrap_or_default();
        return Some(ContextMessagePart::Compaction { summary });
    }

    if let Some(text) = &part.text {
        if part.ignored == Some(true) {
            return None;
        }
        if part.part_type == "reasoning" {
            return Some(ContextMessagePart::Reasoning { text: text.clone() });
        }
        // Skip synthetic text parts (auto-continue prompts, etc.)
        if part.synthetic == Some(true) {
            return None;
        }
        return Some(ContextMessagePart::Text { text: text.clone() });
    }

    if let Some(file) = &part.file {
        return Some(ContextMessagePart::File {
            path: file.filename.clone(),
            mime: file.mime.clone(),
        });
    }

    if let Some(tool_call) = &part.tool_call {
        let arguments = if let Some(value) = tool_call.input.as_str() {
            value.to_string()
        } else {
            tool_call.input.to_string()
        };
        return Some(ContextMessagePart::ToolCall {
            id: tool_call.id.clone(),
            name: tool_call.name.clone(),
            arguments,
        });
    }

    if let Some(tool_result) = &part.tool_result {
        return Some(ContextMessagePart::ToolResult {
            id: tool_result.tool_call_id.clone(),
            result: tool_result.content.clone(),
            is_error: tool_result.is_error,
        });
    }

    None
}

fn message_part_text(part: &ContextMessagePart) -> String {
    match part {
        ContextMessagePart::Text { text } => text.clone(),
        ContextMessagePart::Reasoning { text } => format!("[reasoning] {}", text),
        ContextMessagePart::ToolCall {
            name, arguments, ..
        } => format!("[tool:{}] {}", name, arguments),
        ContextMessagePart::ToolResult {
            result, is_error, ..
        } => {
            if *is_error {
                return format!("[tool-error] {}", result);
            }
            format!("[tool-result] {}", result)
        }
        ContextMessagePart::File { path, .. } => format!("[file] {}", path),
        ContextMessagePart::Image { url } => format!("[image] {}", url),
        ContextMessagePart::Compaction { summary } => {
            format!("[compacted] {}", summary)
        }
    }
}

fn infer_task_kind_from_message(message: &Message) -> TaskKind {
    let Some(last_part) = message.parts.last() else {
        return TaskKind::LlmResponse;
    };

    match last_part {
        ContextMessagePart::Text { .. } | ContextMessagePart::Reasoning { .. } => {
            TaskKind::LlmResponse
        }
        ContextMessagePart::Compaction { .. } => TaskKind::LlmResponse,
        ContextMessagePart::ToolCall { name, .. } => task_kind_from_tool_name(name),
        ContextMessagePart::ToolResult { id, .. } => message
            .parts
            .iter()
            .rev()
            .find_map(|part| match part {
                ContextMessagePart::ToolCall {
                    id: call_id, name, ..
                } if call_id == id => Some(task_kind_from_tool_name(name)),
                _ => None,
            })
            .unwrap_or(TaskKind::ToolCall),
        ContextMessagePart::File { .. } => TaskKind::FileRead,
        ContextMessagePart::Image { .. } => TaskKind::LlmResponse,
    }
}

fn task_kind_from_tool_name(name: &str) -> TaskKind {
    let normalized = name.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return TaskKind::ToolCall;
    }

    if normalized.contains("read")
        || normalized.contains("grep")
        || normalized.contains("glob")
        || normalized.contains("list")
    {
        return TaskKind::FileRead;
    }
    if normalized.contains("write")
        || normalized.contains("edit")
        || normalized.contains("patch")
        || normalized.contains("todo")
    {
        return TaskKind::FileWrite;
    }
    if normalized.contains("bash")
        || normalized.contains("shell")
        || normalized.contains("exec")
        || normalized.contains("command")
    {
        return TaskKind::CommandExec;
    }

    TaskKind::ToolCall
}

fn map_mcp_status(server: &McpStatusInfo) -> McpConnectionStatus {
    match server.status.as_str() {
        "connected" => McpConnectionStatus::Connected,
        "failed" => McpConnectionStatus::Failed,
        "needs_auth" => McpConnectionStatus::NeedsAuth,
        "needs_client_registration" => McpConnectionStatus::NeedsClientRegistration,
        "disabled" => McpConnectionStatus::Disabled,
        _ => McpConnectionStatus::Disconnected,
    }
}

/// BUG-057: whether a confirmed `Esc` interrupt may proceed given the TUI's
/// cached local run status.
///
/// Always `true`. This is a named policy seam so a future change cannot silently
/// re-introduce a local-status gate, which can drop a legitimate interrupt when
/// the cache lags or desyncs from the server. The server is authoritative and
/// answers `aborted:false` when nothing was running.
fn interrupt_ignores_cached_status(_status: &SessionStatus) -> bool {
    true
}

/// Whether the current route owns Esc for interrupting a run.
///
/// Esc is bound to `session_interrupt`, but interrupting only makes sense on the
/// transcript routes. Settings and Help must receive Esc so they can navigate
/// back instead of having it silently consumed by the interrupt no-op.
fn route_handles_session_interrupt(route: &Route) -> bool {
    matches!(route, Route::Home | Route::Session { .. })
}

/// How the TUI should react to a server abort response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InterruptOutcome {
    /// The server cancelled a run (or did not say otherwise); keep the
    /// confirmation latched until the session status changes.
    Latch,
    /// The server explicitly reported nothing to abort.
    NothingToInterrupt,
}

/// Interpret the `POST /session/{id}/abort` response. A missing `aborted` field
/// defaults to latching, matching the prior behavior; only an explicit `false`
/// means nothing was running.
fn interpret_abort_response(value: &serde_json::Value) -> InterruptOutcome {
    match value.get("aborted").and_then(|item| item.as_bool()) {
        Some(false) => InterruptOutcome::NothingToInterrupt,
        _ => InterruptOutcome::Latch,
    }
}

fn map_api_run_status(status: &crate::api::SessionStatusInfo) -> SessionStatus {
    if status.busy {
        if status.status.eq_ignore_ascii_case("retry") {
            return SessionStatus::Retrying {
                message: status.message.clone().unwrap_or_default(),
                attempt: status.attempt.unwrap_or(0),
                next: status.next.unwrap_or_default(),
            };
        }
        return SessionStatus::Running;
    }
    SessionStatus::Idle
}

fn agent_color_from_name(theme: &crate::theme::Theme, agent_name: &str) -> ratatui::style::Color {
    if theme.agent_colors.is_empty() {
        return theme.primary;
    }
    let mut hasher = DefaultHasher::new();
    agent_name.hash(&mut hasher);
    let idx = (hasher.finish() as usize) % theme.agent_colors.len();
    theme.agent_colors[idx]
}

fn event_is_scroll(event: &Event) -> bool {
    match event {
        Event::Mouse(mouse) => matches!(
            mouse.kind,
            crossterm::event::MouseEventKind::ScrollUp
                | crossterm::event::MouseEventKind::ScrollDown
        ),
        Event::Key(key) => matches!(
            key.code,
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End
        ),
        _ => false,
    }
}

fn provider_from_model(model: &str) -> Option<String> {
    let model = model.trim();
    let (provider, _) = model
        .split_once('/')
        .or_else(|| model.split_once(':'))
        .unwrap_or((model, ""));
    if provider.is_empty() || provider == model {
        return None;
    }
    Some(provider.to_string())
}

/// The provider/model a session last ran on, taken from the newest turn that
/// recorded one. Assistant messages persist `model_provider`/`model_id` in
/// their metadata, so this survives a server restart and a fresh resume.
fn session_model_from_messages(messages: &[Message]) -> Option<String> {
    messages.iter().rev().find_map(|message| {
        message
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_string)
    })
}

fn spawn_server_event_listener(event_tx: Sender<Event>, base_url: String) {
    thread::spawn(move || {
        // A local server that has answered at least once but then stops
        // answering for this many consecutive retries (roughly five seconds at
        // the 400 ms cadence) is treated as lost. This keeps transient blips
        // from tearing down the TUI while still surfacing a dead backend.
        const RETRY_DELAY: Duration = Duration::from_millis(400);
        const LOST_AFTER_FAILURES: u32 = 12;

        let client = match reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .build()
        {
            Ok(client) => client,
            Err(err) => {
                tracing::warn!(%err, "failed to initialize server event stream client");
                return;
            }
        };

        let event_url = format!("{}/event", base_url.trim_end_matches('/'));
        let mut connected_once = false;
        let mut consecutive_failures: u32 = 0;
        loop {
            match client
                .get(&event_url)
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .send()
            {
                Ok(response) if response.status().is_success() => {
                    connected_once = true;
                    consecutive_failures = 0;
                    consume_server_event_stream(response, &event_tx);
                    // The stream ended (server closed the socket, likely because
                    // it died). Count it and let the retry loop decide whether
                    // this was a blip or a real loss.
                    consecutive_failures = consecutive_failures.saturating_add(1);
                }
                Ok(response) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    tracing::debug!(
                        url = %event_url,
                        status = %response.status(),
                        "server event stream subscription rejected"
                    );
                }
                Err(err) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    tracing::debug!(
                        url = %event_url,
                        %err,
                        "server event stream disconnected"
                    );
                }
            }

            if connected_once && consecutive_failures >= LOST_AFTER_FAILURES {
                let _ = event_tx.send(Event::Custom(CustomEvent::ServerLost));
                break;
            }
            thread::sleep(RETRY_DELAY);
        }
    });
}

fn consume_server_event_stream(response: reqwest::blocking::Response, event_tx: &Sender<Event>) {
    let mut reader = BufReader::new(response);
    let mut line = String::new();
    let mut data_lines: Vec<String> = Vec::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                forward_server_event(&data_lines, event_tx);
                break;
            }
            Ok(_) => {
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    forward_server_event(&data_lines, event_tx);
                    data_lines.clear();
                    continue;
                }
                if trimmed.starts_with(':') {
                    continue;
                }
                if let Some(payload) = trimmed.strip_prefix("data:") {
                    data_lines.push(payload.trim_start().to_string());
                }
            }
            Err(err) => {
                tracing::debug!(%err, "error while reading server event stream");
                break;
            }
        }
    }
}

fn forward_server_event(data_lines: &[String], event_tx: &Sender<Event>) {
    if data_lines.is_empty() {
        return;
    }
    let payload = data_lines.join("\n");
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) else {
        return;
    };
    let event_type = value.get("type").and_then(|item| item.as_str());
    let session_id = value
        .get("sessionID")
        .and_then(|item| item.as_str())
        .or_else(|| value.get("sessionId").and_then(|item| item.as_str()));
    match event_type {
        Some("tui.exit") => {
            let Some(session_id) = session_id else {
                return;
            };
            let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                StateChange::SessionCloseRequested {
                    session_id: session_id.to_string(),
                },
            )));
        }
        Some("session.updated") => {
            let Some(session_id) = session_id else {
                return;
            };
            let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                StateChange::SessionUpdated(session_id.to_string()),
            )));
        }
        Some("permission.replied") => {
            let Some(session_id) = session_id else {
                return;
            };
            let request_id = value
                .get("requestID")
                .and_then(|item| item.as_str())
                .unwrap_or_default()
                .to_string();
            let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                StateChange::PermissionReplied {
                    session_id: session_id.to_string(),
                    request_id,
                },
            )));
        }
        Some("message.part.delta") => {
            let Some(session_id) = session_id else {
                return;
            };
            let Some(message_id) = value.get("messageID").and_then(|item| item.as_str()) else {
                return;
            };
            let Some(delta) = value.get("delta").and_then(|item| item.as_str()) else {
                return;
            };
            let field = value
                .get("field")
                .and_then(|item| item.as_str())
                .unwrap_or("text");
            let offset = value
                .get("offset")
                .and_then(|item| item.as_u64())
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                StateChange::PartDelta {
                    session_id: session_id.to_string(),
                    message_id: message_id.to_string(),
                    field: field.to_string(),
                    offset,
                    delta: delta.to_string(),
                },
            )));
        }
        Some("session.status") => {
            let Some(session_id) = session_id else {
                return;
            };
            let status_type = value
                .get("status")
                .and_then(|status| status.get("type"))
                .and_then(|item| item.as_str())
                .or_else(|| value.get("status").and_then(|item| item.as_str()));
            match status_type {
                Some("busy") => {
                    let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                        StateChange::SessionStatusBusy(session_id.to_string()),
                    )));
                }
                Some("idle") => {
                    let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                        StateChange::SessionStatusIdle(session_id.to_string()),
                    )));
                }
                Some("retry") => {
                    let attempt = value
                        .get("status")
                        .and_then(|status| status.get("attempt"))
                        .and_then(|item| item.as_u64())
                        .and_then(|v| u32::try_from(v).ok())
                        .unwrap_or(0);
                    let message = value
                        .get("status")
                        .and_then(|status| status.get("message"))
                        .and_then(|item| item.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let next = value
                        .get("status")
                        .and_then(|status| status.get("next"))
                        .and_then(|item| item.as_i64())
                        .unwrap_or_default();
                    let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                        StateChange::SessionStatusRetrying {
                            session_id: session_id.to_string(),
                            attempt,
                            message,
                            next,
                        },
                    )));
                }
                _ => {}
            }
        }
        Some("session.fallback") => {
            let Some(session_id) = session_id else {
                return;
            };
            let from = value
                .get("fromProvider")
                .and_then(|item| item.as_str())
                .unwrap_or("provider");
            let from_model = value.get("fromModel").and_then(|item| item.as_str());
            let to = value
                .get("toProvider")
                .and_then(|item| item.as_str())
                .unwrap_or("fallback");
            let to_model = value.get("toModel").and_then(|item| item.as_str());
            let reason = value
                .get("reason")
                .and_then(|item| item.as_str())
                .unwrap_or("provider failure");
            let from_label = match from_model {
                Some(model) if !model.is_empty() => format!("{from}/{model}"),
                _ => from.to_string(),
            };
            let to_label = match to_model {
                Some(model) if !model.is_empty() => format!("{to}/{model}"),
                _ => to.to_string(),
            };
            let message =
                format!("Provider {from_label} failed ({reason}); continued on {to_label}");
            let _ = event_tx.send(Event::Custom(CustomEvent::StateChanged(
                StateChange::FallbackUsed {
                    session_id: session_id.to_string(),
                    message,
                },
            )));
        }
        _ => {}
    }
}

fn format_theme_option_label(theme_id: &str) -> String {
    if let Some((base, variant)) = split_theme_variant(theme_id) {
        return format!("{base} ({variant})");
    }
    theme_id.to_string()
}

fn split_theme_variant(theme_id: &str) -> Option<(&str, &str)> {
    let (base, variant) = theme_id
        .rsplit_once('@')
        .or_else(|| theme_id.rsplit_once(':'))?;
    if base.is_empty() || !matches!(variant, "dark" | "light") {
        return None;
    }
    Some((base, variant))
}

fn parse_model_ref_selection(
    model_ref: &str,
    available_models: &HashSet<String>,
    model_variants: &HashMap<String, Vec<String>>,
) -> (String, Option<String>) {
    let trimmed = model_ref.trim();
    if trimmed.is_empty() {
        return (String::new(), None);
    }
    if available_models.contains(trimmed) {
        return (trimmed.to_string(), None);
    }

    let Some((candidate_base, candidate_variant)) = trimmed.rsplit_once('/') else {
        return (trimmed.to_string(), None);
    };
    if candidate_variant.is_empty() || !available_models.contains(candidate_base) {
        return (trimmed.to_string(), None);
    }
    let Some(known_variants) = model_variants.get(candidate_base) else {
        return (trimmed.to_string(), None);
    };
    if !known_variants
        .iter()
        .any(|value| value == candidate_variant)
    {
        return (trimmed.to_string(), None);
    }
    (
        candidate_base.to_string(),
        Some(candidate_variant.to_string()),
    )
}

fn input_command_action(input: &str) -> Option<CommandAction> {
    let trimmed = input.trim();
    let mut parts = trimmed.split_whitespace();
    let token = parts.next()?;
    if !token.starts_with('/') || parts.next().is_some() {
        return None;
    }
    let registry = CommandRegistry::new();
    let command = registry.get(&token.to_ascii_lowercase())?;
    match command.action {
        CommandAction::CheckForUpdates => Some(CommandAction::CheckForUpdates),
        _ => None,
    }
}

fn selected_agent(context: &Arc<AppContext>) -> Option<String> {
    let agent = context.current_agent.read().clone();
    if agent.trim().is_empty() {
        return None;
    }
    Some(agent)
}

fn default_export_filename(title: &str, session_id: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.trim().chars() {
        let normalized = if ch.is_ascii_alphanumeric() {
            ch.to_ascii_lowercase()
        } else if ch.is_ascii_whitespace() || ch == '-' || ch == '_' {
            '-'
        } else {
            continue;
        };
        if normalized == '-' {
            if prev_dash || slug.is_empty() {
                continue;
            }
            prev_dash = true;
            slug.push('-');
        } else {
            prev_dash = false;
            slug.push(normalized);
        }
    }
    if slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        let short_id = session_id.chars().take(8).collect::<String>();
        slug = format!("session-{}", short_id);
    }
    format!("{slug}.md")
}

/// Resolve the workspace's checked-out git branch for the footer label
/// (FEAT-068). Returns `None` outside a repository or when HEAD is detached,
/// so the caller can omit the `:<branch>` suffix.
fn detect_git_branch(directory: &str) -> Option<String> {
    if directory.trim().is_empty() {
        return None;
    }
    opencode_util::git::get_current_branch(Path::new(directory))
        .map(|branch| branch.trim().to_string())
        .filter(|branch| !branch.is_empty())
}

fn export_path_display(path: &Path) -> String {
    match std::env::current_dir() {
        Ok(current_dir) => export_path_display_from(path, &current_dir),
        Err(_) => path.display().to_string(),
    }
}

fn export_path_display_from(path: &Path, base: &Path) -> String {
    if let Ok(relative) = path.strip_prefix(base) {
        if !relative.as_os_str().is_empty() {
            return relative.display().to_string();
        }
    }
    path.display().to_string()
}

fn map_api_permission_request(
    request: &ApiPermissionRequestInfo,
) -> crate::components::PermissionRequest {
    let resource = request
        .patterns
        .first()
        .cloned()
        .or_else(|| {
            request
                .input
                .get("path")
                .and_then(|value| value.as_str())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| request.message.clone());

    crate::components::PermissionRequest {
        id: request.id.clone(),
        permission_type: map_permission_type(&request.permission),
        resource,
        tool_name: request.tool.clone(),
    }
}

fn map_permission_type(permission: &str) -> crate::components::PermissionType {
    match permission {
        "read" | "todoread" => crate::components::PermissionType::ReadFile,
        "write" | "todowrite" => crate::components::PermissionType::WriteFile,
        "edit" => crate::components::PermissionType::Edit,
        "bash" => crate::components::PermissionType::Bash,
        "glob" => crate::components::PermissionType::Glob,
        "grep" => crate::components::PermissionType::Grep,
        "list" => crate::components::PermissionType::List,
        "task" => crate::components::PermissionType::Task,
        "webfetch" => crate::components::PermissionType::WebFetch,
        "websearch" => crate::components::PermissionType::WebSearch,
        "codesearch" => crate::components::PermissionType::CodeSearch,
        "external_directory" => crate::components::PermissionType::ExternalDirectory,
        _ => crate::components::PermissionType::ExecuteCommand,
    }
}

/// Full user/assistant text for Message Actions -> Copy. Assistant messages
/// join their text parts, falling back to the rendered `content`.
fn message_text(message: &Message) -> String {
    if message.role == MessageRole::User {
        return message.content.clone();
    }
    let joined = message
        .parts
        .iter()
        .filter_map(|part| match part {
            ContextMessagePart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");
    if joined.trim().is_empty() {
        message.content.clone()
    } else {
        joined
    }
}

/// Items shown in the Message Actions menu. ORT intentionally omits vanilla's
/// "Jump to" and "Revert" (the owner uses Fork/Copy, not jump or revert);
/// timeline/keyboard jump still exist. Copy is available on every selectable
/// message; Fork is offered only for user prompts, never for assistant
/// responses, thinking blocks, or tool calls. Queued user prompts expose only
/// cancel so the prompt can be removed without interrupting the active run.
fn message_action_items(is_user: bool, has_text: bool, queued: bool) -> Vec<MessageActionItem> {
    if queued && is_user {
        return vec![MessageActionItem {
            action: MessageAction::CancelQueuedPrompt,
            label: "Cancel queued prompt",
            description: "remove this waiting prompt; active run continues",
            enabled: true,
        }];
    }
    let mut items = vec![MessageActionItem {
        action: MessageAction::Copy,
        label: "Copy",
        description: "message text to clipboard",
        enabled: has_text,
    }];
    if is_user {
        items.push(MessageActionItem {
            action: MessageAction::Fork,
            label: "Fork",
            description: "create a new session",
            enabled: true,
        });
    }
    items
}

fn timeline_entries_from_messages(msgs: &[Message]) -> Vec<TimelineEntry> {
    msgs.iter()
        .filter(|m| m.role == MessageRole::User)
        .map(|m| {
            let preview = m
                .content
                .chars()
                .take(60)
                .collect::<String>()
                .replace('\n', " ");
            TimelineEntry {
                message_id: m.id.clone(),
                role: "user".to_string(),
                preview,
                timestamp: m.created_at.format("%H:%M:%S").to_string(),
            }
        })
        .collect()
}

fn bootstrap_call_allowed(elapsed: Duration) -> bool {
    elapsed < BOOTSTRAP_REFRESH_BUDGET
}

fn aux_refresh_due(elapsed: Duration, in_flight: bool) -> bool {
    elapsed >= Duration::from_secs(5) && !in_flight
}

fn fetch_initial_session_snapshot(
    client: &ApiClient,
    session_id: &str,
) -> Result<InitialSessionSnapshot, String> {
    let started = Instant::now();
    let session = client
        .get_session(session_id)
        .map_err(|error| error.to_string())?;
    let get_session = started.elapsed();

    let started = Instant::now();
    let (paged, full_messages, full_bytes) = match client.get_message_page_with_size(
        session_id,
        TRANSCRIPT_PAGE_LIMIT,
        None,
        None,
        None,
    ) {
        Ok((page, bytes)) => (Some(page), None, bytes),
        Err(_) => {
            // Compatibility fallback for an older server without the paged
            // endpoint: this still works, but loads full history off the draw
            // path instead of blocking startup.
            let (messages, bytes) = client
                .get_messages_with_size(session_id)
                .map_err(|error| error.to_string())?;
            (None, Some(messages), bytes)
        }
    };
    let get_messages = started.elapsed();

    let permissions = client
        .list_session_permissions(session_id)
        .unwrap_or_default();
    let question = client
        .list_questions(session_id)
        .ok()
        .and_then(|mut questions| questions.drain(..).next());
    Ok(InitialSessionSnapshot {
        session,
        paged,
        full_messages,
        full_bytes,
        get_session,
        get_messages,
        permissions,
        question,
    })
}

/// Create the initial `--session` view only when the server sync succeeds.
///
/// A session id that no longer exists must surface the fetch error instead of
/// silently opening an empty session, so the view is opened only after a
/// successful sync.
#[cfg(test)]
fn open_initial_session(
    sync_result: anyhow::Result<()>,
    open_view: impl FnOnce(),
) -> anyhow::Result<()> {
    sync_result?;
    open_view();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_or_descendant_matches_active_parent_and_rejects_siblings() {
        let parent = |id: &str| -> Option<String> {
            match id {
                "child" => Some("parent".to_string()),
                "grandchild" => Some("child".to_string()),
                "sibling" => Some("other".to_string()),
                _ => None,
            }
        };
        assert!(is_session_or_descendant("parent", "parent", parent));
        assert!(is_session_or_descendant("child", "parent", parent));
        assert!(is_session_or_descendant("grandchild", "parent", parent));
        assert!(!is_session_or_descendant("sibling", "parent", parent));
        assert!(!is_session_or_descendant("parent", "child", parent));
    }

    #[test]
    fn permission_replied_event_forwards_an_immediate_reconcile_signal() {
        let (tx, rx) = std::sync::mpsc::channel();
        forward_server_event(
            &[r#"{"type":"permission.replied","requestID":"perm_1","sessionID":"ses_a","reply":"once"}"#.to_string()],
            &tx,
        );
        match rx.try_recv() {
            Ok(Event::Custom(CustomEvent::StateChanged(StateChange::PermissionReplied {
                session_id,
                request_id,
            }))) => {
                assert_eq!(session_id, "ses_a");
                assert_eq!(request_id, "perm_1");
            }
            other => panic!("unexpected event: {:?}", other),
        }
    }

    #[test]
    fn tui_exit_event_forwards_session_close_requested() {
        let (tx, rx) = std::sync::mpsc::channel();
        forward_server_event(
            &[r#"{"type":"tui.exit","sessionID":"ses_close"}"#.to_string()],
            &tx,
        );
        match rx.try_recv() {
            Ok(Event::Custom(CustomEvent::StateChanged(StateChange::SessionCloseRequested {
                session_id,
            }))) => assert_eq!(session_id, "ses_close"),
            other => panic!("unexpected event: {:?}", other),
        }
    }

    #[test]
    fn tui_exit_event_without_session_id_is_ignored() {
        let (tx, rx) = std::sync::mpsc::channel();
        forward_server_event(&[r#"{"type":"tui.exit"}"#.to_string()], &tx);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn session_close_only_matches_the_active_session() {
        assert!(session_close_matches_active(Some("ses_a"), "ses_a"));
        assert!(!session_close_matches_active(Some("ses_a"), "ses_b"));
        assert!(!session_close_matches_active(None, "ses_a"));
    }

    #[test]
    fn message_actions_offer_copy_everywhere_and_fork_only_for_user_prompts() {
        let user = message_action_items(true, true, false);
        let actions: Vec<MessageAction> = user.iter().map(|item| item.action).collect();
        assert_eq!(actions, vec![MessageAction::Copy, MessageAction::Fork]);
        assert!(
            !actions.contains(&MessageAction::JumpTo),
            "Jump to must not be shown in Message Actions"
        );
        assert!(user[1].enabled, "Fork is enabled for a user message");

        let user_without_text = message_action_items(true, false, false);
        assert!(!user_without_text[0].enabled, "Copy disabled without text");
        assert!(
            user_without_text[1].enabled,
            "Fork remains enabled for a user message"
        );

        let assistant = message_action_items(false, true, false);
        let assistant_actions: Vec<MessageAction> =
            assistant.iter().map(|item| item.action).collect();
        assert_eq!(
            assistant_actions,
            vec![MessageAction::Copy],
            "Fork must not be shown for assistant responses, thinking, or tool calls"
        );
        assert!(
            assistant[0].enabled,
            "Copy remains available on an assistant message"
        );
    }

    #[test]
    fn queued_user_message_offers_cancel_without_interrupting_actions() {
        let queued = message_action_items(true, true, true);
        let actions: Vec<MessageAction> = queued.iter().map(|item| item.action).collect();
        assert_eq!(actions, vec![MessageAction::CancelQueuedPrompt]);
        assert!(queued[0].enabled);
    }

    #[test]
    fn input_command_action_only_matches_bare_update_commands() {
        assert!(matches!(
            input_command_action("/update"),
            Some(CommandAction::CheckForUpdates)
        ));
        assert!(matches!(
            input_command_action("  /UPDATE  "),
            Some(CommandAction::CheckForUpdates)
        ));
        assert!(matches!(
            input_command_action("/upgrade"),
            Some(CommandAction::CheckForUpdates)
        ));
        assert!(input_command_action("/update now").is_none());
        assert!(input_command_action("update").is_none());
        assert!(input_command_action("/help").is_none());
        assert!(input_command_action("please /update").is_none());
    }

    #[test]
    fn session_model_from_messages_uses_the_newest_recorded_model() {
        let user = message_with_role("msg_user", MessageRole::User, "hello");
        let mut first = assistant_message(Vec::new());
        first.model = Some("ollama/inkling-2-mini:latest".to_string());
        let tool_output = message_with_role("msg_tool", MessageRole::Assistant, "tool output");
        let mut second = assistant_message(Vec::new());
        second.model = Some("opencode-go/iceman-contributor-free".to_string());

        assert_eq!(
            session_model_from_messages(&[user, first, tool_output, second]).as_deref(),
            Some("opencode-go/iceman-contributor-free")
        );
    }

    #[test]
    fn session_model_from_messages_ignores_turns_without_a_model() {
        let user = message_with_role("msg_user", MessageRole::User, "hello");
        assert_eq!(session_model_from_messages(&[]), None);
        assert_eq!(session_model_from_messages(&[user]), None);
    }

    #[test]
    fn first_child_is_the_lowest_id() {
        let children = vec!["c".to_string(), "a".to_string(), "b".to_string()];
        assert_eq!(select_first_child(&children).as_deref(), Some("a"));
        assert_eq!(select_first_child(&[]), None);
    }

    #[test]
    fn first_sibling_skips_the_current_session() {
        let siblings = vec!["b".to_string(), "a".to_string(), "c".to_string()];
        assert_eq!(select_first_sibling(&siblings, "a").as_deref(), Some("b"));
        assert_eq!(select_first_sibling(&siblings, "b").as_deref(), Some("a"));
        assert_eq!(select_first_sibling(&["a".to_string()], "a"), None);
    }

    #[test]
    fn cycle_sibling_matches_reference_direction_order() {
        let siblings = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        // "next" (direction = 1) moves toward the lower index, wrapping.
        assert_eq!(cycle_sibling(&siblings, "b", 1).as_deref(), Some("a"));
        assert_eq!(cycle_sibling(&siblings, "a", 1).as_deref(), Some("c"));
        // "previous" (direction = -1) moves toward the higher index.
        assert_eq!(cycle_sibling(&siblings, "b", -1).as_deref(), Some("c"));
        assert_eq!(cycle_sibling(&siblings, "c", -1).as_deref(), Some("a"));
    }

    #[test]
    fn cycle_sibling_is_a_noop_without_siblings() {
        let only = vec!["a".to_string()];
        assert_eq!(cycle_sibling(&only, "a", 1), None);
        assert_eq!(cycle_sibling(&[], "a", 1), None);
    }

    #[test]
    fn initial_session_sync_failure_does_not_open_view() {
        let mut opened = false;
        let result =
            open_initial_session(Err(anyhow::anyhow!("Failed to get session: 404")), || {
                opened = true;
            });
        assert!(result.is_err());
        assert!(!opened);
    }

    #[test]
    fn initial_session_sync_success_opens_view() {
        let mut opened = false;
        open_initial_session(Ok(()), || opened = true).expect("sync success should open the view");
        assert!(opened);
    }

    #[test]
    fn stream_sync_is_deferred_inside_the_coalescing_window() {
        let now = Instant::now();
        assert!(
            !can_start_stream_sync(now, now),
            "two updates in the same instant must coalesce into one refetch"
        );
        assert!(
            !can_start_stream_sync(
                now,
                now + STREAM_SYNC_MIN_INTERVAL - Duration::from_millis(1)
            ),
            "an update just inside the window must be deferred"
        );
    }

    #[test]
    fn submit_gate_blocks_until_server_ready_and_continue_resolved() {
        assert_eq!(
            submit_gate(&ServerReadiness::Connecting, true),
            Some(SubmitGate::ServerConnecting)
        );
        assert_eq!(
            submit_gate(&ServerReadiness::Ready, false),
            Some(SubmitGate::SessionResolving)
        );
        assert_eq!(submit_gate(&ServerReadiness::Ready, true), None);
        assert_eq!(
            submit_gate(&ServerReadiness::Failed("exit 7".to_string()), true),
            Some(SubmitGate::ServerFailed)
        );
    }

    #[test]
    fn restoring_pending_input_never_drops_typed_text() {
        assert_eq!(merge_restored_input("", "first prompt"), "first prompt");
        assert_eq!(
            merge_restored_input("  \n ", "first prompt"),
            "first prompt"
        );
        assert_eq!(
            merge_restored_input("first prompt", "first prompt"),
            "first prompt"
        );
        assert_eq!(
            merge_restored_input("new typing", "first prompt"),
            "first prompt\nnew typing"
        );
    }

    #[test]
    fn periodic_aux_refresh_requires_interval_and_no_inflight_worker() {
        assert!(!aux_refresh_due(Duration::from_secs(4), false));
        assert!(aux_refresh_due(Duration::from_secs(5), false));
        assert!(!aux_refresh_due(Duration::from_secs(5), true));
    }

    #[test]
    fn bootstrap_prefetch_stops_when_the_safety_budget_is_reached() {
        assert!(bootstrap_call_allowed(Duration::ZERO));
        assert!(bootstrap_call_allowed(
            BOOTSTRAP_REFRESH_BUDGET - Duration::from_millis(1)
        ));
        assert!(!bootstrap_call_allowed(BOOTSTRAP_REFRESH_BUDGET));
        assert!(!bootstrap_call_allowed(
            BOOTSTRAP_REFRESH_BUDGET + Duration::from_secs(1)
        ));
    }

    #[test]
    fn stream_sync_runs_once_the_coalescing_window_elapses() {
        let now = Instant::now();
        assert!(
            can_start_stream_sync(now, now + STREAM_SYNC_MIN_INTERVAL),
            "a refetch may run as soon as the window elapses"
        );
        assert!(
            can_start_stream_sync(now, now + STREAM_SYNC_MIN_INTERVAL + Duration::from_secs(5)),
            "a quiet stream must still refresh on the next tick"
        );
    }

    #[test]
    fn interrupt_is_not_gated_by_cached_local_status() {
        // BUG-057: a confirmed Esc must always reach the server even when the
        // cached local status says idle, so a stale/desynced cache cannot drop
        // the interrupt while the server is still running the turn.
        assert!(interrupt_ignores_cached_status(&SessionStatus::Idle));
        assert!(interrupt_ignores_cached_status(&SessionStatus::Running));
    }

    #[test]
    fn session_interrupt_only_owns_escape_on_transcript_routes() {
        // Esc is the interrupt key, but on Settings/Help it must fall through so
        // those screens can navigate back. Otherwise Esc is silently swallowed
        // and the user cannot leave Settings without quitting.
        assert!(route_handles_session_interrupt(&Route::Home));
        assert!(route_handles_session_interrupt(&Route::Session {
            session_id: "ses_test".to_string(),
        }));
        assert!(!route_handles_session_interrupt(&Route::Settings));
        assert!(!route_handles_session_interrupt(&Route::Help));
    }

    #[test]
    fn abort_response_missing_field_latches_confirmation() {
        assert_eq!(
            interpret_abort_response(&serde_json::json!({ "aborted": true })),
            InterruptOutcome::Latch
        );
        assert_eq!(
            interpret_abort_response(&serde_json::json!({})),
            InterruptOutcome::Latch
        );
    }

    #[test]
    fn abort_response_explicit_false_reports_nothing_to_interrupt() {
        assert_eq!(
            interpret_abort_response(&serde_json::json!({ "aborted": false })),
            InterruptOutcome::NothingToInterrupt
        );
    }

    #[test]
    fn clean_selection_text_removes_reported_leading_chrome() {
        assert_eq!(
            clean_selection_text("  │▸ I have enough to write the spec."),
            "I have enough to write the spec."
        );
    }

    #[test]
    fn clean_selection_text_removes_padding_only_message_prefix() {
        assert_eq!(clean_selection_text("  I have enough"), "I have enough");
    }

    #[test]
    fn clean_selection_text_preserves_non_layout_indentation() {
        assert_eq!(clean_selection_text("    let x = 1;"), "    let x = 1;");
    }

    #[test]
    fn map_api_message_preserves_token_usage_for_header_readout() {
        let raw: crate::api::MessageInfo = serde_json::from_value(serde_json::json!({
            "id": "m1",
            "session_id": "s1",
            "role": "assistant",
            "created_at": 1_700_000_000_000i64,
            "completed_at": 1_700_000_005_000i64,
            "model": "provider/model",
            "cost": 0.12,
            "tokens": {
                "input": 900,
                "output": 300,
                "reasoning": 0,
                "cache_read": 0,
                "cache_write": 0
            },
            "parts": [{
                "id": "p1",
                "type": "text",
                "text": "done",
                "file": null,
                "tool_call": null,
                "tool_result": null,
                "synthetic": null,
                "ignored": null
            }]
        }))
        .expect("MessageInfo should deserialize");

        let mapped = map_api_message(&raw);

        assert_eq!(mapped.tokens.input, 900);
        assert_eq!(mapped.tokens.output, 300);
        assert_eq!(mapped.cost, 0.12);
        assert!(mapped.completed_at.is_some());
    }

    fn assistant_message(parts: Vec<ContextMessagePart>) -> Message {
        Message {
            id: "msg_1".to_string(),
            role: MessageRole::Assistant,
            content: String::new(),
            created_at: Utc
                .timestamp_millis_opt(1_700_000_000_000)
                .single()
                .unwrap(),
            agent: Some("build".to_string()),
            model: Some("openai/gpt-5".to_string()),
            mode: None,
            finish: None,
            error: None,
            completed_at: Utc.timestamp_millis_opt(1_700_000_001_500).single(),
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts,
        }
    }

    fn message_with_role(id: &str, role: MessageRole, content: &str) -> Message {
        Message {
            id: id.to_string(),
            role,
            content: content.to_string(),
            created_at: Utc
                .timestamp_millis_opt(1_700_000_000_000)
                .single()
                .unwrap(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        }
    }

    #[test]
    fn message_text_uses_user_content_and_joins_assistant_parts() {
        let user = message_with_role("u", MessageRole::User, "user prompt");
        assert_eq!(message_text(&user), "user prompt");

        let assistant = assistant_message(vec![
            ContextMessagePart::Text {
                text: "first ".to_string(),
            },
            ContextMessagePart::Reasoning {
                text: "ignore".to_string(),
            },
            ContextMessagePart::Text {
                text: "second".to_string(),
            },
        ]);
        assert_eq!(message_text(&assistant), "first second");
    }

    #[test]
    fn timeline_entries_include_only_user_prompts() {
        let user = message_with_role("msg_user", MessageRole::User, "hello there");
        let assistant = message_with_role("msg_assistant", MessageRole::Assistant, "hi");
        let system = message_with_role("msg_system", MessageRole::System, "system note");

        let entries = timeline_entries_from_messages(&[user, assistant, system]);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message_id, "msg_user");
        assert_eq!(entries[0].role, "user");
        assert_eq!(entries[0].preview, "hello there");
        assert!(!entries[0].timestamp.is_empty());
    }

    #[test]
    fn timeline_entries_empty_when_no_user_prompts() {
        let assistant = message_with_role("msg_a", MessageRole::Assistant, "hi");
        let system = message_with_role("msg_s", MessageRole::System, "note");

        assert!(timeline_entries_from_messages(&[]).is_empty());
        assert!(timeline_entries_from_messages(&[assistant, system]).is_empty());
    }

    /// Guards against adopting vanilla opencode's 100-message window: every user
    /// prompt in a history larger than 100 messages must still produce an entry.
    #[test]
    fn timeline_entries_include_every_user_prompt_in_large_history() {
        let mut messages = Vec::new();
        for i in 0..40 {
            messages.push(message_with_role(
                &format!("msg_user_{i}"),
                MessageRole::User,
                &format!("prompt-{i}"),
            ));
            for j in 0..3 {
                messages.push(message_with_role(
                    &format!("msg_assistant_{i}_{j}"),
                    MessageRole::Assistant,
                    "reply",
                ));
            }
        }
        assert!(messages.len() > 100);

        let entries = timeline_entries_from_messages(&messages);

        assert_eq!(entries.len(), 40);
        for (i, entry) in entries.iter().enumerate() {
            assert_eq!(entry.message_id, format!("msg_user_{i}"));
            assert_eq!(entry.preview, format!("prompt-{i}"));
        }
    }

    /// A user turn is a timeline entry even when it has no text content; the
    /// timeline must not inherit vanilla's "skip messages without a loaded text
    /// part" behavior.
    #[test]
    fn timeline_entries_do_not_require_text_content() {
        let empty = message_with_role("msg_empty", MessageRole::User, "");
        let entries = timeline_entries_from_messages(&[empty]);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message_id, "msg_empty");
        assert!(entries[0].preview.is_empty());
    }

    #[test]
    fn transcript_hides_reasoning_and_tool_details_by_default() {
        let message = assistant_message(vec![
            ContextMessagePart::Text {
                text: "answer".to_string(),
            },
            ContextMessagePart::Reasoning {
                text: "private reasoning".to_string(),
            },
            ContextMessagePart::ToolCall {
                id: "tool_1".to_string(),
                name: "read".to_string(),
                arguments: "{\"file\":\"src/main.rs\"}".to_string(),
            },
            ContextMessagePart::ToolResult {
                id: "tool_1".to_string(),
                result: "file contents".to_string(),
                is_error: false,
            },
        ]);

        let transcript = format_transcript_message(&message, TranscriptOptions::default());
        assert!(transcript.contains("## Assistant"));
        assert!(transcript.contains("answer"));
        assert!(transcript.contains("**Tool: read**"));
        assert!(!transcript.contains("private reasoning"));
        assert!(!transcript.contains("**Input:**"));
        assert!(!transcript.contains("**Output:**"));
    }

    #[test]
    fn transcript_includes_optional_sections_when_enabled() {
        let message = assistant_message(vec![
            ContextMessagePart::Reasoning {
                text: "private reasoning".to_string(),
            },
            ContextMessagePart::ToolCall {
                id: "tool_1".to_string(),
                name: "read".to_string(),
                arguments: "{\"file\":\"src/main.rs\"}".to_string(),
            },
            ContextMessagePart::ToolResult {
                id: "tool_1".to_string(),
                result: "file contents".to_string(),
                is_error: false,
            },
        ]);

        let transcript = format_transcript_message(
            &message,
            TranscriptOptions {
                include_thinking: true,
                include_tool_details: true,
                include_assistant_metadata: true,
            },
        );

        assert!(transcript.contains("## Assistant (Build · openai/gpt-5 · 1.5s)"));
        assert!(transcript.contains("_Thinking:_"));
        assert!(transcript.contains("private reasoning"));
        assert!(transcript.contains("**Input:**"));
        assert!(transcript.contains("**Output:**"));
    }

    #[test]
    fn transcript_warns_when_tool_calls_have_no_results() {
        let message = assistant_message(vec![
            ContextMessagePart::ToolCall {
                id: "tool_1".to_string(),
                name: "ls".to_string(),
                arguments: "{}".to_string(),
            },
            ContextMessagePart::ToolCall {
                id: "tool_2".to_string(),
                name: "grep".to_string(),
                arguments: "{}".to_string(),
            },
        ]);

        let warning =
            transcript_incompleteness_warning(&[message], &SessionStatus::Idle).expect("warning");
        assert!(warning.contains("2 tool call(s) have no recorded result"));
        assert!(warning.contains("ls"));
        assert!(warning.contains("grep"));
    }

    #[test]
    fn transcript_warning_absent_when_tool_calls_are_resolved_across_messages() {
        let call = assistant_message(vec![ContextMessagePart::ToolCall {
            id: "tool_1".to_string(),
            name: "ls".to_string(),
            arguments: "{}".to_string(),
        }]);
        let result = assistant_message(vec![ContextMessagePart::ToolResult {
            id: "tool_1".to_string(),
            result: "ok".to_string(),
            is_error: false,
        }]);

        assert!(transcript_incompleteness_warning(&[call, result], &SessionStatus::Idle).is_none());
    }

    #[test]
    fn transcript_warns_while_session_is_running() {
        let message = assistant_message(vec![ContextMessagePart::Text {
            text: "answer".to_string(),
        }]);

        let warning = transcript_incompleteness_warning(&[message], &SessionStatus::Running)
            .expect("warning");
        assert!(warning.contains("still in progress"));
        assert!(!warning.contains("no recorded result"));
    }

    #[test]
    fn transcript_flags_only_unresolved_tool_calls() {
        let message = assistant_message(vec![
            ContextMessagePart::ToolCall {
                id: "tool_1".to_string(),
                name: "ls".to_string(),
                arguments: "{}".to_string(),
            },
            ContextMessagePart::ToolResult {
                id: "tool_1".to_string(),
                result: "ok".to_string(),
                is_error: false,
            },
            ContextMessagePart::ToolCall {
                id: "tool_2".to_string(),
                name: "grep".to_string(),
                arguments: "{}".to_string(),
            },
        ]);

        let warning =
            transcript_incompleteness_warning(&[message], &SessionStatus::Idle).expect("warning");
        assert!(warning.contains("1 tool call(s) have no recorded result (grep)"));
        assert!(!warning.contains("(ls"));
    }

    #[test]
    fn permission_requests_prefer_explicit_pattern_for_resource() {
        let request = ApiPermissionRequestInfo {
            id: "perm_1".to_string(),
            session_id: "ses_1".to_string(),
            permission: "read".to_string(),
            patterns: vec!["src/main.rs".to_string()],
            tool: "read".to_string(),
            input: serde_json::json!({"path": "ignored.rs"}),
            message: "Read src/main.rs".to_string(),
        };

        let mapped = map_api_permission_request(&request);
        assert_eq!(mapped.resource, "src/main.rs");
        assert_eq!(
            mapped.permission_type,
            crate::components::PermissionType::ReadFile
        );
    }

    #[test]
    fn export_path_display_prefers_relative_path_inside_base() {
        let base = Path::new("/workspace/project");
        let path = Path::new("/workspace/project/exports/session.md");

        assert_eq!(export_path_display_from(path, base), "exports/session.md");
    }

    #[test]
    fn export_path_display_keeps_absolute_path_outside_base() {
        let base = Path::new("/workspace/project");
        let path = Path::new("/tmp/session.md");

        assert_eq!(export_path_display_from(path, base), "/tmp/session.md");
    }

    #[test]
    fn permission_requests_fall_back_to_metadata_path() {
        let request = ApiPermissionRequestInfo {
            id: "perm_2".to_string(),
            session_id: "ses_1".to_string(),
            permission: "glob".to_string(),
            patterns: Vec::new(),
            tool: "glob".to_string(),
            input: serde_json::json!({"path": "/tmp/workspace"}),
            message: "Glob search".to_string(),
        };

        let mapped = map_api_permission_request(&request);
        assert_eq!(mapped.resource, "/tmp/workspace");
        assert_eq!(
            mapped.permission_type,
            crate::components::PermissionType::Glob
        );
    }

    #[test]
    fn transcript_copy_emits_raw_code_and_skips_chrome() {
        let mut copy_rows = HashMap::new();
        copy_rows.insert(0, CopyRow::CodeChrome);
        copy_rows.insert(1, CopyRow::CodeChrome);
        copy_rows.insert(2, CopyRow::CodeStart("  first \\".to_string()));
        copy_rows.insert(3, CopyRow::CodeContinuation);
        copy_rows.insert(4, CopyRow::CodeStart("    second".to_string()));
        copy_rows.insert(5, CopyRow::CodeChrome);
        copy_rows.insert(6, CopyRow::CodeChrome);

        let mut lines = HashMap::new();
        lines.insert(0, String::new());
        lines.insert(1, "  ╭ bash ────".to_string());
        lines.insert(2, "  │ first".to_string());
        lines.insert(3, "continuation".to_string());
        lines.insert(4, "  │     second".to_string());
        lines.insert(5, "  ╰───".to_string());
        lines.insert(6, String::new());

        let mut selection = ContentSelection::new(0, 0);
        selection.update_cursor(6, 80);

        let text = compose_transcript_selection(&selection, &lines, &copy_rows);
        assert_eq!(text, "  first \\\n    second");
    }

    #[test]
    fn transcript_copy_starting_in_wrapped_continuation_includes_source_line() {
        let mut copy_rows = HashMap::new();
        copy_rows.insert(2, CopyRow::CodeStart("one long source line".to_string()));
        copy_rows.insert(3, CopyRow::CodeContinuation);
        copy_rows.insert(4, CopyRow::CodeContinuation);

        let mut lines = HashMap::new();
        lines.insert(2, "  │ one long".to_string());
        lines.insert(3, "source line".to_string());
        lines.insert(4, "tail".to_string());

        let mut selection = ContentSelection::new(3, 0);
        selection.update_cursor(4, 10);

        let text = compose_transcript_selection(&selection, &lines, &copy_rows);
        assert_eq!(text, "one long source line");
    }

    #[test]
    fn transcript_copy_keeps_column_clipping_for_prose() {
        let mut lines = HashMap::new();
        lines.insert(0, "hello world".to_string());
        let copy_rows = HashMap::new();

        let mut selection = ContentSelection::new(0, 0);
        selection.update_cursor(0, 4);

        let text = compose_transcript_selection(&selection, &lines, &copy_rows);
        assert_eq!(text, "hello");
    }

    #[test]
    fn transcript_selection_highlight_stays_pinned_to_content_when_scrolled() {
        let area = ratatui::layout::Rect {
            x: 0,
            y: 2,
            width: 40,
            height: 10,
        };

        let mut screen_selection = Selection::new();
        screen_selection.start(7, 0);
        screen_selection.update(7, 4);
        screen_selection.finalize();

        let mut content_selection = ContentSelection::new(5, 0);
        content_selection.update_cursor(5, 4);

        // At scroll offset 0, content line 5 is on screen row 7.
        assert!(screen_cell_is_selected(
            0,
            7,
            Some(area),
            0,
            Some(&content_selection),
            &screen_selection,
        ));
        assert!(!screen_cell_is_selected(
            0,
            6,
            Some(area),
            0,
            Some(&content_selection),
            &screen_selection,
        ));

        // After scrolling down three lines, the same selected content is on
        // row 4 and the old screen row must no longer be highlighted.
        assert!(screen_cell_is_selected(
            0,
            4,
            Some(area),
            3,
            Some(&content_selection),
            &screen_selection,
        ));
        assert!(!screen_cell_is_selected(
            0,
            7,
            Some(area),
            3,
            Some(&content_selection),
            &screen_selection,
        ));
    }

    fn question_step(text: &str) -> ApiQuestionPromptInfo {
        ApiQuestionPromptInfo {
            question: text.to_string(),
            header: None,
            options: Vec::new(),
            multiple: false,
            custom: false,
        }
    }

    fn two_question_flow() -> PendingQuestionFlow {
        PendingQuestionFlow {
            id: "question-1".to_string(),
            session_id: "session-1".to_string(),
            from_subagent: false,
            steps: vec![question_step("First?"), question_step("Second?")],
            answers: vec![vec!["a".to_string()], vec!["b".to_string()]],
            current_index: 0,
            reviewing: false,
            submitting: false,
        }
    }

    #[test]
    fn editing_an_earlier_answer_replaces_it_at_its_index() {
        let mut flow = two_question_flow();
        flow.store_answer(0, vec!["changed".to_string()]);
        assert_eq!(
            flow.answers,
            vec![vec!["changed".to_string()], vec!["b".to_string()]]
        );
    }

    #[test]
    fn question_navigation_reaches_every_step_and_the_review() {
        assert_eq!(clamped_question_index(0, 1, 2), 1);
        assert_eq!(clamped_question_index(1, 1, 2), 2);
        assert_eq!(clamped_question_index(2, 1, 2), 2);
        assert_eq!(clamped_question_index(1, -1, 2), 0);
        assert_eq!(clamped_question_index(0, -1, 2), 0);
    }

    #[test]
    fn question_navigation_is_a_noop_for_single_question() {
        assert_eq!(clamped_question_index(0, 1, 1), 0);
        assert_eq!(clamped_question_index(0, -1, 1), 0);
    }
}
