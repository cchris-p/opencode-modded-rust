use ratatui::prelude::Stylize;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Padding, Paragraph},
    Frame,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::context::{AppContext, SessionStatus};
use crate::file_index::FileIndex;
use crate::theme::Theme;

use super::spinner::{KnightRiderSpinner, SpinnerMode, TaskKind};

const MAX_HISTORY_ENTRIES: usize = 50;
const DRAFT_RETENTION_MIN_CHARS: usize = 20;
const MAX_STASH_ENTRIES: usize = 50;
const MAX_FRECENCY_ENTRIES: usize = 1000;
const PROMPT_MIN_INPUT_LINES: u16 = 1;
const PROMPT_MAX_INPUT_LINES: u16 = 6;
const SHELL_PLACEHOLDER: &str = "Run a command... \"ls -la\"";
/// How long an unconfirmed `Esc` stays armed, waiting for the second press.
///
/// A user interrupts in two steps: press `Esc`, observe that the model is still
/// thinking, then press again. That reaction gap plus any UI latency under a
/// heavy reasoning stream can exceed a short window, which made the second press
/// silently re-arm instead of confirming (BUG-057). Ten seconds is long enough
/// for a deliberate second press and still short enough to avoid an accidental
/// interrupt from a stray later `Esc`.
pub(crate) const INTERRUPT_CONFIRM_WINDOW_SECS: u64 = 10;
const FILE_INDEX_MAX_DEPTH: usize = 8;
const FILE_SUGGESTION_LIMIT: usize = 20;
const PROMPT_BLOCK_PAD_LEFT: u16 = 1;
const PROMPT_BLOCK_PAD_RIGHT: u16 = 1;
const PROMPT_BLOCK_PAD_TOP: u16 = 1;
const PROMPT_BLOCK_PAD_BOTTOM: u16 = 1;
const PROMPT_LINE_H_INSET: u16 = 1;
const PROMPT_TAB_WIDTH: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMode {
    Normal,
    Shell,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PromptStashEntry {
    pub input: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
struct FrecencyEntry {
    frequency: u64,
    last_used: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
struct HistoryEntry {
    input: String,
    #[serde(default)]
    parts: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
}

impl HistoryEntry {
    fn from_draft(input: String, pasted: &[PastedSegment], mode: PromptMode) -> Self {
        let parts = pasted
            .iter()
            .filter(|segment| {
                segment.start < segment.end
                    && segment.end <= input.len()
                    && input.is_char_boundary(segment.start)
                    && input.is_char_boundary(segment.end)
            })
            .map(|segment| {
                serde_json::json!({
                    "type": "text",
                    "text": segment.text,
                    "source": {
                        "text": {
                            "start": segment.start,
                            "end": segment.end,
                            "value": input[segment.start..segment.end],
                        }
                    }
                })
            })
            .collect();
        Self {
            input,
            parts,
            mode: Some(mode.as_str().to_string()),
        }
    }
}

impl PromptMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Shell => "shell",
        }
    }

    fn from_history(value: Option<&str>) -> Self {
        match value {
            Some("shell") => Self::Shell,
            _ => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
struct LegacyHistoryStore {
    entries: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
struct FrecencyStore {
    entries: HashMap<String, FrecencyEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
struct StashStore {
    entries: Vec<PromptStashEntry>,
}

#[derive(Debug, Clone)]
struct PastedSegment {
    start: usize,
    end: usize,
    text: String,
}

/// Interrupt confirmation state machine.
///
/// `Esc` must be pressed twice within [`INTERRUPT_CONFIRM_WINDOW_SECS`] to
/// interrupt a running turn. Once a press is confirmed the machine latches into
/// [`InterruptState::Pending`] and stays there until the session leaves its
/// running status (see `Prompt::set_spinner_active`) or a new run starts, so the
/// status hint never flips back to "esc interrupt" while an abort is still in
/// flight. Keeping the timing logic in a small, clock-injected struct makes the
/// transitions unit-testable without an [`AppContext`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum InterruptState {
    #[default]
    Idle,
    Armed {
        since: Instant,
    },
    Pending,
}

#[derive(Debug, Clone, Copy, Default)]
struct InterruptConfirmation {
    state: InterruptState,
}

impl InterruptConfirmation {
    fn is_armed_at(&self, now: Instant) -> bool {
        matches!(
            self.state,
            InterruptState::Armed { since }
                if now.saturating_duration_since(since)
                    < Duration::from_secs(INTERRUPT_CONFIRM_WINDOW_SECS)
        )
    }

    fn is_pending(&self) -> bool {
        matches!(self.state, InterruptState::Pending)
    }

    /// Register one `Esc` press. Returns `true` when the interrupt should be
    /// issued. The first press arms, the second confirms, and any press while
    /// `Pending` re-issues the abort (BUG-057): if the first abort raced a
    /// queued/starting turn or has not landed yet, repeated presses must keep
    /// trying instead of being silently ignored.
    fn press_at(&mut self, now: Instant) -> bool {
        match self.state {
            InterruptState::Pending => true,
            InterruptState::Armed { since }
                if now.saturating_duration_since(since)
                    < Duration::from_secs(INTERRUPT_CONFIRM_WINDOW_SECS) =>
            {
                self.state = InterruptState::Pending;
                true
            }
            _ => {
                self.state = InterruptState::Armed { since: now };
                false
            }
        }
    }

    /// Expire an armed, unconfirmed press once the window has elapsed. A pending
    /// confirmation does not expire on its own; it is cleared by a status change.
    fn maybe_expire_at(&mut self, now: Instant) -> bool {
        if matches!(
            self.state,
            InterruptState::Armed { since }
                if now.saturating_duration_since(since)
                    >= Duration::from_secs(INTERRUPT_CONFIRM_WINDOW_SECS)
        ) {
            self.state = InterruptState::Idle;
            return true;
        }
        false
    }

    fn reset(&mut self) -> bool {
        let changed = !matches!(self.state, InterruptState::Idle);
        self.state = InterruptState::Idle;
        changed
    }
}

pub struct Prompt {
    context: Arc<AppContext>,
    input: String,
    cursor_position: usize,
    focused: bool,
    placeholder: String,
    history: Vec<HistoryEntry>,
    history_index: Option<usize>,
    history_draft: Option<String>,
    history_draft_mode: Option<PromptMode>,
    frecency: HashMap<String, FrecencyEntry>,
    stash: Vec<PromptStashEntry>,
    suggestions: Vec<String>,
    suggestion_index: Option<usize>,
    autocomplete_hidden: bool,
    known_commands: Vec<String>,
    known_agents: Vec<String>,
    known_skills: Vec<String>,
    history_path: PathBuf,
    frecency_path: PathBuf,
    stash_path: PathBuf,
    file_index: FileIndex,
    pasted: Vec<PastedSegment>,
    spinner: KnightRiderSpinner,
    mode: PromptMode,
    interrupt: InterruptConfirmation,
    last_input_width: AtomicU16,
}

impl Prompt {
    pub fn new(context: Arc<AppContext>) -> Self {
        let base_state_dir = prompt_state_dir();
        let state_dir = base_state_dir.join("tui");
        let _ = std::fs::create_dir_all(&base_state_dir);
        let _ = std::fs::create_dir_all(&state_dir);
        let history_path = base_state_dir.join("prompt-history.jsonl");
        let legacy_history_path = state_dir.join("prompt-history.json");
        let frecency_path = state_dir.join("prompt-frecency.json");
        let stash_path = state_dir.join("prompt-stash.json");

        let history = load_history(&history_path, &legacy_history_path);
        let frecency = load_frecency(&frecency_path);
        let stash = load_stash(&stash_path);

        let spinner_color = {
            let theme = context.theme.read();
            let agent = context.current_agent.read();
            prompt_agent_color(&theme, agent.as_str())
        };

        let mut spinner = KnightRiderSpinner::with_color(spinner_color);
        spinner.set_mode(spinner_mode_from_env());

        let mut prompt = Self {
            context,
            input: String::new(),
            cursor_position: 0,
            focused: true,
            placeholder: "Ask anything...".to_string(),
            history,
            history_index: None,
            history_draft: None,
            history_draft_mode: None,
            frecency,
            stash,
            suggestions: Vec::new(),
            suggestion_index: None,
            autocomplete_hidden: false,
            known_commands: vec![
                "/help".to_string(),
                "/model".to_string(),
                "/agent".to_string(),
                "/status".to_string(),
                "/session".to_string(),
                "/sessions".to_string(),
                "/mcp".to_string(),
                "/mcps".to_string(),
                "/skill".to_string(),
                "/export".to_string(),
                "/stash".to_string(),
                "/new".to_string(),
                "/clear".to_string(),
                "/share".to_string(),
                "/unshare".to_string(),
                "/rename".to_string(),
                "/fork".to_string(),
                "/actions".to_string(),
                "/compact".to_string(),
                "/timeline".to_string(),
                "/copy".to_string(),
                "/themes".to_string(),
                "/timestamps".to_string(),
                "/tips.toggle".to_string(),
                "/tips".to_string(),
                "/thinking".to_string(),
                "/density".to_string(),
                "/highlight".to_string(),
                "/sidebar".to_string(),
                "/command".to_string(),
                "/connect".to_string(),
                "/editor".to_string(),
                "/exit".to_string(),
                "/detach".to_string(),
                "/quit".to_string(),
            ],
            known_agents: vec![
                "build".to_string(),
                "plan".to_string(),
                "explore".to_string(),
                "compaction".to_string(),
                "title".to_string(),
            ],
            known_skills: Vec::new(),
            history_path,
            frecency_path,
            stash_path,
            file_index: FileIndex::default(),
            pasted: Vec::new(),
            spinner,
            mode: PromptMode::Normal,
            interrupt: InterruptConfirmation::default(),
            last_input_width: AtomicU16::new(u16::MAX),
        };
        prompt.recompute_suggestions();
        prompt
    }

    pub fn with_placeholder(mut self, placeholder: &str) -> Self {
        self.placeholder = placeholder.to_string();
        self
    }

    pub fn set_agent_suggestions(&mut self, agents: Vec<String>) {
        if agents.is_empty() {
            return;
        }
        self.known_agents = dedup_sort(agents);
        self.recompute_suggestions();
    }

    pub fn set_skill_suggestions(&mut self, skills: Vec<String>) {
        self.known_skills = dedup_sort(skills);
        self.recompute_suggestions();
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let theme = self.context.theme.read();
        let agent = self.context.current_agent.read();
        let animations_enabled = *self.context.animations_enabled.read();

        let highlight_color = prompt_agent_color(&theme, agent.as_str());
        let active_color = if matches!(self.mode, PromptMode::Shell) {
            theme.primary
        } else {
            highlight_color
        };
        let placeholder = if matches!(self.mode, PromptMode::Shell) {
            SHELL_PLACEHOLDER
        } else {
            self.placeholder.as_str()
        };

        let max_content_lines = area
            .height
            .saturating_sub(3)
            .saturating_sub(PROMPT_BLOCK_PAD_TOP)
            .saturating_sub(PROMPT_BLOCK_PAD_BOTTOM)
            .max(PROMPT_MIN_INPUT_LINES);
        let input_width = prompt_input_width(area.width);
        self.last_input_width.store(input_width, Ordering::Relaxed);
        let wrapped_input = wrap_prompt_input(&self.input, input_width);
        let cursor_visual_position = wrapped_input.cursor_visual_position(
            self.input.len(),
            self.cursor_position.min(self.input.len()),
            input_width,
        );
        let needed_lines = wrapped_input
            .lines
            .len()
            .max(cursor_visual_position.row.saturating_add(1));
        let content_lines = u16::try_from(needed_lines)
            .unwrap_or(u16::MAX)
            .max(PROMPT_MIN_INPUT_LINES)
            .min(max_content_lines);
        let input_scroll = cursor_visual_position
            .row
            .saturating_sub(usize::from(content_lines.saturating_sub(1)));
        let input_lines = content_lines
            .saturating_add(PROMPT_BLOCK_PAD_TOP)
            .saturating_add(PROMPT_BLOCK_PAD_BOTTOM);
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(input_lines),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(area);

        let border_set = ratatui::symbols::border::Set {
            top_left: " ",
            top_right: " ",
            bottom_left: " ",
            bottom_right: " ",
            vertical_left: "┃",
            vertical_right: " ",
            horizontal_top: " ",
            horizontal_bottom: " ",
        };

        let paragraph = if self.input.is_empty() {
            Paragraph::new(Line::from(Span::styled(
                placeholder,
                Style::default().fg(theme.text_muted),
            )))
            .block(
                Block::default()
                    .borders(Borders::LEFT)
                    .border_set(border_set)
                    .border_style(Style::default().fg(active_color))
                    .padding(Padding::new(
                        PROMPT_BLOCK_PAD_LEFT,
                        PROMPT_BLOCK_PAD_RIGHT,
                        PROMPT_BLOCK_PAD_TOP,
                        PROMPT_BLOCK_PAD_BOTTOM,
                    ))
                    .style(Style::default().bg(theme.background_element)),
            )
            .style(Style::default().fg(if self.focused {
                theme.text
            } else {
                theme.text_muted
            }))
        } else {
            let styles = self.style_ranges(&theme);
            let mut display_lines: Vec<Line> = wrapped_input
                .lines
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    let (start, end) = wrapped_input
                        .line_ranges
                        .get(index)
                        .copied()
                        .unwrap_or((0, 0));
                    build_styled_line(line, start, end, &styles)
                })
                .collect();
            while display_lines.len() < needed_lines {
                display_lines.push(Line::from(""));
            }
            Paragraph::new(display_lines)
                .block(
                    Block::default()
                        .borders(Borders::LEFT)
                        .border_set(border_set)
                        .border_style(Style::default().fg(active_color))
                        .padding(Padding::new(
                            PROMPT_BLOCK_PAD_LEFT,
                            PROMPT_BLOCK_PAD_RIGHT,
                            PROMPT_BLOCK_PAD_TOP,
                            PROMPT_BLOCK_PAD_BOTTOM,
                        ))
                        .style(Style::default().bg(theme.background_element)),
                )
                .scroll((u16::try_from(input_scroll).unwrap_or(u16::MAX), 0))
                .style(Style::default().fg(if self.focused {
                    theme.text
                } else {
                    theme.text_muted
                }))
        };

        frame.render_widget(paragraph, chunks[0]);
        if self.focused {
            let cursor_col = cursor_visual_position.col;
            let visible_row = cursor_visual_position.row.saturating_sub(input_scroll);
            let cursor_row = u16::try_from(visible_row).unwrap_or(u16::MAX);
            let content_x = chunks[0]
                .x
                .saturating_add(1)
                .saturating_add(PROMPT_BLOCK_PAD_LEFT);
            let content_y = chunks[0].y.saturating_add(PROMPT_BLOCK_PAD_TOP);
            frame.set_cursor(
                content_x.saturating_add(cursor_col),
                content_y.saturating_add(cursor_row.min(content_lines.saturating_sub(1))),
            );
        }

        let mut info_parts = vec![Span::styled(
            if matches!(self.mode, PromptMode::Shell) {
                "shell"
            } else {
                agent.as_str()
            },
            Style::default().fg(active_color).bold(),
        )];
        if !matches!(self.mode, PromptMode::Shell) {
            if let Some(variant) = self.context.current_model_variant() {
                info_parts.push(Span::styled(" · ", Style::default().fg(theme.text_muted)));
                info_parts.push(Span::styled(variant, Style::default().fg(theme.text_muted)));
            }
        }

        render_prompt_continuation_row(frame, chunks[1], active_color, theme.background_element);
        let info_row = row_content_area(chunks[1], PROMPT_LINE_H_INSET);
        let info_line = Line::from(info_parts);
        let info_paragraph =
            Paragraph::new(info_line).style(Style::default().bg(theme.background_element));
        frame.render_widget(info_paragraph, info_row);

        let spinner_row = inset_horizontal(chunks[2], PROMPT_LINE_H_INSET);
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme.background)),
            spinner_row,
        );
        let spinner_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(9), Constraint::Min(0)])
            .split(spinner_row);

        self.spinner.render(
            frame,
            spinner_chunks[0],
            animations_enabled,
            theme.background,
        );

        let status_area = inset_horizontal(chunks[3], PROMPT_LINE_H_INSET);
        let status_line = Paragraph::new(self.render_status_line(&theme, status_area.width))
            .style(Style::default().bg(theme.background));
        frame.render_widget(status_line, status_area);

        self.render_autocomplete(frame, area, &theme);
    }

    pub fn tick_spinner(&mut self, delta_ms: u64) -> bool {
        let spinner_changed = self.spinner.advance(delta_ms);
        let interrupt_changed = self.maybe_reset_interrupt_confirmation();
        spinner_changed || interrupt_changed
    }

    pub fn set_spinner_active(&mut self, active: bool) {
        self.spinner.set_active(active);
        if !active {
            self.reset_interrupt_confirmation();
        }
    }

    pub fn spinner_active(&self) -> bool {
        self.spinner.is_active()
    }

    pub fn set_spinner_task_kind(&mut self, task_kind: TaskKind) {
        self.spinner.set_task_kind(task_kind);
    }

    pub fn spinner_task_kind(&self) -> TaskKind {
        self.spinner.task_kind()
    }

    /// Current activity frame, shared with transcript loading indicators so all
    /// visible spinners advance in step.
    pub fn activity_frame(&self) -> usize {
        self.spinner.frame_index()
    }

    pub fn set_spinner_color(&mut self, color: Color) {
        self.spinner.set_color(color);
    }

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        use crossterm::event::{KeyCode, KeyModifiers};

        match key.code {
            KeyCode::Char(c) => {
                if key.modifiers.contains(KeyModifiers::ALT) {
                    match c {
                        'b' | 'B' => {
                            self.cursor_position =
                                prev_word_boundary(&self.input, self.cursor_position);
                            return false;
                        }
                        'f' | 'F' => {
                            self.cursor_position =
                                next_word_boundary(&self.input, self.cursor_position);
                            return false;
                        }
                        _ => {}
                    }
                }
                if c == '!'
                    && key.modifiers.is_empty()
                    && matches!(self.mode, PromptMode::Normal)
                    && self.cursor_position == 0
                    && self.input.is_empty()
                {
                    self.mode = PromptMode::Shell;
                    return false;
                }
                self.shift_pasted_segments(self.cursor_position, 0, c.len_utf8());
                self.input.insert(self.cursor_position, c);
                self.cursor_position += c.len_utf8();
                self.reset_history_cursor();
                self.recompute_suggestions();
            }
            KeyCode::Backspace => {
                if matches!(self.mode, PromptMode::Shell) && self.cursor_position == 0 {
                    self.mode = PromptMode::Normal;
                    return false;
                }
                if let Some(prev) = prev_char_boundary(&self.input, self.cursor_position) {
                    let (start, end) = self.expand_pasted_delete_span(prev, self.cursor_position);
                    self.shift_pasted_segments(start, end - start, 0);
                    self.input.replace_range(start..end, "");
                    self.cursor_position = start;
                    self.reset_history_cursor();
                    self.recompute_suggestions();
                }
            }
            KeyCode::Delete => {
                if let Some(next) = next_char_boundary(&self.input, self.cursor_position) {
                    let (start, end) = self.expand_pasted_delete_span(self.cursor_position, next);
                    self.shift_pasted_segments(start, end - start, 0);
                    self.input.replace_range(start..end, "");
                    self.cursor_position = start;
                    self.reset_history_cursor();
                    self.recompute_suggestions();
                }
            }
            KeyCode::Left => {
                if key.modifiers.contains(KeyModifiers::ALT) {
                    self.cursor_position = prev_word_boundary(&self.input, self.cursor_position);
                } else if let Some(prev) = prev_char_boundary(&self.input, self.cursor_position) {
                    self.cursor_position = prev;
                }
            }
            KeyCode::Right => {
                if key.modifiers.contains(KeyModifiers::ALT) {
                    self.cursor_position = next_word_boundary(&self.input, self.cursor_position);
                } else if let Some(next) = next_char_boundary(&self.input, self.cursor_position) {
                    self.cursor_position = next;
                }
            }
            KeyCode::Home => {
                self.cursor_position = 0;
            }
            KeyCode::End => {
                self.cursor_position = self.input.len();
            }
            KeyCode::Tab => {
                if self.autocomplete_visible() {
                    if !self.autocomplete_accept_directory() {
                        self.autocomplete_accept();
                    }
                } else if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.apply_autocomplete_previous();
                } else {
                    self.apply_autocomplete_next();
                }
            }
            KeyCode::BackTab => {
                if self.autocomplete_visible() {
                    self.autocomplete_move(-1);
                } else {
                    self.apply_autocomplete_previous();
                }
            }
            KeyCode::Enter => {
                if self.autocomplete_visible() {
                    self.autocomplete_accept();
                } else if !self.input.is_empty() {
                    return true;
                }
            }
            KeyCode::Esc => {
                if self.autocomplete_visible() {
                    self.autocomplete_dismiss();
                } else if matches!(self.mode, PromptMode::Shell) {
                    self.mode = PromptMode::Normal;
                }
            }
            KeyCode::Up => {
                if self.autocomplete_visible() {
                    self.autocomplete_move(-1);
                } else if self.cursor_position == 0 {
                    self.history_previous();
                } else {
                    self.move_cursor_vertical(true);
                }
            }
            KeyCode::Down => {
                if self.autocomplete_visible() {
                    self.autocomplete_move(1);
                } else if self.cursor_position >= self.input.len() {
                    self.history_next();
                } else {
                    self.move_cursor_vertical(false);
                }
            }
            _ => {}
        }

        false
    }

    pub fn history_previous_entry(&mut self) {
        self.history_previous();
    }

    pub fn history_next_entry(&mut self) {
        self.history_next();
    }

    pub fn autocomplete_next(&mut self) {
        self.apply_autocomplete_next();
    }

    pub fn autocomplete_previous(&mut self) {
        self.apply_autocomplete_previous();
    }

    /// Whether the `@` mention popup should be shown for the token at the cursor.
    ///
    /// The slash (`/`) menu is a separate popup, so this only drives `@`
    /// mentions. It requires focus and a Home/Session route so the settings
    /// screen never inherits a stray popup.
    pub fn autocomplete_visible(&self) -> bool {
        if !self.focused || self.autocomplete_hidden {
            return false;
        }
        if !matches!(
            self.context.current_route(),
            crate::router::Route::Home | crate::router::Route::Session { .. }
        ) {
            return false;
        }
        let Some((_, _, token)) = self.current_token() else {
            return false;
        };
        token.starts_with('@') && !self.suggestions.is_empty()
    }

    /// Move the highlighted candidate without rewriting the prompt text.
    /// `direction` < 0 moves up, >= 0 moves down; both wrap.
    pub fn autocomplete_move(&mut self, direction: i32) {
        if !self.autocomplete_visible() {
            return;
        }
        let len = self.suggestions.len();
        if len == 0 {
            return;
        }
        let current = self.suggestion_index.unwrap_or(0).min(len - 1);
        let next = if direction < 0 {
            if current == 0 {
                len - 1
            } else {
                current - 1
            }
        } else {
            (current + 1) % len
        };
        self.suggestion_index = Some(next);
    }

    /// Accept the highlighted candidate, replacing the token and adding a
    /// trailing space. Returns whether a popup was showing.
    pub fn autocomplete_accept(&mut self) -> bool {
        if !self.autocomplete_visible() {
            return false;
        }
        self.apply_selected_suggestion();
        true
    }

    /// Hide the popup without touching the draft. Typing later re-opens it.
    pub fn autocomplete_dismiss(&mut self) {
        if self.focused {
            self.autocomplete_hidden = true;
        }
    }

    /// `Tab` on a directory candidate descends into it (`@dir/`) instead of
    /// selecting it, matching vanilla. Returns whether the tab was consumed.
    fn autocomplete_accept_directory(&mut self) -> bool {
        let Some(suggestion) = self.selected_suggestion().map(ToString::to_string) else {
            return false;
        };
        let Some(path) = suggestion.strip_prefix('@') else {
            return false;
        };
        if path.contains('#') {
            return false;
        }
        let root = self.autocomplete_root();
        if !root.join(path).is_dir() {
            return false;
        }
        let Some((start, end, _)) = self.current_token() else {
            return false;
        };
        let replacement = format!("@{}/", path.trim_end_matches('/'));
        self.shift_pasted_segments(start, end - start, replacement.len());
        self.input.replace_range(start..end, &replacement);
        self.cursor_position = start + replacement.len();
        self.recompute_suggestions();
        true
    }

    fn autocomplete_root(&self) -> PathBuf {
        let directory = self.context.directory.read().clone();
        if directory.trim().is_empty() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        } else {
            PathBuf::from(directory)
        }
    }

    /// Draw the `@` autocomplete popup directly above the prompt, falling back
    /// below it when there is no room above.
    fn render_autocomplete(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.autocomplete_visible() {
            return;
        }
        let screen = frame.size();
        let width = area.width.min(64).max(20).min(screen.width);
        if width < 8 || screen.height < 3 {
            return;
        }

        let visible_items = self.suggestions.len().min(10);
        if visible_items == 0 {
            return;
        }
        let height = (visible_items as u16).saturating_add(2);
        // Only render above the prompt. If there is no room (e.g. a full-screen
        // prompt in a small test terminal), skip rather than covering the input.
        if area.y < height.saturating_add(1) {
            return;
        }
        let x = area.x.min(screen.width.saturating_sub(width));
        let y = area.y.saturating_sub(height + 1);
        let popup_area = Rect::new(x, y, width, height);

        let selected = self
            .suggestion_index
            .unwrap_or(0)
            .min(self.suggestions.len().saturating_sub(1));
        let start = selected.saturating_sub(visible_items.saturating_sub(1));
        let end = (start + visible_items).min(self.suggestions.len());
        let items: Vec<ListItem> = self.suggestions[start..end]
            .iter()
            .map(|candidate| ListItem::new(candidate.clone()))
            .collect();

        let mut state = ListState::default();
        state.select(Some(selected - start));
        let list = List::new(items)
            .block(
                Block::default()
                    .title(Line::from(Span::styled(
                        "@",
                        Style::default().fg(theme.warning).bold(),
                    )))
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(theme.border)),
            )
            .style(Style::default().fg(theme.text))
            .highlight_style(
                Style::default()
                    .bg(theme.primary)
                    .fg(theme.selected_foreground(Some(theme.primary))),
            );
        frame.render_stateful_widget(list, popup_area, &mut state);
    }

    pub fn get_input(&self) -> &str {
        &self.input
    }

    pub fn cursor_position(&self) -> usize {
        self.cursor_position
    }

    /// Byte ranges in the buffer that render with a non-default style: pasted
    /// `[Pasted ~N lines]` placeholders and `@` file/agent references.
    fn style_ranges(&self, theme: &Theme) -> Vec<(usize, usize, Style)> {
        let mut ranges: Vec<(usize, usize, Style)> = Vec::new();

        let paste_style = Style::default()
            .fg(theme.selected_foreground(Some(theme.warning)))
            .bg(theme.warning)
            .bold();
        for segment in &self.pasted {
            if segment.start < segment.end
                && segment.end <= self.input.len()
                && self.input.is_char_boundary(segment.start)
                && self.input.is_char_boundary(segment.end)
            {
                ranges.push((segment.start, segment.end, paste_style));
            }
        }

        for (start, end) in reference_token_ranges(&self.input) {
            if self
                .pasted
                .iter()
                .any(|segment| start < segment.end && end > segment.start)
            {
                continue;
            }
            let name = &self.input[start + 1..end];
            let style = if self
                .known_agents
                .iter()
                .any(|agent| agent.eq_ignore_ascii_case(name))
            {
                Style::default().fg(theme.secondary).bold()
            } else {
                Style::default().fg(theme.warning).bold()
            };
            ranges.push((start, end, style));
        }

        ranges.sort_by_key(|(start, _, _)| *start);
        ranges
    }

    pub fn take_input(&mut self) -> String {
        let mode = self.mode;
        let input = std::mem::take(&mut self.input);
        let pasted = std::mem::take(&mut self.pasted);
        let expanded = Self::expand_pasted_segments(&input, &pasted);
        let trimmed = expanded.trim();
        if !trimmed.is_empty() {
            self.record_history(input, &pasted, mode);
            self.bump_frecency(trimmed);
            if let Some(first) = trimmed.split_whitespace().next() {
                if first.starts_with('/') || first.starts_with('@') {
                    self.bump_frecency(first);
                }
            }
            store_frecency(&self.frecency_path, &self.frecency);
        }
        self.cursor_position = 0;
        self.history_index = None;
        self.history_draft = None;
        self.history_draft_mode = None;
        self.suggestions.clear();
        self.suggestion_index = None;
        self.mode = PromptMode::Normal;
        self.reset_interrupt_confirmation();
        expanded
    }

    /// Clear the prompt using vanilla OpenCode's `clearPrompt` retention rule:
    /// retain a draft when it is at least 20 trimmed characters or contains
    /// pasted content, then clear the editor state.
    pub fn clear_with_retention(&mut self) {
        let trimmed_chars = self.input.trim().chars().count();
        if trimmed_chars >= DRAFT_RETENTION_MIN_CHARS || !self.pasted.is_empty() {
            let input = std::mem::take(&mut self.input);
            let pasted = std::mem::take(&mut self.pasted);
            let mode = self.mode;
            self.record_history(input, &pasted, mode);
        }
        self.clear();
    }

    pub fn clear(&mut self) {
        self.input.clear();
        self.pasted.clear();
        self.cursor_position = 0;
        self.history_index = None;
        self.history_draft = None;
        self.history_draft_mode = None;
        self.suggestions.clear();
        self.suggestion_index = None;
        self.mode = PromptMode::Normal;
        self.reset_interrupt_confirmation();
    }

    pub fn delete_to_line_start(&mut self) {
        let cursor = self.cursor_position.min(self.input.len());
        let start = self.input[..cursor]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        if start >= cursor {
            return;
        }
        let (start, end) = self.expand_pasted_delete_span(start, cursor);
        self.shift_pasted_segments(start, end - start, 0);
        self.input.replace_range(start..end, "");
        self.cursor_position = start;
        self.reset_history_cursor();
        self.recompute_suggestions();
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn set_input(&mut self, input: String) {
        self.input = normalize_prompt_text(&input);
        self.pasted.clear();
        self.cursor_position = self.input.len();
        self.history_index = None;
        self.history_draft = None;
        self.history_draft_mode = None;
        self.reset_interrupt_confirmation();
        self.recompute_suggestions();
    }

    pub fn mode(&self) -> PromptMode {
        self.mode
    }

    pub fn is_shell_mode(&self) -> bool {
        matches!(self.mode, PromptMode::Shell)
    }

    pub fn exit_shell_mode(&mut self) {
        self.mode = PromptMode::Normal;
    }

    pub fn register_interrupt_keypress(&mut self) -> bool {
        self.interrupt.press_at(Instant::now())
    }

    pub fn clear_interrupt_confirmation(&mut self) {
        self.reset_interrupt_confirmation();
    }

    /// True when an interrupt has been confirmed and its abort is still awaiting
    /// a session status change.
    pub fn interrupt_pending(&self) -> bool {
        self.interrupt.is_pending()
    }

    pub fn insert_text(&mut self, text: &str) {
        let normalized = normalize_prompt_text(text);
        if normalized.is_empty() {
            return;
        }
        self.shift_pasted_segments(self.cursor_position, 0, normalized.len());
        self.input.insert_str(self.cursor_position, &normalized);
        self.cursor_position = self.cursor_position.saturating_add(normalized.len());
        self.reset_history_cursor();
        self.recompute_suggestions();
    }

    /// Insert pasted text, collapsing large multi-line pastes into a
    /// `[Pasted ~N lines]` placeholder that expands back to the full text on
    /// submit. Mirrors vanilla OpenCode's paste summary.
    pub fn paste_text(&mut self, text: &str) {
        let normalized = normalize_prompt_text(text);
        if normalized.is_empty() {
            return;
        }

        let summarized = normalized.trim();
        let line_count = summarized.matches('\n').count() + 1;
        let summarize = self.context.paste_summary_enabled()
            && (line_count >= 3 || summarized.chars().count() > 150);

        if summarize {
            let placeholder = format!("[Pasted ~{line_count} lines]");
            let start = self.cursor_position;
            let end = start + placeholder.len();
            self.shift_pasted_segments(start, 0, placeholder.len());
            self.input.insert_str(start, &placeholder);
            self.cursor_position = end;
            self.pasted.push(PastedSegment {
                start,
                end,
                text: summarized.to_string(),
            });
        } else {
            self.shift_pasted_segments(self.cursor_position, 0, normalized.len());
            self.input.insert_str(self.cursor_position, &normalized);
            self.cursor_position = self.cursor_position.saturating_add(normalized.len());
        }

        self.reset_history_cursor();
        self.recompute_suggestions();
    }

    fn expanded_input(&self) -> String {
        Self::expand_pasted_segments(&self.input, &self.pasted)
    }

    fn expand_pasted_segments(input: &str, pasted: &[PastedSegment]) -> String {
        if pasted.is_empty() {
            return input.to_string();
        }
        let mut segments: Vec<&PastedSegment> = pasted
            .iter()
            .filter(|segment| {
                segment.start <= segment.end
                    && segment.end <= input.len()
                    && input.is_char_boundary(segment.start)
                    && input.is_char_boundary(segment.end)
            })
            .collect();
        segments.sort_by_key(|segment| segment.start);

        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        for segment in segments {
            if segment.start < cursor {
                continue;
            }
            out.push_str(&input[cursor..segment.start]);
            out.push_str(&segment.text);
            cursor = segment.end;
        }
        out.push_str(&input[cursor..]);
        out
    }

    /// Expand a deletion range to the full byte range of every `[Pasted ~N
    /// lines]` placeholder it touches. A single Backspace/Delete then removes
    /// the whole placeholder (and its hidden snippet) as one unit instead of
    /// leaving a partial `[Pasted ~...` token behind, matching vanilla's
    /// virtual-text extmark behavior.
    fn expand_pasted_delete_span(&self, start: usize, end: usize) -> (usize, usize) {
        let mut span_start = start;
        let mut span_end = end;
        for segment in &self.pasted {
            if start < segment.end && end > segment.start {
                span_start = span_start.min(segment.start);
                span_end = span_end.max(segment.end);
            }
        }
        (span_start, span_end)
    }

    /// Keep placeholder ranges in sync as the buffer is edited. An edit that
    /// starts at or before a placeholder shifts it; an edit after it leaves it
    /// alone; an edit overlapping it invalidates the placeholder (its content is
    /// dropped, matching vanilla deleting the extmark).
    fn shift_pasted_segments(&mut self, at: usize, removed: usize, inserted: usize) {
        if self.pasted.is_empty() {
            return;
        }
        let delta = inserted as isize - removed as isize;
        let removed_end = at.saturating_add(removed);
        self.pasted.retain_mut(|segment| {
            if removed_end <= segment.start {
                segment.start = (segment.start as isize + delta).max(0) as usize;
                segment.end = (segment.end as isize + delta).max(0) as usize;
            } else if at >= segment.end {
                // Edit happens entirely after the placeholder.
            } else {
                return false;
            }
            true
        });
    }

    pub fn desired_height(&self, width: u16) -> u16 {
        self.prompt_content_lines(width)
            .saturating_add(PROMPT_BLOCK_PAD_TOP)
            .saturating_add(PROMPT_BLOCK_PAD_BOTTOM)
            .saturating_add(3)
    }

    pub fn stash_current(&mut self) -> bool {
        if self.input.trim().is_empty() {
            return false;
        }

        self.stash.push(PromptStashEntry {
            input: self.expanded_input(),
            created_at: chrono::Utc::now().timestamp_millis(),
        });
        if self.stash.len() > MAX_STASH_ENTRIES {
            let overflow = self.stash.len().saturating_sub(MAX_STASH_ENTRIES);
            self.stash.drain(0..overflow);
        }
        store_stash(&self.stash_path, &self.stash);
        self.clear();
        true
    }

    pub fn stash_entries(&self) -> &[PromptStashEntry] {
        &self.stash
    }

    pub fn pop_stash(&mut self) -> Option<PromptStashEntry> {
        let entry = self.stash.pop();
        if entry.is_some() {
            store_stash(&self.stash_path, &self.stash);
        }
        entry
    }

    pub fn remove_stash(&mut self, index: usize) -> bool {
        if index >= self.stash.len() {
            return false;
        }
        self.stash.remove(index);
        store_stash(&self.stash_path, &self.stash);
        true
    }

    pub fn load_stash(&mut self, index: usize) -> bool {
        let Some(entry) = self.stash.get(index) else {
            return false;
        };
        self.set_input(entry.input.clone());
        true
    }

    fn apply_history_entry(&mut self, index: usize, cursor_at_end: bool) {
        let Some(entry) = self.history.get(index).cloned() else {
            return;
        };
        self.input = entry.input;
        self.pasted = Self::pasted_segments_from_parts(&self.input, &entry.parts);
        self.mode = PromptMode::from_history(entry.mode.as_deref());
        self.cursor_position = if cursor_at_end { self.input.len() } else { 0 };
        self.recompute_suggestions();
    }

    fn pasted_segments_from_parts(input: &str, parts: &[serde_json::Value]) -> Vec<PastedSegment> {
        let mut segments = parts
            .iter()
            .filter_map(|part| {
                if part.get("type").and_then(|value| value.as_str()) != Some("text") {
                    return None;
                }
                let text = part.get("text").and_then(|value| value.as_str())?;
                let source = part.get("source")?.get("text")?;
                let value = source.get("value").and_then(|v| v.as_str())?;
                let start = usize::try_from(source.get("start")?.as_u64()?).ok()?;
                let end = usize::try_from(source.get("end")?.as_u64()?).ok()?;
                if start > end
                    || end > input.len()
                    || !input.is_char_boundary(start)
                    || !input.is_char_boundary(end)
                    || &input[start..end] != value
                {
                    return None;
                }
                Some(PastedSegment {
                    start,
                    end,
                    text: text.to_string(),
                })
            })
            .collect::<Vec<_>>();
        segments.sort_by_key(|segment| segment.start);
        segments
    }

    fn history_previous(&mut self) {
        if self.history.is_empty() {
            return;
        }
        match self.history_index {
            Some(idx) => {
                if idx > 0 {
                    self.history_index = Some(idx - 1);
                }
            }
            None => {
                self.history_draft = Some(self.expanded_input());
                self.history_draft_mode = Some(self.mode);
                self.pasted.clear();
                self.history_index = Some(self.history.len() - 1);
            }
        }

        if let Some(idx) = self.history_index {
            self.apply_history_entry(idx, false);
        }
    }

    fn history_next(&mut self) {
        let Some(idx) = self.history_index else {
            return;
        };

        if idx + 1 < self.history.len() {
            let next = idx + 1;
            self.history_index = Some(next);
            self.apply_history_entry(next, true);
        } else {
            match self.history_draft.take() {
                Some(draft) if !draft.is_empty() => {
                    self.history_index = None;
                    self.input = draft;
                    self.cursor_position = self.input.len();
                    if let Some(mode) = self.history_draft_mode.take() {
                        self.mode = mode;
                    }
                }
                _ => {
                    self.history_index = Some(idx);
                }
            }
        }
        self.recompute_suggestions();
    }

    fn reset_history_cursor(&mut self) {
        self.history_index = None;
        self.history_draft = None;
        self.history_draft_mode = None;
    }

    fn move_cursor_vertical(&mut self, up: bool) {
        let cursor = self.cursor_position.min(self.input.len());
        let width = self.last_input_width.load(Ordering::Relaxed).max(1);
        let wrapped = wrap_prompt_input(&self.input, width);
        let position = wrapped.cursor_visual_position(self.input.len(), cursor, width);
        let row = position.row;
        let col = usize::from(position.col);

        if up {
            if row == 0 {
                self.cursor_position = 0;
                return;
            }
            self.cursor_position = offset_at_visual_position(&wrapped, row - 1, col).unwrap_or(0);
        } else {
            self.cursor_position =
                offset_at_visual_position(&wrapped, row + 1, col).unwrap_or(self.input.len());
        }
    }

    fn record_history(&mut self, input: String, pasted: &[PastedSegment], mode: PromptMode) {
        let entry = HistoryEntry::from_draft(input, pasted, mode);
        if self.history.last() == Some(&entry) {
            return;
        }
        self.history.push(entry);
        let trimmed = if self.history.len() > MAX_HISTORY_ENTRIES {
            let overflow = self.history.len().saturating_sub(MAX_HISTORY_ENTRIES);
            self.history.drain(0..overflow);
            true
        } else {
            false
        };
        if trimmed {
            store_history(&self.history_path, &self.history);
        } else if let Some(entry) = self.history.last() {
            if append_history_entry(&self.history_path, entry).is_err() {
                store_history(&self.history_path, &self.history);
            }
        }
    }

    fn bump_frecency(&mut self, key: &str) {
        let key = key.trim();
        if key.is_empty() {
            return;
        }
        let now = chrono::Utc::now().timestamp_millis();
        let entry = self.frecency.entry(key.to_string()).or_default();
        entry.frequency = entry.frequency.saturating_add(1);
        entry.last_used = now;

        if self.frecency.len() > MAX_FRECENCY_ENTRIES {
            let mut items = self.frecency.iter().collect::<Vec<_>>();
            items.sort_by(|(_, a), (_, b)| b.last_used.cmp(&a.last_used));
            let keep = items
                .into_iter()
                .take(MAX_FRECENCY_ENTRIES)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<HashMap<_, _>>();
            self.frecency = keep;
        }
    }

    fn frecency_score(&self, key: &str) -> f64 {
        let Some(entry) = self.frecency.get(key) else {
            return 0.0;
        };
        let now = chrono::Utc::now().timestamp_millis();
        let days_since = (now - entry.last_used).max(0) as f64 / 86_400_000.0;
        let weight = 1.0 / (1.0 + days_since);
        entry.frequency as f64 * weight
    }

    fn selected_suggestion(&self) -> Option<&str> {
        self.suggestion_index
            .and_then(|idx| self.suggestions.get(idx))
            .map(String::as_str)
    }

    fn refresh_file_index_if_needed(&mut self) {
        let root = self.autocomplete_root();
        self.file_index.refresh(&root, FILE_INDEX_MAX_DEPTH);
    }

    fn push_candidate(
        scored: &mut Vec<(String, i32)>,
        dedup: &mut HashMap<String, ()>,
        token: &str,
        token_lower: &str,
        item: String,
        pre_scored: Option<i32>,
    ) {
        if item.eq_ignore_ascii_case(token) {
            return;
        }
        if dedup.insert(item.to_lowercase(), ()).is_some() {
            return;
        }

        let score = pre_scored
            .or_else(|| crate::command::fuzzy_match(token, &item))
            .or_else(|| {
                if item.to_lowercase().starts_with(token_lower) {
                    Some(1)
                } else {
                    None
                }
            });
        if let Some(score) = score {
            scored.push((item, score));
        }
    }

    fn recompute_suggestions(&mut self) {
        // Any text/cursor change re-evaluates the popup, so an earlier `Esc`
        // dismissal only lasts until the next keystroke.
        self.autocomplete_hidden = false;
        let Some((_, _, token)) = self.current_token() else {
            self.suggestions.clear();
            self.suggestion_index = None;
            return;
        };

        if token.is_empty() {
            self.suggestions.clear();
            self.suggestion_index = None;
            return;
        }

        let token_lower = token.to_lowercase();
        let mut dedup = HashMap::<String, ()>::new();
        let mut scored: Vec<(String, i32)> = Vec::new();
        if token.starts_with('/') {
            // Typing the first characters of "session" should put the
            // "Switch Session" command (`/sessions`) first instead of letting a
            // same-scoring command win on length/alphabetical tie-breaks.
            let bare = token.trim_start_matches('/').to_ascii_lowercase();
            let session_prefix =
                !bare.is_empty() && ("session".starts_with(&bare) || "sessions".starts_with(&bare));
            for item in self.known_commands.iter().cloned() {
                let pre_scored = if session_prefix && item == "/sessions" {
                    Some(i32::MAX)
                } else {
                    None
                };
                Self::push_candidate(
                    &mut scored,
                    &mut dedup,
                    token.as_str(),
                    token_lower.as_str(),
                    item,
                    pre_scored,
                );
            }
            for item in self
                .known_skills
                .iter()
                .map(|skill| format!("/{}", skill.trim()))
            {
                Self::push_candidate(
                    &mut scored,
                    &mut dedup,
                    token.as_str(),
                    token_lower.as_str(),
                    item,
                    None,
                );
            }
        } else if token.starts_with('@') {
            // Agent completions
            for item in self
                .known_agents
                .iter()
                .map(|agent| format!("@{}", agent.trim()))
            {
                Self::push_candidate(
                    &mut scored,
                    &mut dedup,
                    token.as_str(),
                    token_lower.as_str(),
                    item,
                    None,
                );
            }
            // File path completions: strip @ prefix and optional #line range
            let after_at = &token[1..];
            let (file_part, _line_range) = extract_line_range(after_at);
            let range_suffix = after_at
                .strip_prefix(file_part)
                .filter(|suffix| suffix.starts_with('#'))
                .unwrap_or("");
            self.refresh_file_index_if_needed();
            let path_score_boost = if file_part.trim().is_empty() { 0 } else { 1024 };
            for (path, path_score) in self.file_index.search(file_part, FILE_SUGGESTION_LIMIT) {
                let candidate = format!("@{}{}", path, range_suffix);
                let path_score = i32::try_from(path_score).unwrap_or(i32::MAX);
                let score = path_score.saturating_add(path_score_boost);
                Self::push_candidate(
                    &mut scored,
                    &mut dedup,
                    token.as_str(),
                    token_lower.as_str(),
                    candidate,
                    Some(score),
                );
            }
        } else {
            for item in self.history.iter().rev().map(|entry| entry.input.clone()) {
                let history_score = legacy_subsequence_score(token.as_str(), item.as_str());
                Self::push_candidate(
                    &mut scored,
                    &mut dedup,
                    token.as_str(),
                    token_lower.as_str(),
                    item,
                    history_score,
                );
            }
        }

        scored.sort_by(|a, b| {
            let frecency_cmp = self
                .frecency_score(&b.0)
                .partial_cmp(&self.frecency_score(&a.0))
                .unwrap_or(std::cmp::Ordering::Equal);
            b.1.cmp(&a.1)
                .then(frecency_cmp)
                .then_with(|| a.0.len().cmp(&b.0.len()))
                .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
        });

        self.suggestions = scored.into_iter().map(|(item, _)| item).collect();
        self.suggestion_index = if self.suggestions.is_empty() {
            None
        } else {
            Some(0)
        };
    }

    fn apply_autocomplete_next(&mut self) {
        if self.suggestions.is_empty() {
            self.recompute_suggestions();
            if self.suggestions.is_empty() {
                return;
            }
        }

        self.suggestion_index = Some(self.suggestion_index.unwrap_or(0));
        self.apply_selected_suggestion();
    }

    fn apply_autocomplete_previous(&mut self) {
        if self.suggestions.is_empty() {
            self.recompute_suggestions();
            if self.suggestions.is_empty() {
                return;
            }
        }

        self.suggestion_index = Some(
            self.suggestion_index
                .map(|current| {
                    if current == 0 {
                        self.suggestions.len() - 1
                    } else {
                        current - 1
                    }
                })
                .unwrap_or(self.suggestions.len() - 1),
        );
        self.apply_selected_suggestion();
    }

    fn apply_selected_suggestion(&mut self) {
        let Some((start, end, _)) = self.current_token() else {
            return;
        };
        let Some(suggestion) = self.selected_suggestion().map(ToString::to_string) else {
            return;
        };

        self.shift_pasted_segments(start, end - start, suggestion.len());
        self.input.replace_range(start..end, &suggestion);
        self.cursor_position = start + suggestion.len();
        if suggestion.starts_with('/') || suggestion.starts_with('@') {
            // Vanilla appends a space unless the next character already is
            // whitespace, including at the end of the draft.
            let needs_space = self
                .input
                .as_bytes()
                .get(self.cursor_position)
                .copied()
                .is_none_or(|b| !b.is_ascii_whitespace());
            if needs_space {
                self.shift_pasted_segments(self.cursor_position, 0, 1);
                self.input.insert(self.cursor_position, ' ');
                self.cursor_position += 1;
            }
        }
        self.recompute_suggestions();
    }

    fn current_token(&self) -> Option<(usize, usize, String)> {
        if self.input.is_empty() || self.cursor_position > self.input.len() {
            return None;
        }

        let bytes = self.input.as_bytes();
        let mut start = self.cursor_position;
        while start > 0 && !bytes[start - 1].is_ascii_whitespace() {
            start -= 1;
        }

        let mut end = self.cursor_position;
        while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
            end += 1;
        }

        let token = self.input[start..self.cursor_position].to_string();
        Some((start, end, token))
    }

    fn prompt_content_lines(&self, width: u16) -> u16 {
        let input_width = prompt_input_width(width);
        let wrapped = wrap_prompt_input(&self.input, input_width);
        let cursor = wrapped.cursor_visual_position(
            self.input.len(),
            self.cursor_position.min(self.input.len()),
            input_width,
        );
        let needed = wrapped.lines.len().max(cursor.row.saturating_add(1));
        u16::try_from(needed)
            .unwrap_or(u16::MAX)
            .clamp(PROMPT_MIN_INPUT_LINES, PROMPT_MAX_INPUT_LINES)
    }

    fn render_status_line(&self, theme: &Theme, width: u16) -> Line<'static> {
        let queued = self.context.prompt_queued();
        match self.context.server_state() {
            crate::ServerReadiness::Connecting => {
                let mut spans = vec![Span::styled(
                    "connecting to server…",
                    Style::default().fg(theme.text_muted),
                )];
                if queued {
                    spans.push(Span::raw("  "));
                    spans.push(Span::styled(
                        "prompt queued",
                        Style::default().fg(theme.warning),
                    ));
                }
                return self.with_footer_id(Line::from(spans), theme, width);
            }
            crate::ServerReadiness::Failed(_) => {
                return self.with_footer_id(
                    Line::from(vec![Span::styled(
                        "server failed to start",
                        Style::default().fg(theme.error),
                    )]),
                    theme,
                    width,
                );
            }
            crate::ServerReadiness::Ready => {}
        }
        let resolving = self.context.session_resolving();
        if resolving || queued {
            let mut spans = Vec::new();
            if resolving {
                spans.push(Span::styled(
                    "resolving previous session",
                    Style::default().fg(theme.text_muted),
                ));
            }
            if queued {
                if !spans.is_empty() {
                    spans.push(Span::raw("  "));
                }
                spans.push(Span::styled(
                    "prompt queued",
                    Style::default().fg(theme.warning),
                ));
            }
            return self.with_footer_id(Line::from(spans), theme, width);
        }
        if let Some(status) = self.current_session_status() {
            return self.status_line_for_session(status, theme, width);
        }
        self.hint_line(theme, width)
    }

    /// Active session id shown in the prompt footer's bottom-right corner.
    ///
    /// The token/cost readout already appears in the session header and the
    /// sidebar `Context` section, so the footer uses this space for the id the
    /// user needs to resume this exact session.
    fn footer_id_text(&self) -> Option<String> {
        match self.context.current_route() {
            crate::router::Route::Session { session_id } => Some(session_id),
            _ => None,
        }
    }

    fn current_session_status(&self) -> Option<SessionStatus> {
        let session_id = match self.context.current_route() {
            crate::router::Route::Session { session_id } => session_id,
            _ => return None,
        };
        let session_ctx = self.context.session.read();
        Some(session_ctx.status(&session_id).clone())
    }

    fn status_line_for_session(
        &self,
        status: SessionStatus,
        theme: &Theme,
        width: u16,
    ) -> Line<'static> {
        if matches!(self.mode, PromptMode::Shell) {
            return Line::from(vec![
                Span::styled("esc", Style::default().fg(theme.text)),
                Span::styled(" exit shell mode", Style::default().fg(theme.text_muted)),
            ]);
        }
        let interrupt = self.context.keybind.read().print("session_interrupt");
        // A run parked on a question or permission prompt is waiting for the
        // user, not thinking. Never show the interrupt hint in that state.
        if !matches!(&status, SessionStatus::Idle) && self.context.awaiting_input() {
            return self.with_footer_id(
                Line::from(vec![Span::styled(
                    "waiting for your answer",
                    Style::default().fg(theme.text_muted),
                )]),
                theme,
                width,
            );
        }
        match status {
            SessionStatus::Retrying {
                message,
                attempt,
                next,
            } => {
                let now = chrono::Utc::now().timestamp_millis();
                let secs = ((next - now) / 1000).max(0);
                let truncated = truncate_for_status(&message, 72);
                Line::from(vec![
                    Span::styled(
                        format!("retrying in {}s (#{}) ", secs, attempt),
                        Style::default().fg(theme.warning),
                    ),
                    Span::styled(truncated, Style::default().fg(theme.text_muted)),
                    Span::raw("  "),
                    Span::styled(interrupt, Style::default().fg(theme.text)),
                    Span::styled(" interrupt", Style::default().fg(theme.text_muted)),
                ])
            }
            SessionStatus::Running => {
                let mut spans = vec![
                    Span::styled("thinking", Style::default().fg(theme.text_muted)),
                    Span::raw("  "),
                ];
                if self.interrupt_pending() {
                    spans.push(Span::styled(
                        "interrupting",
                        Style::default().fg(theme.warning),
                    ));
                } else if self.interrupt_confirmation_active() {
                    spans.push(Span::styled("press ", Style::default().fg(theme.warning)));
                    spans.push(Span::styled(interrupt, Style::default().fg(theme.warning)));
                    spans.push(Span::styled(
                        " again to interrupt",
                        Style::default().fg(theme.warning),
                    ));
                } else {
                    spans.push(Span::styled(interrupt, Style::default().fg(theme.text)));
                    spans.push(Span::styled(
                        " interrupt",
                        Style::default().fg(theme.text_muted),
                    ));
                }
                self.with_footer_id(Line::from(spans), theme, width)
            }
            SessionStatus::Idle => self.hint_line(theme, width),
        }
    }

    fn with_footer_id(&self, line: Line<'static>, theme: &Theme, width: u16) -> Line<'static> {
        let Some(right) = self.footer_id_text() else {
            return line;
        };
        let left_width: usize = line.spans.iter().map(|span| span.content.width()).sum();
        let right_width = right.width();
        let available = width as usize;
        if available <= left_width + right_width + 1 {
            return line;
        }
        let padding = available - left_width - right_width;
        let mut spans = line.spans;
        spans.push(Span::raw(" ".repeat(padding)));
        spans.push(Span::styled(right, Style::default().fg(theme.text_muted)));
        Line::from(spans)
    }

    pub fn interrupt_confirmation_active(&self) -> bool {
        self.interrupt.is_armed_at(Instant::now())
    }

    /// How long an unconfirmed interrupt stays armed, in milliseconds. Used to
    /// size the "press again to interrupt" toast so it lives as long as the
    /// confirmation window.
    pub fn interrupt_confirm_window_ms(&self) -> u64 {
        INTERRUPT_CONFIRM_WINDOW_SECS * 1000
    }

    fn maybe_reset_interrupt_confirmation(&mut self) -> bool {
        self.interrupt.maybe_expire_at(Instant::now())
    }

    fn reset_interrupt_confirmation(&mut self) -> bool {
        self.interrupt.reset()
    }

    fn hint_line(&self, theme: &Theme, width: u16) -> Line<'static> {
        let keybind = self.context.keybind.read();
        let variant_cycle = keybind.print("variant_cycle");
        let agent_cycle = keybind.print("agent_cycle");
        let command_list = keybind.print("command_list");
        drop(keybind);

        let mut spans = Vec::new();
        if let Some(notice) = self.context.update_notice() {
            spans.push(Span::styled(
                notice.hotkey,
                Style::default().fg(theme.warning),
            ));
            spans.push(Span::styled(
                format!(
                    " update {} ({})",
                    notice.version,
                    crate::context::short_rev(&notice.rev)
                ),
                Style::default().fg(theme.warning),
            ));
            spans.push(Span::raw("  "));
        }
        if !self.context.current_model_variants().is_empty() {
            spans.push(Span::styled(variant_cycle, Style::default().fg(theme.text)));
            spans.push(Span::styled(
                " variants",
                Style::default().fg(theme.text_muted),
            ));
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(agent_cycle, Style::default().fg(theme.text)));
        spans.push(Span::styled(
            " agents",
            Style::default().fg(theme.text_muted),
        ));
        spans.push(Span::raw("  "));
        spans.push(Span::styled(command_list, Style::default().fg(theme.text)));
        spans.push(Span::styled(
            " commands",
            Style::default().fg(theme.text_muted),
        ));
        self.with_footer_id(Line::from(spans), theme, width)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CursorVisualPosition {
    row: usize,
    col: u16,
}

fn prompt_input_width(width: u16) -> u16 {
    let reserved = 1u16
        .saturating_add(PROMPT_BLOCK_PAD_LEFT)
        .saturating_add(PROMPT_BLOCK_PAD_RIGHT);
    width.saturating_sub(reserved).max(1)
}

fn prompt_grapheme_is_whitespace(grapheme: &str) -> bool {
    grapheme == "\u{200b}" || (grapheme != "\u{00a0}" && grapheme.chars().all(char::is_whitespace))
}

fn prompt_grapheme_width(grapheme: &str) -> usize {
    UnicodeWidthStr::width(grapheme)
}

fn prompt_text_width(text: &str) -> usize {
    text.graphemes(true).map(prompt_grapheme_width).sum()
}

/// Normalize text entering the prompt input from paste or other non-keystroke
/// sources so the wrap-and-render path only ever sees printable, LF-separated
/// content.
///
/// Raw `\r`, `\t`, and other control characters would otherwise be written
/// verbatim to the terminal (carriage returns jump to column 0, tabs advance to
/// the next tab stop), desyncing the rendered cursor from the box. CRLF and lone
/// CR line endings are collapsed to `\n`; tabs expand to the next
/// [`PROMPT_TAB_WIDTH`] stop; remaining control characters are dropped.
fn normalize_prompt_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
                column = 0;
            }
            '\n' => {
                out.push('\n');
                column = 0;
            }
            '\t' => {
                let spaces = PROMPT_TAB_WIDTH - (column % PROMPT_TAB_WIDTH);
                for _ in 0..spaces {
                    out.push(' ');
                }
                column = column.saturating_add(spaces);
            }
            c if c.is_control() => {}
            c => {
                out.push(c);
                column = column.saturating_add(UnicodeWidthChar::width(c).unwrap_or(0));
            }
        }
    }
    out
}

fn saturating_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

#[derive(Debug, Clone, Default)]
struct WrappedPromptInput {
    lines: Vec<String>,
    positions: HashMap<usize, (usize, u16)>,
    /// Byte range in the raw input that each wrapped line renders.
    line_ranges: Vec<(usize, usize)>,
}

impl WrappedPromptInput {
    fn cursor_visual_position(
        &self,
        input_len: usize,
        cursor_position: usize,
        width: u16,
    ) -> CursorVisualPosition {
        let width = usize::from(width.max(1));
        let cursor_position = cursor_position.min(input_len);
        let mut position = self.positions.get(&cursor_position).copied();
        if position.is_none() && cursor_position < input_len {
            position = self
                .positions
                .iter()
                .filter(|(offset, _)| **offset <= cursor_position)
                .max_by_key(|(offset, _)| **offset)
                .map(|(_, value)| *value);
        }

        if let Some((line, col)) = position {
            let col = usize::from(col);
            if col >= width {
                return CursorVisualPosition {
                    row: line.saturating_add(1),
                    col: 0,
                };
            }
            return CursorVisualPosition {
                row: line,
                col: saturating_u16(col),
            };
        }

        let last_line = self.lines.len().saturating_sub(1);
        let last_width = self
            .lines
            .get(last_line)
            .map_or(0, |line| prompt_text_width(line));
        if last_width >= width {
            CursorVisualPosition {
                row: self.lines.len(),
                col: 0,
            }
        } else {
            CursorVisualPosition {
                row: last_line,
                col: saturating_u16(last_width),
            }
        }
    }
}

fn prompt_grapheme_is_line_break(grapheme: &str) -> bool {
    matches!(grapheme, "\n" | "\r" | "\r\n")
}

/// Tracks the raw-input byte range rendered by each wrapped line so callers can
/// style spans (pasted placeholders, `@` references) without re-slicing the
/// original buffer.
#[derive(Debug, Default)]
struct WrapTrack {
    line_ranges: Vec<(usize, usize)>,
    current_start: usize,
    current_end: usize,
    has_content: bool,
}

impl WrapTrack {
    fn note(&mut self, offset: usize, len: usize) {
        if !self.has_content {
            self.current_start = offset;
            self.has_content = true;
        }
        self.current_end = offset.saturating_add(len);
    }

    fn finish(&mut self, lines: &mut Vec<String>, current: &mut String) {
        let start = if self.has_content {
            self.current_start
        } else {
            self.current_end
        };
        self.line_ranges.push((start, self.current_end));
        lines.push(std::mem::take(current));
        self.has_content = false;
    }

    fn reset_to(&mut self, offset: usize) {
        self.current_start = offset;
        self.current_end = offset;
        self.has_content = false;
    }
}

/// Append one whitespace grapheme to the current wrapped line, breaking to a new
/// line first when it would push the line past `width`. This keeps runs of
/// whitespace (including whitespace-only lines) bounded instead of letting them
/// overflow the box.
#[allow(clippy::too_many_arguments)]
fn push_wrapped_whitespace(
    lines: &mut Vec<String>,
    current: &mut String,
    current_width: &mut usize,
    positions: &mut HashMap<usize, (usize, u16)>,
    track: &mut WrapTrack,
    offset: usize,
    whitespace: &str,
    width: usize,
) {
    let grapheme_width = prompt_grapheme_width(whitespace);
    if *current_width > 0 && *current_width + grapheme_width > width {
        track.finish(lines, current);
        *current_width = 0;
    }
    positions.insert(offset, (lines.len(), saturating_u16(*current_width)));
    track.note(offset, whitespace.len());
    current.push_str(whitespace);
    *current_width = current_width.saturating_add(grapheme_width);
}

#[allow(clippy::too_many_arguments)]
fn append_pending_prompt_whitespace(
    lines: &mut Vec<String>,
    current: &mut String,
    current_width: &mut usize,
    pending_ws: &mut Vec<(usize, String)>,
    pending_ws_width: &mut usize,
    positions: &mut HashMap<usize, (usize, u16)>,
    track: &mut WrapTrack,
    width: usize,
) {
    for (offset, grapheme) in pending_ws.drain(..) {
        push_wrapped_whitespace(
            lines,
            current,
            current_width,
            positions,
            track,
            offset,
            &grapheme,
            width,
        );
    }
    *pending_ws_width = 0;
}

fn wrap_prompt_input(input: &str, width: u16) -> WrappedPromptInput {
    let width = usize::from(width.max(1));
    let mut lines: Vec<String> = Vec::new();
    let mut positions: HashMap<usize, (usize, u16)> = HashMap::new();
    let mut track = WrapTrack::default();
    let mut current = String::new();
    let mut current_width = 0usize;
    let mut pending_ws: Vec<(usize, String)> = Vec::new();
    let mut pending_ws_width = 0usize;

    let graphemes: Vec<(usize, &str)> = input.grapheme_indices(true).collect();
    let mut index = 0usize;
    while index < graphemes.len() {
        let (byte_offset, grapheme) = graphemes[index];
        if prompt_grapheme_is_line_break(grapheme) {
            append_pending_prompt_whitespace(
                &mut lines,
                &mut current,
                &mut current_width,
                &mut pending_ws,
                &mut pending_ws_width,
                &mut positions,
                &mut track,
                width,
            );
            positions.insert(byte_offset, (lines.len(), saturating_u16(current_width)));
            track.finish(&mut lines, &mut current);
            track.reset_to(byte_offset.saturating_add(grapheme.len()));
            current_width = 0;
            index += 1;
            continue;
        }
        if prompt_grapheme_is_whitespace(grapheme) {
            pending_ws_width = pending_ws_width.saturating_add(prompt_grapheme_width(grapheme));
            pending_ws.push((byte_offset, grapheme.to_string()));
            index += 1;
            continue;
        }

        let word_start = index;
        let mut word_end = index;
        let mut word_width = 0usize;
        while word_end < graphemes.len() {
            let (_, candidate) = graphemes[word_end];
            if prompt_grapheme_is_line_break(candidate) || prompt_grapheme_is_whitespace(candidate)
            {
                break;
            }
            word_width = word_width.saturating_add(prompt_grapheme_width(candidate));
            word_end += 1;
        }

        if !current.is_empty() && current_width + pending_ws_width + word_width > width {
            for (offset, _) in &pending_ws {
                positions.insert(*offset, (lines.len(), saturating_u16(current_width)));
            }
            pending_ws.clear();
            pending_ws_width = 0;
            track.finish(&mut lines, &mut current);
            current_width = 0;
        } else {
            for (offset, whitespace) in pending_ws.drain(..) {
                push_wrapped_whitespace(
                    &mut lines,
                    &mut current,
                    &mut current_width,
                    &mut positions,
                    &mut track,
                    offset,
                    &whitespace,
                    width,
                );
            }
            pending_ws_width = 0;
        }

        for (offset, grapheme) in graphemes[word_start..word_end].iter().copied() {
            let grapheme_width = prompt_grapheme_width(grapheme);
            if current_width > 0 && current_width + grapheme_width > width {
                track.finish(&mut lines, &mut current);
                current_width = 0;
            }
            positions.insert(offset, (lines.len(), saturating_u16(current_width)));
            track.note(offset, grapheme.len());
            current.push_str(grapheme);
            current_width = current_width.saturating_add(grapheme_width);
        }

        index = word_end;
    }

    append_pending_prompt_whitespace(
        &mut lines,
        &mut current,
        &mut current_width,
        &mut pending_ws,
        &mut pending_ws_width,
        &mut positions,
        &mut track,
        width,
    );
    track.finish(&mut lines, &mut current);
    if lines.is_empty() {
        lines.push(String::new());
    }

    WrappedPromptInput {
        lines,
        positions,
        line_ranges: track.line_ranges,
    }
}

/// Byte ranges of `@token` references in the prompt buffer. A reference starts
/// with `@` at the start of a whitespace-delimited token.
fn reference_token_ranges(input: &str) -> Vec<(usize, usize)> {
    let bytes = input.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'@' && (index == 0 || bytes[index - 1].is_ascii_whitespace()) {
            let mut end = index + 1;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            if end > index + 1 && input.is_char_boundary(end) {
                ranges.push((index, end));
            }
            index = end;
        } else {
            index += input[index..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
        }
    }
    ranges
}

/// Build one rendered line, applying style spans whose byte ranges fall inside
/// `[line_start, line_end)`. `line` must be the raw input slice for that range.
fn build_styled_line(
    line: &str,
    line_start: usize,
    line_end: usize,
    styles: &[(usize, usize, Style)],
) -> Line<'static> {
    if styles.is_empty() || line.is_empty() {
        return Line::from(line.to_string());
    }

    let line_limit = line_start.saturating_add(line.len());
    let line_end = line_end.min(line_limit).max(line_start);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cursor = 0usize;

    for (start, end, style) in styles {
        let start = (*start).max(line_start).min(line_end);
        let end = (*end).max(line_start).min(line_end);
        if end <= start {
            continue;
        }
        let local_start = start - line_start;
        let local_end = end - line_start;
        if local_end <= cursor
            || !line.is_char_boundary(local_start)
            || !line.is_char_boundary(local_end)
        {
            continue;
        }
        let local_start = local_start.max(cursor);
        if local_start > cursor {
            spans.push(Span::raw(line[cursor..local_start].to_string()));
        }
        spans.push(Span::styled(
            line[local_start..local_end].to_string(),
            *style,
        ));
        cursor = local_end;
    }

    if cursor < line.len() {
        spans.push(Span::raw(line[cursor..].to_string()));
    }
    Line::from(spans)
}

fn truncate_for_status(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    let mut out = String::with_capacity(max_chars + 1);
    for ch in input.chars().take(max_chars.saturating_sub(1)) {
        out.push(ch);
    }
    out.push('…');
    out
}

fn dedup_sort(mut items: Vec<String>) -> Vec<String> {
    items.retain(|item| !item.trim().is_empty());
    items.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    items.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    items
}

fn inset_horizontal(area: Rect, padding: u16) -> Rect {
    if area.width <= padding.saturating_mul(2) {
        return area;
    }
    Rect {
        x: area.x.saturating_add(padding),
        y: area.y,
        width: area.width.saturating_sub(padding.saturating_mul(2)),
        height: area.height,
    }
}

fn row_content_area(area: Rect, horizontal_padding: u16) -> Rect {
    if area.width <= 1 {
        return area;
    }
    let inner = Rect {
        x: area.x.saturating_add(1),
        y: area.y,
        width: area.width.saturating_sub(1),
        height: area.height,
    };
    inset_horizontal(inner, horizontal_padding)
}

fn render_prompt_continuation_row(
    frame: &mut Frame,
    area: Rect,
    border_color: Color,
    background: Color,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let mut spans = vec![Span::styled(
        "┃",
        Style::default().fg(border_color).bg(background),
    )];
    let trailing = usize::from(area.width).saturating_sub(1);
    if trailing > 0 {
        spans.push(Span::styled(
            " ".repeat(trailing),
            Style::default().bg(background),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn legacy_subsequence_score(query: &str, target: &str) -> Option<i32> {
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() {
        return Some(0);
    }
    let target_lower = target.to_lowercase();
    let mut score = 0i32;
    let mut query_idx = 0usize;
    let query_chars: Vec<char> = query_lower.chars().collect();
    for (idx, ch) in target_lower.chars().enumerate() {
        if query_idx < query_chars.len() && ch == query_chars[query_idx] {
            score += if idx == 0 || query_idx == 0 { 10 } else { 5 };
            query_idx += 1;
        }
    }
    if query_idx == query_chars.len() {
        Some(score)
    } else {
        None
    }
}

fn prompt_agent_color(theme: &Theme, agent_name: &str) -> Color {
    if theme.agent_colors.is_empty() {
        return theme.primary;
    }

    let mut hasher = DefaultHasher::new();
    agent_name.hash(&mut hasher);
    let idx = (hasher.finish() as usize) % theme.agent_colors.len();
    theme.agent_colors[idx]
}

fn spinner_mode_from_env() -> SpinnerMode {
    match std::env::var("OPENCODE_TUI_SPINNER")
        .ok()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "knight" | "knight-rider" | "scan" | "scanner" => SpinnerMode::KnightRider,
        _ => SpinnerMode::Braille,
    }
}

pub(crate) fn prev_char_boundary(input: &str, cursor_position: usize) -> Option<usize> {
    if cursor_position == 0 || cursor_position > input.len() {
        return None;
    }
    input[..cursor_position]
        .char_indices()
        .last()
        .map(|(idx, _)| idx)
}

pub(crate) fn next_char_boundary(input: &str, cursor_position: usize) -> Option<usize> {
    if cursor_position >= input.len() {
        return None;
    }
    let suffix = &input[cursor_position..];
    suffix
        .chars()
        .next()
        .map(|ch| cursor_position + ch.len_utf8())
}

pub(crate) fn prev_word_boundary(input: &str, cursor_position: usize) -> usize {
    let mut position = cursor_position.min(input.len());
    while let Some((prev, ch)) = prev_char(input, position) {
        if is_word_char(ch) {
            break;
        }
        position = prev;
    }
    while let Some((prev, ch)) = prev_char(input, position) {
        if !is_word_char(ch) {
            break;
        }
        position = prev;
    }
    position
}

pub(crate) fn next_word_boundary(input: &str, cursor_position: usize) -> usize {
    let mut position = cursor_position.min(input.len());
    while let Some((next, ch)) = next_char(input, position) {
        if is_word_char(ch) {
            break;
        }
        position = next;
    }
    while let Some((next, ch)) = next_char(input, position) {
        if !is_word_char(ch) {
            break;
        }
        position = next;
    }
    position
}

fn prev_char(input: &str, cursor_position: usize) -> Option<(usize, char)> {
    if cursor_position == 0 || cursor_position > input.len() {
        return None;
    }
    input[..cursor_position].char_indices().last()
}

fn next_char(input: &str, cursor_position: usize) -> Option<(usize, char)> {
    if cursor_position >= input.len() {
        return None;
    }
    let ch = input[cursor_position..].chars().next()?;
    Some((cursor_position + ch.len_utf8(), ch))
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn offset_at_visual_position(
    wrapped: &WrappedPromptInput,
    target_row: usize,
    target_col: usize,
) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (offset, (row, col)) in &wrapped.positions {
        if *row != target_row {
            continue;
        }
        let col = usize::from(*col);
        if col > target_col {
            continue;
        }
        match best {
            Some((best_col, best_offset)) => {
                if col > best_col || (col == best_col && *offset > best_offset) {
                    best = Some((col, *offset));
                }
            }
            None => best = Some((col, *offset)),
        }
    }
    best.map(|(_, offset)| offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use once_cell::sync::Lazy;
    use std::sync::Mutex;

    static ENV_LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    fn with_isolated_prompt<T>(f: impl FnOnce(Prompt) -> T) -> T {
        let _guard = ENV_LOCK.lock().expect("lock env");
        let state_dir =
            std::env::temp_dir().join(format!("opencode-tui-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&state_dir).expect("create state dir");
        let previous = std::env::var("OPENCODE_STATE_DIR").ok();
        std::env::set_var("OPENCODE_STATE_DIR", &state_dir);

        let context = Arc::new(AppContext::new());
        let prompt = Prompt::new(context);
        let result = f(prompt);

        if let Some(prev) = previous {
            std::env::set_var("OPENCODE_STATE_DIR", prev);
        } else {
            std::env::remove_var("OPENCODE_STATE_DIR");
        }
        let _ = std::fs::remove_dir_all(state_dir);
        result
    }

    #[test]
    fn interrupt_second_press_within_window_confirms() {
        let mut confirmation = InterruptConfirmation::default();
        let first = Instant::now();
        assert!(!confirmation.press_at(first));
        assert!(confirmation.is_armed_at(first + Duration::from_secs(1)));
        assert!(confirmation.press_at(first + Duration::from_secs(1)));
        assert!(confirmation.is_pending());
    }

    #[test]
    fn interrupt_deliberate_second_press_at_eight_seconds_still_confirms() {
        // BUG-057: a human presses Esc, watches the model keep thinking, then
        // presses again. That gap can be several seconds; the confirmation must
        // still land rather than silently re-arming.
        let mut confirmation = InterruptConfirmation::default();
        let first = Instant::now();
        assert!(!confirmation.press_at(first));
        assert!(!confirmation.maybe_expire_at(first + Duration::from_secs(4)));
        assert!(confirmation.press_at(first + Duration::from_secs(8)));
        assert!(confirmation.is_pending());
    }

    #[test]
    fn interrupt_second_press_after_window_rearms_without_confirming() {
        let mut confirmation = InterruptConfirmation::default();
        let first = Instant::now();
        assert!(!confirmation.press_at(first));
        let late = first + Duration::from_secs(INTERRUPT_CONFIRM_WINDOW_SECS + 1);
        assert!(!confirmation.press_at(late));
        assert!(confirmation.is_armed_at(late));
        assert!(!confirmation.is_pending());
    }

    #[test]
    fn interrupt_pending_latches_and_reissues_until_reset() {
        let mut confirmation = InterruptConfirmation::default();
        let first = Instant::now();
        assert!(!confirmation.press_at(first));
        assert!(confirmation.press_at(first + Duration::from_secs(1)));
        assert!(confirmation.is_pending());
        assert!(!confirmation.maybe_expire_at(first + Duration::from_secs(30)));
        assert!(
            confirmation.press_at(first + Duration::from_secs(30)),
            "a repeated press while pending must re-issue the abort"
        );
        assert!(confirmation.is_pending());
        assert!(confirmation.reset());
        assert!(!confirmation.is_pending());
    }

    #[test]
    fn interrupt_armed_press_expires_after_window() {
        let mut confirmation = InterruptConfirmation::default();
        let first = Instant::now();
        assert!(!confirmation.press_at(first));
        assert!(!confirmation.maybe_expire_at(first + Duration::from_secs(1)));
        assert!(confirmation
            .maybe_expire_at(first + Duration::from_secs(INTERRUPT_CONFIRM_WINDOW_SECS + 1)));
        assert!(!confirmation
            .is_armed_at(first + Duration::from_secs(INTERRUPT_CONFIRM_WINDOW_SECS + 1)));
        assert!(!confirmation.maybe_expire_at(first + Duration::from_secs(60)));
    }

    #[test]
    fn update_notice_renders_in_prompt_hint() {
        with_isolated_prompt(|prompt| {
            prompt
                .context
                .set_update_notice(Some(crate::context::UpdateNotice {
                    version: "v0.1.5".to_string(),
                    rev: "abcdef1234".to_string(),
                    hotkey: "ctrl+g".to_string(),
                }));

            let line = prompt.hint_line(&Theme::dark(), 80);
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(text.contains("ctrl+g update v0.1.5 (abcdef1)"), "{text}");
        });
    }

    #[test]
    fn plain_q_types_into_prompt() {
        with_isolated_prompt(|mut prompt| {
            prompt.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "q");
        });
    }

    #[test]
    fn tab_autocomplete_uses_first_candidate() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("team".to_string());
            let _ = prompt.take_input();
            prompt.set_input("test".to_string());
            let _ = prompt.take_input();
            // Pin both entries to one timestamp: equal frecency falls back to
            // the alphabetical tie-break ("team" before "test"). Without this
            // the assertion depends on whether the two bumps land in the same
            // millisecond.
            let now = chrono::Utc::now().timestamp_millis();
            for entry in prompt.frecency.values_mut() {
                entry.last_used = now;
            }
            prompt.set_input("te".to_string());

            prompt.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "team");
        });
    }

    #[test]
    fn tab_autocomplete_keeps_line_range_for_file_candidates() {
        with_isolated_prompt(|mut prompt| {
            let root =
                std::env::temp_dir().join(format!("opencode-tui-files-{}", uuid::Uuid::new_v4()));
            let src_dir = root.join("src");
            std::fs::create_dir_all(&src_dir).expect("create src dir");
            std::fs::write(src_dir.join("main.rs"), "fn main() {}\n").expect("write file");
            *prompt.context.directory.write() = root.to_string_lossy().to_string();

            prompt.set_input("@src/main#12-20".to_string());
            prompt.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "@src/main.rs#12-20 ");

            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn at_mention_shows_popup_and_arrows_move_without_typing() {
        with_isolated_prompt(|mut prompt| {
            let root =
                std::env::temp_dir().join(format!("opencode-tui-at-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).expect("create root");
            *prompt.context.directory.write() = root.to_string_lossy().to_string();

            prompt.set_input("@".to_string());
            assert!(
                prompt.autocomplete_visible(),
                "bare @ should open the popup"
            );
            let first = prompt.suggestion_index.expect("selected suggestion");
            prompt.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
            let second = prompt.suggestion_index.expect("selected suggestion");
            assert_ne!(first, second, "Down should move the highlight");
            assert_eq!(prompt.get_input(), "@", "moving must not rewrite the draft");
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.suggestion_index, Some(first), "Up should move back");

            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn at_mention_enter_accepts_highlighted_candidate() {
        with_isolated_prompt(|mut prompt| {
            let root =
                std::env::temp_dir().join(format!("opencode-tui-at-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).expect("create root");
            *prompt.context.directory.write() = root.to_string_lossy().to_string();

            prompt.set_input("@exp".to_string());
            assert!(prompt.autocomplete_visible());
            assert_eq!(prompt.selected_suggestion(), Some("@explore"));
            prompt.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "@explore ");
            assert!(
                !prompt.autocomplete_visible(),
                "popup closes after accepting"
            );

            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn at_mention_escape_dismisses_until_next_keystroke() {
        with_isolated_prompt(|mut prompt| {
            let root =
                std::env::temp_dir().join(format!("opencode-tui-at-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).expect("create root");
            *prompt.context.directory.write() = root.to_string_lossy().to_string();

            prompt.set_input("@exp".to_string());
            assert!(prompt.autocomplete_visible());
            prompt.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()));
            assert!(!prompt.autocomplete_visible(), "Esc hides the popup");
            assert_eq!(prompt.get_input(), "@exp", "Esc keeps the draft");

            prompt.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "@expl");
            assert!(prompt.autocomplete_visible(), "typing re-opens the popup");

            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn at_mention_popup_renders_above_the_prompt() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        with_isolated_prompt(|mut prompt| {
            let root =
                std::env::temp_dir().join(format!("opencode-tui-at-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).expect("create root");
            *prompt.context.directory.write() = root.to_string_lossy().to_string();

            prompt.set_input("@exp".to_string());
            let mut terminal = Terminal::new(TestBackend::new(48, 24)).expect("terminal");
            let prompt_area = Rect::new(0, 16, 48, 6);
            terminal
                .draw(|frame| prompt.render(frame, prompt_area))
                .expect("draw");

            let buffer = terminal.backend().buffer();
            let mut text = String::new();
            for y in 0..buffer.area.height {
                for x in 0..buffer.area.width {
                    text.push_str(buffer.get(x, y).symbol());
                }
                text.push('\n');
            }
            assert!(
                text.contains("@explore"),
                "popup candidate missing:\n{text}"
            );

            let popup_row = (0..buffer.area.height)
                .find(|&y| (0..buffer.area.width).any(|x| buffer.get(x, y).symbol() == "┌"));
            assert!(
                popup_row.is_some_and(|y| y < prompt_area.y),
                "popup must render above the prompt:\n{text}"
            );

            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn bare_up_recalls_history_only_at_cursor_start() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("beta".to_string());
            let _ = prompt.take_input();
            prompt.set_input("draft".to_string());

            // Mid-draft Up snaps the cursor to the start without recalling.
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "draft");
            assert_eq!(prompt.cursor_position(), 0);

            // A second Up now recalls the previous entry, cursor landing at start.
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "beta");
            assert_eq!(prompt.cursor_position(), 0);
        });
    }

    #[test]
    fn bare_down_recalls_history_only_at_cursor_end() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("beta".to_string());
            let _ = prompt.take_input();
            prompt.set_input("draft".to_string());

            // Recall "beta"; entering history places the cursor at the start.
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "beta");
            assert_eq!(prompt.cursor_position(), 0);

            // From the start, Down first snaps to the end without recalling...
            prompt.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "beta");
            assert_eq!(prompt.cursor_position(), "beta".len());

            // ...then the next Down recalls the preserved draft.
            prompt.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "draft");
            assert_eq!(prompt.cursor_position(), "draft".len());
        });
    }

    #[test]
    fn bare_arrows_navigate_multiline_draft_without_recall() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("old".to_string());
            let _ = prompt.take_input();
            prompt.set_input("ab\ncd".to_string());
            assert_eq!(prompt.cursor_position(), "ab\ncd".len());

            // Up walks the draft lines and never touches history.
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "ab\ncd");
            assert_eq!(prompt.cursor_position(), "ab".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "ab\ncd");
            assert_eq!(prompt.cursor_position(), 0);

            // Only at the very start does Up recall.
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "old");
            assert_eq!(prompt.cursor_position(), 0);

            // Down from the recalled entry's start navigates, then recalls the draft.
            prompt.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "old");
            assert_eq!(prompt.cursor_position(), "old".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "ab\ncd");
            assert_eq!(prompt.cursor_position(), "ab\ncd".len());
        });
    }

    #[test]
    fn bare_arrows_move_by_wrapped_visual_row_without_recall() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("old".to_string());
            let _ = prompt.take_input();

            // Width 4 wraps this single logical line into rows "abcd", "efgh", "ij".
            prompt.set_input("abcdefghij".to_string());
            prompt.last_input_width.store(4, Ordering::Relaxed);
            assert_eq!(prompt.cursor_position(), "abcdefghij".len());

            // Up moves one visual row at a time and preserves the column, without
            // recalling history until the very first character is reached.
            for expected in [6usize, 2, 0] {
                prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
                assert_eq!(prompt.get_input(), "abcdefghij");
                assert_eq!(prompt.cursor_position(), expected);
            }

            // Only at offset 0 does a further Up recall.
            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "old");
            assert_eq!(prompt.cursor_position(), 0);
        });
    }

    #[test]
    fn bare_down_moves_by_wrapped_visual_row_without_recall() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("old".to_string());
            let _ = prompt.take_input();

            prompt.set_input("abcdefghij".to_string());
            prompt.last_input_width.store(4, Ordering::Relaxed);
            prompt.cursor_position = 0;

            for expected in [4usize, 8, "abcdefghij".len()] {
                prompt.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
                assert_eq!(prompt.get_input(), "abcdefghij");
                assert_eq!(prompt.cursor_position(), expected);
            }
        });
    }

    #[test]
    fn explicit_history_navigation_is_ungated() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("draft".to_string());
            prompt.cursor_position = 2;

            prompt.history_previous_entry();
            assert_eq!(prompt.get_input(), "alpha");
        });
    }

    #[test]
    fn history_navigation_preserves_draft() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("beta".to_string());
            let _ = prompt.take_input();
            prompt.set_input("draft".to_string());

            prompt.history_previous_entry();
            assert_eq!(prompt.get_input(), "beta");

            prompt.history_previous_entry();
            assert_eq!(prompt.get_input(), "alpha");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "beta");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "draft");
        });
    }

    #[test]
    fn history_next_at_newest_without_draft_does_not_clear() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("beta".to_string());
            let _ = prompt.take_input();

            prompt.history_previous_entry();
            assert_eq!(prompt.get_input(), "beta");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "beta");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "beta");
        });
    }

    #[test]
    fn history_next_after_restoring_draft_is_inert_without_recall() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("beta".to_string());
            let _ = prompt.take_input();
            prompt.set_input("draft".to_string());

            prompt.history_previous_entry();
            prompt.history_previous_entry();
            assert_eq!(prompt.get_input(), "alpha");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "beta");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "draft");

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "draft");
        });
    }

    #[test]
    fn history_next_without_recall_is_noop() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();

            prompt.history_next_entry();
            assert_eq!(prompt.get_input(), "");
        });
    }

    #[test]
    fn clear_with_retention_records_long_draft_and_up_recalls_once() {
        with_isolated_prompt(|mut prompt| {
            let draft = "this prompt is long enough to survive ctrl-c";
            assert!(draft.trim().chars().count() >= DRAFT_RETENTION_MIN_CHARS);
            prompt.set_input(draft.to_string());
            prompt.clear_with_retention();
            assert_eq!(prompt.get_input(), "");
            assert_eq!(prompt.cursor_position(), 0);

            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), draft);
            assert_eq!(prompt.cursor_position(), 0);
        });
    }

    #[test]
    fn clear_with_retention_drops_short_draft_like_vanilla_threshold() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();
            prompt.set_input("short draft".to_string());
            assert!(prompt.get_input().trim().chars().count() < DRAFT_RETENTION_MIN_CHARS);
            prompt.clear_with_retention();
            assert_eq!(prompt.get_input(), "");

            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "alpha");
        });
    }

    #[test]
    fn clear_with_retention_keeps_short_pasted_draft() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("a\nb\nc");
            assert!(!prompt.pasted.is_empty());
            assert!(prompt.input.trim().chars().count() < DRAFT_RETENTION_MIN_CHARS);
            prompt.clear_with_retention();
            assert_eq!(prompt.get_input(), "");

            prompt.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "[Pasted ~3 lines]");
            assert_eq!(prompt.expanded_input(), "a\nb\nc");
        });
    }

    #[test]
    fn clear_retains_draft_across_new_prompt_instances() {
        with_isolated_prompt(|mut prompt| {
            let draft = "persist this cleared draft across sessions";
            prompt.set_input(draft.to_string());
            prompt.clear_with_retention();

            let history_path =
                PathBuf::from(std::env::var("OPENCODE_STATE_DIR").expect("isolated state dir"))
                    .join("prompt-history.jsonl");
            let content = std::fs::read_to_string(&history_path).expect("history file written");
            let line = content.lines().next().expect("history jsonl entry");
            let value: serde_json::Value = serde_json::from_str(line).expect("valid jsonl");
            assert_eq!(value["input"], draft);
            assert_eq!(value["mode"], "normal");
            assert_eq!(value["parts"], serde_json::json!([]));

            let mut next = Prompt::new(prompt.context.clone());
            next.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(next.get_input(), draft);
        });
    }

    #[test]
    fn vanilla_history_entry_parts_restore_pasted_expansion() {
        with_isolated_prompt(|prompt| {
            let history_path =
                PathBuf::from(std::env::var("OPENCODE_STATE_DIR").expect("isolated state dir"))
                    .join("prompt-history.jsonl");
            let entry = serde_json::json!({
                "input": "prefix [Pasted ~3 lines] suffix",
                "parts": [{
                    "type": "text",
                    "text": "a\nb\nc",
                    "source": {
                        "text": {
                            "start": 7,
                            "end": 24,
                            "value": "[Pasted ~3 lines]"
                        }
                    }
                }],
                "mode": "normal"
            });
            std::fs::write(&history_path, format!("{}\n", entry)).expect("write vanilla history");

            let mut next = Prompt::new(prompt.context.clone());
            next.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::empty()));
            assert_eq!(next.get_input(), "prefix [Pasted ~3 lines] suffix");
            assert_eq!(next.expanded_input(), "prefix a\nb\nc suffix");
        });
    }

    #[test]
    fn history_jsonl_parses_last_50_and_skips_corrupt_lines() {
        let mut text = String::from("not json\n");
        for index in 0..55 {
            text.push_str(&format!(
                "{{\"input\":\"p{index}\",\"parts\":[],\"mode\":\"normal\"}}\n"
            ));
        }
        let mut entries = parse_history_jsonl(&text);
        trim_history_entries(&mut entries);
        assert_eq!(entries.len(), 50);
        assert_eq!(entries.first().expect("oldest retained").input, "p5");
        assert_eq!(entries.last().expect("newest retained").input, "p54");
    }

    #[test]
    fn legacy_ort_history_migrates_to_vanilla_jsonl() {
        let root = std::env::temp_dir().join(format!(
            "opencode-tui-history-migration-{}",
            uuid::Uuid::new_v4()
        ));
        let legacy_dir = root.join("tui");
        std::fs::create_dir_all(&legacy_dir).expect("create legacy dir");
        let legacy_path = legacy_dir.join("prompt-history.json");
        let history_path = root.join("prompt-history.jsonl");
        std::fs::write(&legacy_path, r#"{"entries":["legacy one","legacy two"]}"#)
            .expect("write legacy history");

        let entries = load_history(&history_path, &legacy_path);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].input, "legacy one");
        assert_eq!(entries[1].input, "legacy two");
        let migrated = std::fs::read_to_string(&history_path).expect("migrated jsonl");
        assert_eq!(migrated.lines().count(), 2);
        assert!(migrated
            .lines()
            .all(|line| line.contains("\"input\"") && line.contains("\"parts\"")));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn history_dedupes_consecutive_entries_by_full_entry() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("repeat me".to_string());
            let _ = prompt.take_input();
            prompt.set_input("repeat me".to_string());
            let _ = prompt.take_input();
            assert_eq!(prompt.history.len(), 1);

            prompt.mode = PromptMode::Shell;
            prompt.set_input("repeat me".to_string());
            let _ = prompt.take_input();
            assert_eq!(prompt.history.len(), 2);
            assert_eq!(prompt.history[0].mode.as_deref(), Some("normal"));
            assert_eq!(prompt.history[1].mode.as_deref(), Some("shell"));
        });
    }

    #[test]
    fn delete_to_line_start_removes_current_line_prefix_and_keeps_history() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha".to_string());
            let _ = prompt.take_input();

            prompt.set_input("line one\nline two".to_string());
            prompt.delete_to_line_start();
            assert_eq!(prompt.get_input(), "line one\n");
            assert_eq!(prompt.cursor_position(), "line one\n".len());
            assert_eq!(prompt.history.len(), 1);

            prompt.history_previous_entry();
            assert_eq!(prompt.get_input(), "alpha");
        });
    }

    #[test]
    fn utf8_backspace_delete_and_cursor_are_char_safe() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("你好".to_string());

            prompt.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::empty()));
            prompt.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "好");

            prompt.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::empty()));
            prompt.handle_key(KeyEvent::new(KeyCode::Delete, KeyModifiers::empty()));
            assert_eq!(prompt.get_input(), "");
        });
    }

    #[test]
    fn alt_left_and_right_move_by_words() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("hello, world_again 你好".to_string());

            prompt.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "hello, world_again ".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "hello, ".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), 0);

            prompt.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "hello".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "hello, world_again".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "hello, world_again 你好".len());
        });
    }

    #[test]
    fn alt_b_and_f_move_by_words() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("alpha beta".to_string());

            prompt.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "alpha ".len());

            prompt.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT));
            assert_eq!(prompt.cursor_position(), "alpha beta".len());
        });
    }

    fn cursor_position(input: &str, cursor: usize, width: u16) -> CursorVisualPosition {
        wrap_prompt_input(input, width).cursor_visual_position(input.len(), cursor, width)
    }

    #[test]
    fn cursor_visual_position_follows_wrapped_input() {
        assert_eq!(
            cursor_position("abcdef", 5, 3),
            CursorVisualPosition { row: 1, col: 2 }
        );
        assert_eq!(
            cursor_position("abcdef", 3, 3),
            CursorVisualPosition { row: 1, col: 0 }
        );
    }

    #[test]
    fn cursor_visual_position_uses_word_boundaries_like_renderer() {
        let wrapped = wrap_prompt_input("ab cdefgh", 6);
        assert_eq!(wrapped.lines, vec!["ab".to_string(), "cdefgh".to_string()]);
        assert_eq!(
            wrapped.cursor_visual_position("ab cdefgh".len(), 7, 6),
            CursorVisualPosition { row: 1, col: 4 }
        );

        let wrapped = wrap_prompt_input("hello world", 6);
        assert_eq!(
            wrapped.lines,
            vec!["hello".to_string(), "world".to_string()]
        );
        assert_eq!(
            wrapped.cursor_visual_position("hello world".len(), "hello world".len(), 6),
            CursorVisualPosition { row: 1, col: 5 }
        );
    }

    #[test]
    fn cursor_visual_position_handles_newlines_and_wide_chars() {
        assert_eq!(
            cursor_position("ab\ncd", 5, 10),
            CursorVisualPosition { row: 1, col: 2 }
        );

        let wrapped = wrap_prompt_input("你a好", 3);
        assert_eq!(wrapped.lines, vec!["你a".to_string(), "好".to_string()]);
        assert_eq!(
            wrapped.cursor_visual_position("你a好".len(), "你a".len(), 3),
            CursorVisualPosition { row: 1, col: 0 }
        );
        assert_eq!(
            wrapped.cursor_visual_position("你a好".len(), "你a好".len(), 3),
            CursorVisualPosition { row: 1, col: 2 }
        );
    }

    #[test]
    fn cursor_visual_position_handles_full_line_boundary() {
        let wrapped = wrap_prompt_input("abc", 3);
        assert_eq!(wrapped.lines, vec!["abc".to_string()]);
        assert_eq!(
            wrapped.cursor_visual_position(3, 2, 3),
            CursorVisualPosition { row: 0, col: 2 }
        );
        assert_eq!(
            wrapped.cursor_visual_position(3, 3, 3),
            CursorVisualPosition { row: 1, col: 0 }
        );
    }

    #[test]
    fn cursor_visual_position_handles_grapheme_clusters() {
        let combining = "e\u{301}x";
        let wrapped = wrap_prompt_input(combining, 3);
        assert_eq!(wrapped.lines, vec![combining.to_string()]);
        assert_eq!(
            wrapped.cursor_visual_position(combining.len(), "e\u{301}".len(), 3),
            CursorVisualPosition { row: 0, col: 1 }
        );
        assert_eq!(
            wrapped.cursor_visual_position(combining.len(), combining.len(), 3),
            CursorVisualPosition { row: 0, col: 2 }
        );
        assert_eq!(
            wrapped.cursor_visual_position(combining.len(), 1, 3),
            CursorVisualPosition { row: 0, col: 0 }
        );
    }

    #[test]
    fn cursor_visual_position_never_reaches_full_width() {
        // The render path no longer clamps the cursor column to `input_width`
        // because `cursor_visual_position` can never return a column at or past
        // the content width; a column that would reach the edge is reported on
        // the next (phantom) row instead. This guards that invariant.
        let inputs = [
            "",
            " ",
            "abc",
            "ab cdefgh",
            "hello world",
            "你a好",
            "e\u{301}x",
            "ab\ncd",
            "abcdefghij",
        ];
        for width in 1..=6u16 {
            for input in inputs {
                let wrapped = wrap_prompt_input(input, width);
                for cursor in 0..=input.len() {
                    let pos = wrapped.cursor_visual_position(input.len(), cursor, width);
                    assert!(
                        pos.col < width,
                        "col {} >= width {} for {input:?} at byte {cursor}",
                        pos.col,
                        width
                    );
                }
            }
        }
    }

    #[test]
    fn prompt_info_row_shows_active_variant_and_cycle_hint() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        with_isolated_prompt(|prompt| {
            prompt.context.set_agent("build".to_string());
            prompt.context.set_model_variant(Some("high".to_string()));
            prompt
                .context
                .set_model_variants(vec!["low".to_string(), "high".to_string()]);

            let mut terminal = Terminal::new(TestBackend::new(56, 12)).expect("terminal");
            terminal
                .draw(|frame| prompt.render(frame, frame.size()))
                .expect("draw");
            let buffer = terminal.backend().buffer();
            let mut text = String::new();
            for y in 0..buffer.area.height {
                for x in 0..buffer.area.width {
                    text.push_str(buffer.get(x, y).symbol());
                }
                text.push('\n');
            }

            assert!(text.contains("build"), "agent label missing: {text:?}");
            assert!(
                text.contains("build · high"),
                "variant indicator not next to the agent label: {text:?}"
            );
            assert!(
                text.contains("ctrl+k") && text.contains("variants"),
                "variant cycle hint missing: {text:?}"
            );
        });
    }

    #[test]
    fn rendered_cursor_matches_insertion_point() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        // (input, cursor byte offset, terminal width)
        let cases: &[(&str, usize, u16)] = &[
            ("ab cdefgh", 7, 9),
            ("abc", 2, 6),
            ("abc", 3, 6),
            ("hello world", 6, 9),
            ("你a好", 3, 6),
            ("你a好", 7, 6),
            ("ab\ncd", 3, 8),
            ("e\u{301}x", 3, 6),
        ];

        with_isolated_prompt(|mut prompt| {
            for &(input, cursor, width) in cases {
                let input_width = prompt_input_width(width);
                let wrapped = wrap_prompt_input(input, input_width);
                let pos = wrapped.cursor_visual_position(input.len(), cursor, input_width);

                // Render layout offsets: content_x = left border (1) + pad_left (1);
                // content_y = pad_top (1). These short inputs never scroll.
                let expected = (2 + pos.col, 1 + u16::try_from(pos.row).unwrap());

                prompt.set_input(input.to_string());
                prompt.cursor_position = cursor;

                let mut terminal = Terminal::new(TestBackend::new(width, 12)).expect("terminal");
                terminal
                    .draw(|frame| prompt.render(frame, frame.size()))
                    .expect("draw");

                assert_eq!(
                    terminal.get_cursor().expect("cursor"),
                    expected,
                    "cursor cell for {input:?} at byte {cursor} width {width}"
                );

                // Non-tautological check: when the cursor sits before a real
                // grapheme, the cell under the cursor must be that grapheme.
                if cursor < input.len() {
                    let grapheme = input[cursor..].graphemes(true).next().unwrap();
                    let cell = terminal.backend().buffer().get(expected.0, expected.1);
                    assert_eq!(
                        cell.symbol(),
                        grapheme,
                        "cursor cell content for {input:?} at byte {cursor} width {width}"
                    );
                }
            }
        });
    }

    #[test]
    fn rendered_cursor_tracks_scroll_for_long_drafts() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let input = "one two three four five six seven eight nine ten";
        let width = 9u16;
        let height = 8u16;
        let cursor = input.len();

        let input_width = prompt_input_width(width);
        let wrapped = wrap_prompt_input(input, input_width);
        let pos = wrapped.cursor_visual_position(input.len(), cursor, input_width);
        // Render content height for this area: height - 3 chrome rows - 2 padding.
        let content_lines = height - 3 - PROMPT_BLOCK_PAD_TOP - PROMPT_BLOCK_PAD_BOTTOM;
        let scroll = pos.row.saturating_sub(usize::from(content_lines - 1));
        let visible_row = pos.row - scroll;
        let expected = (2 + pos.col, 1 + u16::try_from(visible_row).unwrap());

        with_isolated_prompt(|mut prompt| {
            prompt.set_input(input.to_string());
            prompt.cursor_position = cursor;

            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
            terminal
                .draw(|frame| prompt.render(frame, frame.size()))
                .expect("draw");

            assert!(
                pos.row >= usize::from(content_lines),
                "draft must overflow the visible content height to exercise scroll"
            );
            assert_eq!(terminal.get_cursor().expect("cursor"), expected);
            assert!(
                expected.1 < height,
                "cursor must stay inside the prompt area"
            );
        });
    }

    #[test]
    fn insert_text_normalizes_crlf_cr_and_tabs() {
        with_isolated_prompt(|mut prompt| {
            prompt.insert_text("a\r\nb\tc\rd");
            // CRLF and lone CR collapse to "\n"; the tab expands to the next
            // multiple-of-4 stop (the column was 1 after "b", so 3 spaces land it at 4).
            assert_eq!(prompt.get_input(), "a\nb   c\nd");
            assert_eq!(prompt.cursor_position(), prompt.get_input().len());
        });
    }

    #[test]
    fn insert_text_drops_other_control_characters() {
        with_isolated_prompt(|mut prompt| {
            prompt.insert_text("keep\u{7}\u{1b}[0mthis");
            assert_eq!(prompt.get_input(), "keep[0mthis");
        });
    }

    #[test]
    fn set_input_normalizes_crlf_and_tabs() {
        with_isolated_prompt(|mut prompt| {
            prompt.set_input("x\r\ny\tz".to_string());
            assert_eq!(prompt.get_input(), "x\ny   z");
            assert_eq!(prompt.cursor_position(), prompt.get_input().len());
        });
    }

    #[test]
    fn paste_text_summarizes_multiline_paste_and_expands_on_submit() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("one\ntwo\nthree");
            assert_eq!(prompt.get_input(), "[Pasted ~3 lines]");
            assert_eq!(prompt.cursor_position(), "[Pasted ~3 lines]".len());
            assert_eq!(prompt.take_input(), "one\ntwo\nthree");
        });
    }

    #[test]
    fn paste_text_keeps_small_pastes_inline() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("hello\nworld");
            assert_eq!(prompt.get_input(), "hello\nworld");
            assert_eq!(prompt.take_input(), "hello\nworld");
        });
    }

    #[test]
    fn paste_text_summarizes_long_single_line_pastes() {
        with_isolated_prompt(|mut prompt| {
            let text = "a".repeat(160);
            prompt.paste_text(&text);
            assert_eq!(prompt.get_input(), "[Pasted ~1 lines]");
            assert_eq!(prompt.take_input(), text);
        });
    }

    #[test]
    fn paste_summary_expands_with_surrounding_typed_text() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("alpha\nbeta\ngamma");
            prompt.handle_key(KeyEvent::from(KeyCode::Home));
            prompt.insert_text("pre ");
            assert_eq!(prompt.get_input(), "pre [Pasted ~3 lines]");
            assert_eq!(prompt.take_input(), "pre alpha\nbeta\ngamma");
        });
    }

    #[test]
    fn backspace_removes_entire_paste_placeholder_as_one_unit() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("alpha\nbeta\ngamma");
            prompt.handle_key(KeyEvent::from(KeyCode::Backspace));
            assert_eq!(prompt.get_input(), "");
            assert_eq!(prompt.cursor_position(), 0);
            assert_eq!(prompt.take_input(), "");
        });
    }

    #[test]
    fn delete_removes_entire_paste_placeholder_as_one_unit() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("alpha\nbeta\ngamma");
            prompt.handle_key(KeyEvent::from(KeyCode::Home));
            prompt.handle_key(KeyEvent::from(KeyCode::Delete));
            assert_eq!(prompt.get_input(), "");
            assert_eq!(prompt.take_input(), "");
        });
    }

    #[test]
    fn deleting_inside_paste_placeholder_removes_entire_placeholder() {
        with_isolated_prompt(|mut prompt| {
            prompt.paste_text("alpha\nbeta\ngamma");
            for _ in 0..3 {
                prompt.handle_key(KeyEvent::from(KeyCode::Left));
            }
            prompt.handle_key(KeyEvent::from(KeyCode::Backspace));
            assert_eq!(prompt.get_input(), "");
            assert_eq!(prompt.take_input(), "");
        });
    }

    #[test]
    fn deleting_paste_placeholder_preserves_typed_neighbors() {
        with_isolated_prompt(|mut prompt| {
            prompt.insert_text("pre ");
            prompt.paste_text("alpha\nbeta\ngamma");
            prompt.insert_text(" post");
            for _ in 0.." post".len() {
                prompt.handle_key(KeyEvent::from(KeyCode::Left));
            }
            prompt.handle_key(KeyEvent::from(KeyCode::Backspace));
            assert_eq!(prompt.get_input(), "pre  post");
            assert_eq!(prompt.take_input(), "pre  post");
        });
    }

    #[test]
    fn reference_token_ranges_detect_file_and_agent_refs() {
        assert_eq!(
            reference_token_ranges("see @src/main.rs and @build"),
            vec![(4, 16), (21, 27)]
        );
        assert_eq!(reference_token_ranges("email a@b.com"), Vec::new());
        assert_eq!(reference_token_ranges("@one\n@two"), vec![(0, 4), (5, 9)]);
    }

    #[test]
    fn wrap_prompt_input_records_line_ranges() {
        let wrapped = wrap_prompt_input("ab cd", 3);
        assert_eq!(wrapped.lines, vec!["ab".to_string(), "cd".to_string()]);
        assert_eq!(wrapped.line_ranges, vec![(0, 2), (3, 5)]);

        let wrapped = wrap_prompt_input("a\nb", 40);
        assert_eq!(wrapped.line_ranges, vec![(0, 1), (2, 3)]);
    }

    #[test]
    fn rendered_prompt_shows_paste_summary_and_reference_styles() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        with_isolated_prompt(|mut prompt| {
            let warning = prompt.context.theme.read().warning;
            prompt.paste_text("one\ntwo\nthree");
            prompt.insert_text(" @src/main.rs");
            let width = 60u16;
            let height = prompt.desired_height(width);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
            terminal
                .draw(|frame| prompt.render(frame, frame.size()))
                .expect("draw");

            let buffer = terminal.backend().buffer();
            let mut text = String::new();
            let mut warning_bg = false;
            let mut warning_fg = false;
            for y in 0..height {
                for x in 0..width {
                    let cell = buffer.get(x, y);
                    text.push_str(cell.symbol());
                    warning_bg |= cell.bg == warning;
                    warning_fg |= cell.fg == warning;
                }
                text.push('\n');
            }

            assert!(
                text.contains("[Pasted ~3 lines]"),
                "paste summary missing from rendered prompt:\n{text}"
            );
            assert!(
                text.contains("@src/main.rs"),
                "file reference missing from rendered prompt:\n{text}"
            );
            assert!(warning_bg, "paste summary must use the warning background");
            assert!(warning_fg, "file reference must use the warning foreground");
        });
    }

    #[test]
    fn wrap_prompt_input_treats_crlf_and_cr_as_line_breaks() {
        let wrapped = wrap_prompt_input("alpha\r\nbeta\rgamma\ndelta", 40);
        assert_eq!(
            wrapped.lines,
            vec![
                "alpha".to_string(),
                "beta".to_string(),
                "gamma".to_string(),
                "delta".to_string()
            ]
        );
    }

    #[test]
    fn wrap_prompt_input_never_exceeds_width_for_whitespace_runs() {
        let width = 45u16;
        for input in [" ".repeat(200), format!("{}word", " ".repeat(60))] {
            let wrapped = wrap_prompt_input(&input, width);
            for line in &wrapped.lines {
                assert!(
                    prompt_text_width(line) <= usize::from(width),
                    "line {:?} exceeds inner width {width}",
                    line
                );
            }
        }
    }

    #[test]
    fn rendered_paste_with_crlf_stays_inside_the_box() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        with_isolated_prompt(|mut prompt| {
            prompt.insert_text("alpha\r\nbeta\r\ngamma\tdelta");
            let width = 40u16;
            let height = prompt.desired_height(width);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
            terminal
                .draw(|frame| prompt.render(frame, frame.size()))
                .expect("draw");

            let buffer = terminal.backend().buffer();
            for y in 0..height {
                for x in 0..width {
                    let symbol = buffer.get(x, y).symbol();
                    assert!(
                        !symbol.contains('\r') && !symbol.contains('\t') && !symbol.contains('\n'),
                        "raw control character {symbol:?} rendered at ({x},{y})"
                    );
                }
            }

            let mut text = String::new();
            for y in 0..height {
                for x in 0..width {
                    text.push_str(buffer.get(x, y).symbol());
                }
                text.push('\n');
            }
            assert!(
                text.contains("alpha"),
                "first pasted line visible in:\n{text}"
            );
            assert!(
                text.contains("beta"),
                "second pasted line visible in:\n{text}"
            );
            assert!(
                text.contains("gamma"),
                "third pasted line visible in:\n{text}"
            );
        });
    }
}

fn prompt_state_dir() -> PathBuf {
    let base = std::env::var("OPENCODE_STATE_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);
    if let Some(base) = base {
        let _ = std::fs::create_dir_all(&base);
        return base;
    }
    #[cfg(test)]
    let base = std::env::temp_dir().join("opencode-tui-test-state");
    #[cfg(not(test))]
    let base = dirs::state_dir()
        .map(|d| d.join("opencode"))
        .or_else(|| dirs::home_dir().map(|home| home.join(".local").join("state").join("opencode")))
        .unwrap_or_else(|| std::env::temp_dir().join("opencode"));
    let _ = std::fs::create_dir_all(&base);
    base
}

fn encode_history(entries: &[HistoryEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        if let Ok(line) = serde_json::to_string(entry) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

fn parse_history_jsonl(text: &str) -> Vec<HistoryEntry> {
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            serde_json::from_str::<HistoryEntry>(trimmed).ok()
        })
        .collect()
}

fn trim_history_entries(entries: &mut Vec<HistoryEntry>) {
    if entries.len() > MAX_HISTORY_ENTRIES {
        let overflow = entries.len() - MAX_HISTORY_ENTRIES;
        entries.drain(0..overflow);
    }
}

fn load_history(path: &PathBuf, legacy_path: &PathBuf) -> Vec<HistoryEntry> {
    if let Ok(content) = std::fs::read_to_string(path) {
        let mut entries = parse_history_jsonl(&content);
        trim_history_entries(&mut entries);
        let canonical = encode_history(&entries);
        if canonical != content && (!entries.is_empty() || !content.is_empty()) {
            store_history(path, &entries);
        }
        return entries;
    }
    if let Ok(content) = std::fs::read_to_string(legacy_path) {
        if let Ok(store) = serde_json::from_str::<LegacyHistoryStore>(&content) {
            let mut entries = store
                .entries
                .into_iter()
                .map(|input| HistoryEntry {
                    input,
                    parts: Vec::new(),
                    mode: Some("normal".to_string()),
                })
                .collect::<Vec<_>>();
            trim_history_entries(&mut entries);
            store_history(path, &entries);
            return entries;
        }
    }
    Vec::new()
}

fn load_frecency(path: &PathBuf) -> HashMap<String, FrecencyEntry> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<FrecencyStore>(&s).ok())
        .map(|store| store.entries)
        .unwrap_or_default()
}

fn load_stash(path: &PathBuf) -> Vec<PromptStashEntry> {
    let store = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<StashStore>(&s).ok())
        .unwrap_or_default();
    let mut entries = store.entries;
    if entries.len() > MAX_STASH_ENTRIES {
        let overflow = entries.len() - MAX_STASH_ENTRIES;
        entries.drain(0..overflow);
    }
    entries
}

fn store_history(path: &PathBuf, entries: &[HistoryEntry]) {
    let _ = std::fs::write(path, encode_history(entries));
}

fn append_history_entry(path: &PathBuf, entry: &HistoryEntry) -> std::io::Result<()> {
    use std::io::Write;
    let line = serde_json::to_string(entry)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")
}

fn store_frecency(path: &PathBuf, entries: &HashMap<String, FrecencyEntry>) {
    let payload = FrecencyStore {
        entries: entries.clone(),
    };
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = std::fs::write(path, json);
    }
}

fn store_stash(path: &PathBuf, entries: &[PromptStashEntry]) {
    let payload = StashStore {
        entries: entries.to_vec(),
    };
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = std::fs::write(path, json);
    }
}

/// Extract a `#line` or `#line-line` range suffix from a file path reference.
/// Returns the base path and an optional (start, optional_end) line range.
fn extract_line_range(input: &str) -> (&str, Option<(usize, Option<usize>)>) {
    if let Some(hash_idx) = input.rfind('#') {
        let base = &input[..hash_idx];
        let range_str = &input[hash_idx + 1..];
        if let Some(dash_idx) = range_str.find('-') {
            let start = range_str[..dash_idx].parse().ok();
            let end = range_str[dash_idx + 1..].parse().ok();
            if let Some(s) = start {
                return (base, Some((s, end)));
            }
        } else if let Ok(line) = range_str.parse::<usize>() {
            return (base, Some((line, None)));
        }
    }
    (input, None)
}
