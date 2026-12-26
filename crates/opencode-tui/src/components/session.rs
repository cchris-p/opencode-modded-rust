use chrono::Utc;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use unicode_width::UnicodeWidthChar;
use unicode_width::UnicodeWidthStr;

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState},
    Frame,
};

use super::message_palette;
use super::sidebar::SidebarState;
use crate::components::{Prompt, Sidebar};
use crate::context::{
    AppContext, Message, MessagePart, MessageRole, SessionStatus, SidebarMode, TranscriptLoadKind,
};
use crate::ui::{session_title_display, workspace_location_label, CopyRow};

const SIDEBAR_WIDTH: u16 = 42;
const HEADER_NARROW_THRESHOLD: u16 = 80;
const MOUSE_SCROLL_LINES: usize = 3;
const MESSAGE_BLOCK_RIGHT_PADDING: usize = 1;
const SIDEBAR_CLOSE_BUTTON_WIDTH: u16 = 3;
const SIDEBAR_OPEN_BUTTON_WIDTH: u16 = 3;

/// Test-only counter used to prove that per-frame layout is bounded by the
/// render window instead of growing with the session history.
#[cfg(test)]
static LAYOUT_RENDERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct ThinkingToggleHit {
    start_line: usize,
    end_line: usize,
    reasoning_id: String,
}

/// Click target for a concealed code block nested inside a reasoning body.
struct ThinkingCodeToggleHit {
    start_line: usize,
    end_line: usize,
    code_id: String,
}

struct ToolToggleHit {
    line_index: usize,
    tool_id: String,
}

/// Click target for the `Session compacted` disclosure header/footer.
#[derive(Debug)]
struct CompactionToggleHit {
    start_line: usize,
    end_line: usize,
    compaction_id: String,
}

/// Cached per-message layout height. Only the line *count* is retained, not the
/// rendered lines, so a long session does not keep a second copy of the whole
/// transcript in memory. `sig` covers every input that can change the height.
#[derive(Clone, Copy)]
struct CachedMessageLayout {
    sig: u64,
    height: usize,
}

/// The rendered lines for a single message plus toggle hit indices that are
/// relative to the start of `lines`.
#[derive(Default)]
struct RenderedBody {
    lines: Vec<Line<'static>>,
    copy_rows: Vec<CopyRow>,
    thinking_hits: Vec<ThinkingToggleHit>,
    thinking_code_hits: Vec<ThinkingCodeToggleHit>,
    tool_hits: Vec<ToolToggleHit>,
    compaction_hits: Vec<CompactionToggleHit>,
}

/// Everything a single message needs to be laid out, borrowed for one frame.
struct MessageRenderCtx<'a> {
    messages: &'a [Message],
    focused_message: Option<&'a str>,
    hovered_message: Option<&'a str>,
    last_assistant_idx: Option<usize>,
    pending_assistant_idx: Option<usize>,
    theme: &'a crate::theme::Theme,
    user_bg: Color,
    assistant_bg: Color,
    thinking_bg: Color,
    assistant_border: Color,
    thinking_border: Color,
    show_thinking: bool,
    show_timestamps: bool,
    show_tool_calls: bool,
    show_tool_details: bool,
    show_terminal_output: bool,
    semantic_hl: bool,
    collapsed_reasoning: &'a HashSet<String>,
    expanded_reasoning_code: &'a HashSet<String>,
    expanded_tool_calls: &'a HashSet<String>,
    expanded_compactions: &'a HashSet<String>,
    keybind: &'a crate::context::KeybindRegistry,
    include_background_subagents: bool,
    content_width: usize,
    context_window: u64,
    activity_frame: usize,
    animations_enabled: bool,
    session_active: bool,
    awaiting_input: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollEdgeRequest {
    Older,
    Newer,
}

#[derive(Clone, Debug)]
pub enum PendingScroll {
    Top,
    Bottom,
    Message(String),
}

pub struct SessionView {
    context: Arc<AppContext>,
    session_id: String,
    scroll_offset: usize,
    rendered_line_count: usize,
    messages_viewport_height: usize,
    collapsed_reasoning: HashSet<String>,
    expanded_reasoning_code: HashSet<String>,
    thinking_toggle_hits: Vec<ThinkingToggleHit>,
    thinking_code_toggle_hits: Vec<ThinkingCodeToggleHit>,
    expanded_tool_calls: HashSet<String>,
    tool_toggle_hits: Vec<ToolToggleHit>,
    expanded_compactions: HashSet<String>,
    compaction_toggle_hits: Vec<CompactionToggleHit>,
    last_messages_area: Option<Rect>,
    /// When true, the transcript does not snap back to the newest line while a
    /// selection drag is active (FEAT-072 auto-scroll).
    follow_suspended: bool,
    /// Message under the last plain transcript click (not a tool/thinking
    /// toggle). The app consumes this on mouse-up to open Message Actions, but
    /// only when the pointer did not become a drag selection.
    pending_message_click: Option<String>,
    /// Most recently clicked or jumped-to message, used by the keyboard action
    /// path (`/actions`) when it needs a focused message and for selected-message
    /// styling.
    focused_message: Option<String>,
    /// Message currently under the mouse pointer (for hover styling).
    hovered_message: Option<String>,
    /// Absolute transcript line at which the current `line_to_message` Vec
    /// begins. `line_to_message` is window-relative, so a click that resolves an
    /// absolute line must subtract this before indexing.
    window_start_line: usize,
    line_to_message: Vec<Option<String>>,
    copy_rows: HashMap<usize, CopyRow>,
    layout_cache: HashMap<String, CachedMessageLayout>,
    sidebar_state: SidebarState,
    sidebar_close_button_area: Option<Rect>,
    sidebar_open_button_area: Option<Rect>,
    /// User scroll hit a page edge; App turns this into a paged load.
    scroll_edge_request: Option<ScrollEdgeRequest>,
    /// Anchor to apply once the next page's line heights are measured.
    pending_scroll: Option<PendingScroll>,
}

impl SessionView {
    pub fn new(context: Arc<AppContext>, session_id: String) -> Self {
        Self {
            context,
            session_id,
            scroll_offset: 0,
            rendered_line_count: 0,
            messages_viewport_height: 0,
            collapsed_reasoning: HashSet::new(),
            expanded_reasoning_code: HashSet::new(),
            thinking_toggle_hits: Vec::new(),
            thinking_code_toggle_hits: Vec::new(),
            expanded_tool_calls: HashSet::new(),
            tool_toggle_hits: Vec::new(),
            expanded_compactions: HashSet::new(),
            compaction_toggle_hits: Vec::new(),
            last_messages_area: None,
            follow_suspended: false,
            pending_message_click: None,
            focused_message: None,
            hovered_message: None,
            window_start_line: 0,
            line_to_message: Vec::new(),
            copy_rows: HashMap::new(),
            layout_cache: HashMap::new(),
            sidebar_state: SidebarState::default(),
            sidebar_close_button_area: None,
            sidebar_open_button_area: None,
            scroll_edge_request: None,
            pending_scroll: None,
        }
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, prompt: &Prompt) -> Option<Rect> {
        let show_sidebar = *self.context.show_sidebar.read();
        let sidebar_mode = self.context.sidebar_mode.read().clone();
        // Determine effective sidebar visibility (overlay on all widths)
        let effective_show = match sidebar_mode {
            SidebarMode::Auto => show_sidebar,
            SidebarMode::Show => show_sidebar,
            SidebarMode::Hide => false,
        };

        // Always render main content full-width; sidebar floats above it.
        if effective_show {
            self.sidebar_open_button_area = None;
            let prompt_area = self.render_main(frame, area, prompt);
            self.render_sidebar_overlay(frame, area);
            prompt_area
        } else {
            self.sidebar_state.reset_hidden();
            self.sidebar_close_button_area = None;
            let prompt_area = self.render_main(frame, area, prompt);
            self.render_sidebar_open_button(frame, area);
            prompt_area
        }
    }

    fn render_sidebar_overlay(&mut self, frame: &mut Frame, area: Rect) {
        let theme = self.context.theme.read();
        let sidebar = Sidebar::new(self.context.clone(), self.session_id.clone());

        // Overlay on the right portion of the screen
        let overlay_width = SIDEBAR_WIDTH.min(area.width);
        let sidebar_area = Rect {
            x: area.x + area.width.saturating_sub(overlay_width),
            y: area.y,
            width: overlay_width,
            height: area.height,
        };

        let overlay_tint = tint_sidebar_overlay(theme.background_menu, theme.primary);

        // Render a subtle underlay just for the sidebar area.
        let underlay = Block::default().style(Style::default().bg(overlay_tint));
        frame.render_widget(underlay, sidebar_area);

        self.sidebar_close_button_area = Some(Rect {
            x: sidebar_area.x.saturating_add(
                sidebar_area
                    .width
                    .saturating_sub(SIDEBAR_CLOSE_BUTTON_WIDTH),
            ),
            y: sidebar_area.y,
            width: SIDEBAR_CLOSE_BUTTON_WIDTH.min(sidebar_area.width),
            height: 1,
        });

        sidebar.render(frame, sidebar_area, &mut self.sidebar_state, true);
        if let Some(close_area) = self.sidebar_close_button_area {
            let close = Paragraph::new("✕")
                .style(Style::default().fg(theme.text).bg(overlay_tint))
                .alignment(ratatui::layout::Alignment::Center);
            frame.render_widget(close, close_area);
        }
    }

    fn render_sidebar_open_button(&mut self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            self.sidebar_open_button_area = None;
            return;
        }
        let theme = self.context.theme.read();
        let button = Rect {
            x: area
                .x
                .saturating_add(area.width.saturating_sub(SIDEBAR_OPEN_BUTTON_WIDTH)),
            y: area
                .y
                .saturating_add(1)
                .min(area.y + area.height.saturating_sub(1)),
            width: SIDEBAR_OPEN_BUTTON_WIDTH.min(area.width),
            height: 1,
        };
        self.sidebar_open_button_area = Some(button);
        let glyph = Paragraph::new("☰")
            .style(
                Style::default()
                    .fg(theme.primary)
                    .bg(theme.background_element)
                    .add_modifier(Modifier::BOLD),
            )
            .alignment(ratatui::layout::Alignment::Center);
        frame.render_widget(glyph, button);
    }

    fn render_main(&mut self, frame: &mut Frame, area: Rect, prompt: &Prompt) -> Option<Rect> {
        // Apply breathing boundary padding
        let area = Rect {
            x: area.x + 2,
            y: area.y + 1,
            width: area.width.saturating_sub(4),
            height: area.height.saturating_sub(2),
        };
        if area.width == 0 || area.height == 0 {
            return None;
        }

        let show_header = {
            let user_pref = *self.context.show_header.read();
            if !user_pref {
                false
            } else {
                true
            }
        };
        let header_height = if show_header {
            if area.width < HEADER_NARROW_THRESHOLD {
                3u16
            } else {
                2u16
            }
        } else {
            0u16
        };
        // Child sessions get a subagent footer (label, position, Parent/Prev/Next).
        // Root sessions keep the general footer disabled, matching current behavior.
        let is_subagent_session = {
            let session_ctx = self.context.session.read();
            session_ctx
                .sessions
                .get(&self.session_id)
                .is_some_and(|session| session.parent_id.is_some())
        };
        let session_footer_height = if is_subagent_session { 1u16 } else { 0u16 };
        let desired_prompt_height = prompt.desired_height(area.width).max(3);
        let total_height = area.height;
        let available_after_header = total_height.saturating_sub(header_height);
        let available_after_header_footer =
            available_after_header.saturating_sub(session_footer_height);
        let prompt_hidden = *self.context.prompt_hidden.read();
        let show_prompt = !prompt_hidden;
        let prompt_height = if show_prompt {
            desired_prompt_height.min(available_after_header_footer)
        } else {
            0
        };

        let layout = if !show_prompt {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(header_height),
                    Constraint::Min(0),
                    Constraint::Length(session_footer_height.min(available_after_header)),
                    Constraint::Length(0),
                    Constraint::Length(0),
                ])
                .split(area)
        } else if available_after_header_footer <= prompt_height {
            // Small terminal fallback: keep stable bottom input behavior.
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(header_height),
                    Constraint::Min(0),
                    Constraint::Length(session_footer_height.min(available_after_header)),
                    Constraint::Length(prompt_height.min(available_after_header_footer)),
                    Constraint::Min(0),
                ])
                .split(area)
        } else {
            // Vanilla parity: the prompt stays pinned to the bottom of the
            // content area while the transcript fills the remaining rows above.
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(header_height),
                    Constraint::Min(0),
                    Constraint::Length(session_footer_height.min(available_after_header)),
                    Constraint::Length(prompt_height),
                    Constraint::Length(0),
                ])
                .split(area)
        };

        if show_header && layout[0].height > 0 {
            self.render_header(frame, layout[0]);
        }
        self.render_messages(frame, layout[1], prompt.activity_frame());
        if layout[2].height > 0 {
            self.render_session_footer(frame, layout[2]);
        }
        if show_prompt && layout[3].height > 0 {
            prompt.render(frame, layout[3]);
            Some(layout[3])
        } else {
            None
        }
    }

    fn render_header(&self, frame: &mut Frame, area: Rect) {
        let theme = self.context.theme.read();
        let session_ctx = self.context.session.read();
        let is_narrow = area.width < HEADER_NARROW_THRESHOLD;

        let title = session_ctx
            .sessions
            .get(&self.session_id)
            .map(|s| s.title.as_str())
            .unwrap_or("New Session");
        let display_title = session_title_display(title);

        let messages = session_ctx
            .messages
            .get(&self.session_id)
            .cloned()
            .unwrap_or_default();

        // TS parity: cost only sums assistant messages.
        let total_cost = super::context_usage::total_cost(&messages);
        let usage = {
            let providers = self.context.providers.read();
            let current_model = self.context.current_model.read();
            super::context_usage::context_usage(&messages, &providers, current_model.as_deref())
        };
        let mut readout_parts: Vec<String> = Vec::new();
        if let Some(usage) = usage {
            readout_parts.push(super::context_usage::format_context(&usage));
            if total_cost > 0.0 {
                readout_parts.push(super::context_usage::format_cost(total_cost));
            }
        }
        // FUTURE-PROOFING-018: keep the per-turn throughput readout visible in
        // the session header now that the prompt footer shows the session id.
        if let Some(tok_s) = super::context_usage::last_tok_per_s(&messages) {
            if tok_s >= 0.05 {
                readout_parts.push(format!("{:.1} tok/s", tok_s));
            }
        }
        let context_and_cost = if readout_parts.is_empty() {
            None
        } else {
            Some(readout_parts.join(" · "))
        };

        let content = if is_narrow {
            let mut lines = vec![Line::from(vec![Span::styled(
                format!(" {}", display_title),
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            )])];
            if let Some(info) = context_and_cost {
                lines.push(Line::from(Span::styled(
                    format!(" {}", info),
                    Style::default().fg(theme.text_muted),
                )));
            }
            lines
        } else {
            let title_span = Span::styled(
                format!(" {}", display_title),
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            );

            let mut title_line_spans = vec![title_span];
            if let Some(right_text) = context_and_cost {
                let right_text_len = right_text.len();
                let available = area.width as usize;
                let title_display_len = display_title.len() + 1; // leading space
                if available > title_display_len + right_text_len + 2 {
                    let padding = available.saturating_sub(title_display_len + right_text_len + 2);
                    title_line_spans.push(Span::raw(" ".repeat(padding)));
                    title_line_spans.push(Span::styled(
                        right_text,
                        Style::default().fg(theme.text_muted),
                    ));
                    title_line_spans.push(Span::raw(" "));
                }
            }
            vec![Line::from(title_line_spans)]
        };

        let paragraph = Paragraph::new(content)
            .block(
                Block::default()
                    .borders(Borders::LEFT)
                    .border_style(Style::default().fg(theme.border)),
            )
            .style(Style::default().bg(theme.background_panel));

        frame.render_widget(paragraph, area);
    }

    /// Footer for child (subagent) sessions: agent label, sibling position, and
    /// Parent/Prev/Next affordances. Returns false for root sessions so the
    /// caller can fall back to the general footer.
    fn render_subagent_footer(&self, frame: &mut Frame, area: Rect) -> bool {
        let theme = self.context.theme.read().clone();
        let session_ctx = self.context.session.read();
        let Some(session) = session_ctx.sessions.get(&self.session_id) else {
            return false;
        };
        let Some(parent_id) = session.parent_id.clone() else {
            return false;
        };

        // Siblings sorted by creation time ascending, matching the reference
        // `SubagentFooter` position calculation.
        let mut siblings: Vec<&crate::context::Session> = session_ctx
            .sessions
            .values()
            .filter(|candidate| candidate.parent_id.as_deref() == Some(parent_id.as_str()))
            .collect();
        siblings.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let total = siblings.len();
        let index = siblings
            .iter()
            .position(|candidate| candidate.id == self.session_id)
            .map(|position| position + 1)
            .unwrap_or(1);

        let label = subagent_label(&session.title);
        let keybind = self.context.keybind.read();

        let mut left = vec![Span::styled(
            label,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )];
        if total > 0 {
            left.push(Span::styled(
                format!(" ({} of {})", index, total),
                Style::default().fg(theme.text_muted),
            ));
        }

        let right = vec![
            Span::styled("Parent ", Style::default().fg(theme.text)),
            Span::styled(
                keybind.print("session_parent"),
                Style::default().fg(theme.text_muted),
            ),
            Span::raw("  "),
            Span::styled("Prev ", Style::default().fg(theme.text)),
            Span::styled(
                keybind.print("session_child_cycle_reverse"),
                Style::default().fg(theme.text_muted),
            ),
            Span::raw("  "),
            Span::styled("Next ", Style::default().fg(theme.text)),
            Span::styled(
                keybind.print("session_child_cycle"),
                Style::default().fg(theme.text_muted),
            ),
        ];

        let left_len: usize = left.iter().map(|span| span.content.len()).sum();
        let right_len: usize = right.iter().map(|span| span.content.len()).sum();
        let available = area.width as usize;
        let mut spans = left;
        if available > left_len + right_len + 1 {
            spans.push(Span::raw(" ".repeat(available - left_len - right_len)));
        } else {
            spans.push(Span::raw(" "));
        }
        spans.extend(right);

        let paragraph =
            Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.background_panel));
        frame.render_widget(paragraph, area);
        true
    }

    fn render_session_footer(&self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        if self.render_subagent_footer(frame, area) {
            return;
        }

        let theme = self.context.theme.read();
        let directory = self.context.directory.read().clone();
        let git_branch = self.context.git_branch.read().clone();
        let mcp_servers = self.context.mcp_servers.read();
        let lsp_status = self.context.lsp_status.read();
        let permission_count = *self.context.pending_permissions.read();
        let has_connected_provider = *self.context.has_connected_provider.read();

        let connected_lsp = lsp_status
            .iter()
            .filter(|s| matches!(s.status, crate::context::LspConnectionStatus::Connected))
            .count();
        let connected_mcp = mcp_servers
            .iter()
            .filter(|s| matches!(s.status, crate::context::McpConnectionStatus::Connected))
            .count();
        let has_mcp_failures = mcp_servers
            .iter()
            .any(|s| matches!(s.status, crate::context::McpConnectionStatus::Failed));
        let has_mcp_registration_needed = mcp_servers.iter().any(|s| {
            matches!(
                s.status,
                crate::context::McpConnectionStatus::NeedsClientRegistration
            )
        });
        let has_mcp_issues = has_mcp_failures || has_mcp_registration_needed;
        let show_connect_hint =
            !has_connected_provider && Utc::now().timestamp().rem_euclid(15) >= 10;

        let mut right_spans = Vec::new();
        if show_connect_hint {
            right_spans.push(Span::styled(
                "Get started ",
                Style::default().fg(theme.text_muted),
            ));
            right_spans.push(Span::styled("/connect", Style::default().fg(theme.primary)));
        } else {
            if permission_count > 0 {
                right_spans.push(Span::styled(
                    format!(
                        "△ {} Permission{}",
                        permission_count,
                        if permission_count == 1 { "" } else { "s" }
                    ),
                    Style::default().fg(theme.warning),
                ));
                right_spans.push(Span::raw("  "));
            }

            right_spans.push(Span::styled(
                format!("• {} LSP", connected_lsp),
                Style::default().fg(if connected_lsp > 0 {
                    theme.success
                } else {
                    theme.text_muted
                }),
            ));
            right_spans.push(Span::raw("  "));

            if connected_mcp > 0 || has_mcp_issues {
                let mcp_color = if has_mcp_failures {
                    theme.error
                } else if has_mcp_registration_needed {
                    theme.warning
                } else {
                    theme.success
                };
                right_spans.push(Span::styled(
                    format!("⊙ {} MCP", connected_mcp),
                    Style::default().fg(mcp_color),
                ));
                right_spans.push(Span::raw("  "));
            }

            right_spans.push(Span::styled(
                "/status",
                Style::default().fg(theme.text_muted),
            ));
        }

        let right_text_len: usize = right_spans.iter().map(|s| s.content.len()).sum();
        let location = workspace_location_label(&directory, git_branch.as_deref());
        let dir_len = location.len();
        let available = area.width as usize;
        let mut line_spans = vec![Span::styled(
            location,
            Style::default().fg(theme.text_muted),
        )];
        if available > dir_len + right_text_len + 1 {
            line_spans.push(Span::raw(" ".repeat(available - dir_len - right_text_len)));
        } else {
            line_spans.push(Span::raw(" "));
        }
        line_spans.extend(right_spans);

        let paragraph =
            Paragraph::new(Line::from(line_spans)).style(Style::default().bg(theme.background));
        frame.render_widget(paragraph, area);
    }

    /// Render the messages pane.
    fn render_messages(&mut self, frame: &mut Frame, area: Rect, activity_frame: usize) {
        if area.height == 0 || area.width == 0 {
            self.last_messages_area = None;
            self.rendered_line_count = 0;
            self.messages_viewport_height = 0;
            self.thinking_toggle_hits.clear();
            self.tool_toggle_hits.clear();
            self.compaction_toggle_hits.clear();
            self.line_to_message.clear();
            return;
        }

        let was_near_bottom = !self.follow_suspended && self.is_near_bottom(2);
        let theme = self.context.theme.read();
        let user_bg = message_palette::user_message_bg(&theme);
        let assistant_bg = message_palette::assistant_message_bg(&theme);
        let thinking_bg = message_palette::thinking_message_bg(&theme);
        let assistant_border = message_palette::assistant_border_color(&theme);
        let thinking_border = message_palette::thinking_border_color(&theme);
        let show_scrollbar = *self.context.show_scrollbar.read() && area.width > 3;
        let messages_area = if show_scrollbar {
            Rect {
                x: area.x,
                y: area.y,
                width: area.width.saturating_sub(1),
                height: area.height,
            }
        } else {
            area
        };
        let scrollbar_area = show_scrollbar.then_some(Rect {
            x: area.x + area.width.saturating_sub(1),
            y: area.y,
            width: 1,
            height: area.height,
        });
        self.last_messages_area = Some(messages_area);
        let content_width = usize::from(messages_area.width.saturating_sub(1));
        let show_thinking = *self.context.show_thinking.read();
        let show_timestamps = *self.context.show_timestamps.read();
        let show_tool_calls = *self.context.show_tool_calls.read();
        let show_tool_details = *self.context.show_tool_details.read();
        let show_terminal_output = *self.context.show_terminal_output.read();
        let semantic_hl = *self.context.semantic_highlight.read();
        let include_background_subagents = self.context.experimental_background_subagents();
        let animations_enabled = *self.context.animations_enabled.read();
        let keybind = self.context.keybind.read();
        let context_window = {
            let providers = self.context.providers.read();
            let current_model = self.context.current_model.read();
            super::context_usage::model_context_limit(&providers, current_model.as_deref())
        };

        let session_ctx = self.context.session.read();
        let session_active = !matches!(session_ctx.status(&self.session_id), SessionStatus::Idle);
        let awaiting_input = self.context.awaiting_input();
        let empty_messages: Vec<Message> = Vec::new();
        let messages = session_ctx
            .messages
            .get(&self.session_id)
            .unwrap_or(&empty_messages);
        let last_assistant_idx = messages
            .iter()
            .rposition(|m| matches!(m.role, MessageRole::Assistant));
        let pending_assistant_idx = compute_pending_assistant_idx(messages);

        let mut globals_hasher = DefaultHasher::new();
        content_width.hash(&mut globals_hasher);
        show_thinking.hash(&mut globals_hasher);
        show_timestamps.hash(&mut globals_hasher);
        show_tool_calls.hash(&mut globals_hasher);
        show_tool_details.hash(&mut globals_hasher);
        show_terminal_output.hash(&mut globals_hasher);
        semantic_hl.hash(&mut globals_hasher);
        include_background_subagents.hash(&mut globals_hasher);
        awaiting_input.hash(&mut globals_hasher);
        last_assistant_idx.hash(&mut globals_hasher);
        pending_assistant_idx.hash(&mut globals_hasher);
        context_window.hash(&mut globals_hasher);
        toggle_state_hash(
            &self.collapsed_reasoning,
            &self.expanded_tool_calls,
            &self.expanded_reasoning_code,
            &self.expanded_compactions,
        )
        .hash(&mut globals_hasher);
        keybind
            .leader_chord("session_child_first")
            .hash(&mut globals_hasher);
        let globals_hash = globals_hasher.finish();

        let ctx = MessageRenderCtx {
            messages,
            focused_message: self.focused_message.as_deref(),
            hovered_message: self.hovered_message.as_deref(),
            last_assistant_idx,
            pending_assistant_idx,
            theme: &theme,
            user_bg,
            assistant_bg,
            thinking_bg,
            assistant_border,
            thinking_border,
            show_thinking,
            show_timestamps,
            show_tool_calls,
            show_tool_details,
            show_terminal_output,
            semantic_hl,
            collapsed_reasoning: &self.collapsed_reasoning,
            expanded_reasoning_code: &self.expanded_reasoning_code,
            expanded_tool_calls: &self.expanded_tool_calls,
            expanded_compactions: &self.expanded_compactions,
            keybind: &keybind,
            include_background_subagents,
            content_width,
            context_window,
            activity_frame,
            animations_enabled,
            session_active,
            awaiting_input,
        };
        // Queued messages keep their natural transcript order (below the live
        // assistant turn, including its thinking block) and rely on the
        // explicit `queued` marker for the QUEUED badge.
        let order = render_order(messages);

        // Pass 1: ensure every message has a valid cached height. Only messages
        // whose rendering inputs changed are laid out here; the rest reuse the
        // cached line count. This is what keeps per-frame layout bounded.
        let mut heights: Vec<usize> = Vec::with_capacity(messages.len());
        for (idx, msg) in messages.iter().enumerate() {
            let sig = message_sig(&ctx, msg, idx, globals_hash);
            let height = match self.layout_cache.get(&msg.id) {
                Some(cached) if cached.sig == sig => cached.height,
                _ => {
                    let body = render_message_body(&ctx, msg, idx);
                    let height = body.lines.len();
                    self.layout_cache
                        .insert(msg.id.clone(), CachedMessageLayout { sig, height });
                    height
                }
            };
            heights.push(height);
        }
        if self.layout_cache.len() > messages.len() {
            let live: HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
            self.layout_cache.retain(|id, _| live.contains(id.as_str()));
        }

        // Virtual whole-session line total so scroll, follow and scrollbar keep
        // whole-session semantics even though only a window is laid out.
        let mut total_lines = 0usize;
        for (pos, &idx) in order.iter().enumerate() {
            total_lines += ordered_spacing(messages, &order, pos) + heights[idx];
        }
        self.rendered_line_count = total_lines;
        self.messages_viewport_height = usize::from(messages_area.height);

        let max_scroll = self.max_scroll_offset();
        if was_near_bottom || self.scroll_offset > max_scroll {
            self.scroll_offset = max_scroll;
        }
        let mut pending_focus: Option<String> = None;
        if let Some(pending) = self.pending_scroll.take() {
            self.scroll_offset = match pending {
                PendingScroll::Top => 0,
                PendingScroll::Bottom => max_scroll,
                PendingScroll::Message(target_id) => {
                    let mut line = 0usize;
                    let mut found = None;
                    for (pos, &idx) in order.iter().enumerate() {
                        let spacing = ordered_spacing(messages, &order, pos);
                        if messages[idx].id == target_id {
                            found = Some(line + spacing);
                            break;
                        }
                        line += spacing + heights[idx];
                    }
                    if let Some(line) = found {
                        pending_focus = Some(target_id);
                        line.min(max_scroll)
                    } else {
                        self.scroll_offset.min(max_scroll)
                    }
                }
            };
        }

        // Bounded render window around the viewport (plus overscan) so the
        // Paragraph only ever wraps window-relative lines.
        let viewport = usize::from(messages_area.height);
        let overscan = viewport.max(1);
        let window_start = self.scroll_offset.saturating_sub(overscan);
        let window_end = self
            .scroll_offset
            .saturating_add(viewport)
            .saturating_add(overscan);

        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut line_is_queued: Vec<bool> = Vec::new();
        let mut copy_rows: Vec<CopyRow> = Vec::new();
        let mut line_to_message: Vec<Option<String>> = Vec::new();
        let mut thinking_hits: Vec<ThinkingToggleHit> = Vec::new();
        let mut thinking_code_hits: Vec<ThinkingCodeToggleHit> = Vec::new();
        let mut tool_hits: Vec<ToolToggleHit> = Vec::new();
        let mut compaction_hits: Vec<CompactionToggleHit> = Vec::new();
        let mut window_start_line = 0usize;
        let mut started = false;
        let mut cursor = 0usize;

        for (pos, &idx) in order.iter().enumerate() {
            let msg = &messages[idx];
            let spacing = ordered_spacing(messages, &order, pos);
            if spacing > 0 {
                if cursor < window_end && cursor + spacing > window_start {
                    if !started {
                        window_start_line = cursor;
                        started = true;
                    }
                    push_spacing_lines(&mut lines, &mut line_to_message, spacing);
                    line_is_queued.resize(lines.len(), false);
                    copy_rows.resize(lines.len(), CopyRow::Normal);
                }
                cursor += spacing;
            }
            let body_end = cursor + heights[idx];
            if cursor < window_end && body_end > window_start {
                if !started {
                    window_start_line = cursor;
                    started = true;
                }
                let mut body = render_message_body(&ctx, msg, idx);
                let base = window_start_line + lines.len();
                for hit in &body.thinking_hits {
                    thinking_hits.push(ThinkingToggleHit {
                        start_line: base + hit.start_line,
                        end_line: base + hit.end_line,
                        reasoning_id: hit.reasoning_id.clone(),
                    });
                }
                for hit in &body.thinking_code_hits {
                    thinking_code_hits.push(ThinkingCodeToggleHit {
                        start_line: base + hit.start_line,
                        end_line: base + hit.end_line,
                        code_id: hit.code_id.clone(),
                    });
                }
                for hit in &body.tool_hits {
                    tool_hits.push(ToolToggleHit {
                        line_index: base + hit.line_index,
                        tool_id: hit.tool_id.clone(),
                    });
                }
                for hit in &body.compaction_hits {
                    compaction_hits.push(CompactionToggleHit {
                        start_line: base + hit.start_line,
                        end_line: base + hit.end_line,
                        compaction_id: hit.compaction_id.clone(),
                    });
                }
                let body_start = lines.len();
                let body_len = body.lines.len();
                let body_is_queued = is_queue_message(msg, idx, ctx.pending_assistant_idx);
                let body_copy_rows = std::mem::take(&mut body.copy_rows);
                append_message_lines(
                    &mut lines,
                    &mut line_to_message,
                    &msg.id,
                    std::mem::take(&mut body.lines),
                );
                line_is_queued.resize(lines.len(), body_is_queued);
                copy_rows.resize(lines.len(), CopyRow::Normal);
                if body_copy_rows.len() == body_len {
                    copy_rows[body_start..body_start + body_len].clone_from_slice(&body_copy_rows);
                }
            }
            cursor = body_end;
        }

        if let Some(id) = pending_focus {
            self.focused_message = Some(id);
        }
        // A selected message paints an orange bar at its left frame. Derive the
        // per-line flag from the same message mapping the click/hover paths use,
        // so the bar always marks the message Message Actions will act on.
        let selected_id = self.focused_message.as_deref();
        let line_is_selected: Vec<bool> = line_to_message
            .iter()
            .map(|id| match (id.as_deref(), selected_id) {
                (Some(message), Some(selected)) => message == selected,
                _ => false,
            })
            .collect();

        self.line_to_message = line_to_message;
        self.thinking_toggle_hits = thinking_hits;
        self.thinking_code_toggle_hits = thinking_code_hits;
        self.tool_toggle_hits = tool_hits;
        self.compaction_toggle_hits = compaction_hits;
        self.copy_rows.clear();
        if !started {
            window_start_line = self.scroll_offset;
        }
        self.window_start_line = window_start_line;
        for (idx, row) in copy_rows.into_iter().enumerate() {
            self.copy_rows.insert(window_start_line + idx, row);
        }

        let window_scroll = self
            .scroll_offset
            .saturating_sub(window_start_line)
            .min(u16::MAX as usize) as u16;
        // Paint the transcript's left frame as part of each line instead of a
        // block border. A queued/selected line's frame cell is the orange strip
        // itself, so it starts at the same column as the prompt input box border.
        let window_lines = paint_left_frame(lines, &line_is_queued, &line_is_selected, &theme);
        // Keep the frame continuous through any empty rows below the content
        // window, matching the previous block-border behavior.
        frame.render_widget(
            Block::default()
                .borders(Borders::LEFT)
                .border_style(Style::default().fg(theme.border)),
            messages_area,
        );
        let paragraph = Paragraph::new(window_lines)
            .style(Style::default().bg(theme.background_panel))
            .scroll((window_scroll, 0));

        frame.render_widget(paragraph, messages_area);
        if let Some(window) = session_ctx.transcript_window(&self.session_id) {
            if let Some(loading) = window.loading {
                let (label, at_top) = match loading {
                    TranscriptLoadKind::Initial => (" Loading conversation… ", true),
                    TranscriptLoadKind::Older => (" Loading older messages… ", true),
                    TranscriptLoadKind::Newer => (" Loading newer messages… ", false),
                    TranscriptLoadKind::Jump => (" Loading message… ", true),
                };
                let y = if at_top {
                    messages_area.y
                } else {
                    messages_area
                        .y
                        .saturating_add(messages_area.height.saturating_sub(1))
                };
                let indicator = Rect {
                    x: messages_area.x.saturating_add(1),
                    y,
                    width: messages_area
                        .width
                        .saturating_sub(2)
                        .min(label.chars().count() as u16 + 2),
                    height: 1,
                };
                if indicator.width > 0 && indicator.height > 0 {
                    frame.render_widget(
                        Paragraph::new(label).style(
                            Style::default()
                                .fg(theme.primary)
                                .bg(theme.background_element)
                                .add_modifier(Modifier::BOLD),
                        ),
                        indicator,
                    );
                }
            } else if let Some(error) = window.error.as_deref() {
                let raw = format!(" Load failed: {}", error);
                let max_chars = usize::from(messages_area.width.saturating_sub(2)).max(1);
                let label: String = raw.chars().take(max_chars).collect();
                let indicator = Rect {
                    x: messages_area.x.saturating_add(1),
                    y: messages_area.y,
                    width: messages_area
                        .width
                        .saturating_sub(2)
                        .min(label.chars().count() as u16 + 2),
                    height: 1,
                };
                if indicator.width > 0 && indicator.height > 0 {
                    frame.render_widget(
                        Paragraph::new(label).style(
                            Style::default()
                                .fg(theme.error)
                                .bg(theme.background_element),
                        ),
                        indicator,
                    );
                }
            }
        }
        if let Some(scroll_area) = scrollbar_area {
            let mut scrollbar_state = ScrollbarState::new(self.rendered_line_count)
                .position(self.scroll_offset)
                .viewport_content_length(self.messages_viewport_height.max(1));
            let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .track_style(Style::default().fg(theme.border_subtle))
                .thumb_symbol("█")
                .thumb_style(Style::default().fg(theme.primary));
            frame.render_stateful_widget(scrollbar, scroll_area, &mut scrollbar_state);
        }
    }

    pub fn handle_click(&mut self, col: u16, row: u16) -> bool {
        let Some(area) = self.last_messages_area else {
            return false;
        };

        let max_x = area.x.saturating_add(area.width);
        let max_y = area.y.saturating_add(area.height);
        if col < area.x || col >= max_x || row < area.y || row >= max_y {
            return false;
        }

        let line_index = self.scroll_offset + usize::from(row.saturating_sub(area.y));
        if line_index >= self.rendered_line_count {
            return false;
        }

        if let Some(compaction_id) = self
            .compaction_toggle_hits
            .iter()
            .find(|hit| hit.start_line <= line_index && line_index <= hit.end_line)
            .map(|hit| hit.compaction_id.clone())
        {
            if !self.expanded_compactions.insert(compaction_id.clone()) {
                self.expanded_compactions.remove(&compaction_id);
            }
            self.pending_message_click = None;
            return true;
        }

        if let Some(tool_id) = self
            .tool_toggle_hits
            .iter()
            .find(|hit| hit.line_index == line_index)
            .map(|hit| hit.tool_id.clone())
        {
            if !self.expanded_tool_calls.insert(tool_id.clone()) {
                self.expanded_tool_calls.remove(&tool_id);
            }
            self.pending_message_click = None;
            return true;
        }

        if let Some(code_id) = self
            .thinking_code_toggle_hits
            .iter()
            .find(|hit| hit.start_line <= line_index && line_index <= hit.end_line)
            .map(|hit| hit.code_id.clone())
        {
            if !self.expanded_reasoning_code.insert(code_id.clone()) {
                self.expanded_reasoning_code.remove(&code_id);
            }
            self.pending_message_click = None;
            return true;
        }

        let reasoning_hit = self
            .thinking_toggle_hits
            .iter()
            .find(|hit| hit.start_line <= line_index && line_index <= hit.end_line)
            .map(|hit| hit.reasoning_id.clone());

        if let Some(reasoning_id) = reasoning_hit {
            // Toggle the explicit collapse membership for this block.
            if !self.collapsed_reasoning.insert(reasoning_id.clone()) {
                self.collapsed_reasoning.remove(&reasoning_id);
            }
            self.pending_message_click = None;
            return true;
        }

        // A plain transcript click lands on a message: remember it so the app
        // can open Message Actions on mouse-up when this was not a drag
        // selection. Non-message rows (spacing, footer chrome) clear the target.
        //
        // `line_index` is absolute, but `line_to_message` is built relative to
        // the render window, so translate into window coordinates first (the
        // same way `copy_rows` and the tool/thinking hit maps are indexed).
        let message_id = line_index
            .checked_sub(self.window_start_line)
            .and_then(|relative| self.line_to_message.get(relative))
            .and_then(|id| id.clone());
        self.focused_message = message_id.clone();
        self.pending_message_click = message_id;
        false
    }

    /// Consume the message targeted by the last plain transcript click.
    pub fn take_pending_message_click(&mut self) -> Option<String> {
        self.pending_message_click.take()
    }

    /// Drop any pending click target (for example after a drag selection).
    pub fn clear_pending_message_click(&mut self) {
        self.pending_message_click = None;
    }

    /// Message most recently clicked or jumped to, for the keyboard action path.
    pub fn focused_message(&self) -> Option<&str> {
        self.focused_message.as_deref()
    }

    /// Message currently under the mouse pointer (hover styling).
    pub fn hovered_message(&self) -> Option<&str> {
        self.hovered_message.as_deref()
    }

    /// Resolve a screen point to the message under it, using the same absolute
    /// -> window mapping as clicks. `None` outside the transcript or on a
    /// non-message row (spacing/footer cron).
    pub fn message_at_screen(&self, col: u16, row: u16) -> Option<String> {
        if !self.is_point_in_messages(col, row) {
            return None;
        }
        let area = self.last_messages_area?;
        let line_index = self.scroll_offset + usize::from(row.saturating_sub(area.y));
        line_index
            .checked_sub(self.window_start_line)
            .and_then(|relative| self.line_to_message.get(relative))
            .and_then(|id| id.clone())
    }

    /// Update the hovered message. Returns true when it changed and the view
    /// must repaint.
    pub fn set_hovered_message(&mut self, message_id: Option<String>) -> bool {
        if self.hovered_message == message_id {
            return false;
        }
        self.hovered_message = message_id;
        true
    }

    pub fn handle_sidebar_click(&mut self, col: u16, row: u16) -> bool {
        if point_in_optional_rect(self.sidebar_open_button_area, col, row) {
            *self.context.show_sidebar.write() = true;
            self.sidebar_open_button_area = None;
            return true;
        }
        if point_in_optional_rect(self.sidebar_close_button_area, col, row) {
            *self.context.show_sidebar.write() = false;
            self.sidebar_close_button_area = None;
            return true;
        }
        self.sidebar_state.handle_click(col, row)
    }

    pub fn is_point_in_sidebar(&self, col: u16, row: u16) -> bool {
        self.sidebar_state.contains_sidebar_point(col, row)
    }

    /// Screen rect of the transcript message pane from the last paint.
    pub fn messages_area(&self) -> Option<Rect> {
        self.last_messages_area
    }

    /// Current transcript scroll offset (top visible content line).
    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// Copy plan for an absolute transcript content line, if it was painted.
    pub fn copy_row(&self, content_line: usize) -> Option<&CopyRow> {
        self.copy_rows.get(&content_line)
    }

    /// True when a screen row is a code-fence frame row. Such rows stay visible
    /// but are deliberately excluded from the selection highlight so the user
    /// can see they will not be copied.
    pub fn is_code_chrome_screen_row(&self, screen_row: u16) -> bool {
        let Some(area) = self.last_messages_area else {
            return false;
        };
        if screen_row < area.y || screen_row >= area.y.saturating_add(area.height) {
            return false;
        }
        let content_line = self.scroll_offset + usize::from(screen_row - area.y);
        self.copy_row(content_line).is_some_and(CopyRow::is_chrome)
    }

    /// Current scroll offset and maximum scroll offset, read-only.
    pub fn scroll_limits(&self) -> (usize, usize) {
        (self.scroll_offset, self.max_scroll_offset())
    }

    /// Suspend or resume snapping to the newest transcript line. Used while a
    /// selection drag is active so edge auto-scroll is not undone.
    pub fn set_follow_suspended(&mut self, suspended: bool) {
        self.follow_suspended = suspended;
    }

    /// True when a screen point is inside the transcript message pane.
    pub fn is_point_in_messages(&self, col: u16, row: u16) -> bool {
        let Some(area) = self.last_messages_area else {
            return false;
        };
        col >= area.x
            && col < area.x.saturating_add(area.width)
            && row >= area.y
            && row < area.y.saturating_add(area.height)
    }

    pub fn scroll_sidebar_up_at(&mut self, col: u16, row: u16) -> bool {
        self.sidebar_state.scroll_up_at(col, row)
    }

    pub fn scroll_sidebar_down_at(&mut self, col: u16, row: u16) -> bool {
        self.sidebar_state.scroll_down_at(col, row)
    }

    /// Return and clear a page-edge request produced by user scrolling.
    pub fn take_scroll_edge_request(&mut self) -> Option<ScrollEdgeRequest> {
        self.scroll_edge_request.take()
    }

    /// Queue an anchor to apply after the next page's layout is measured.
    pub fn set_pending_scroll(&mut self, pending: PendingScroll) {
        self.pending_scroll = Some(pending);
    }

    pub fn scroll_up(&mut self) {
        if self.scroll_offset > 0 {
            self.scroll_offset -= 1;
        } else {
            self.scroll_edge_request = Some(ScrollEdgeRequest::Older);
        }
    }

    pub fn scroll_down(&mut self) {
        let max_scroll = self.max_scroll_offset();
        if self.scroll_offset < max_scroll {
            self.scroll_offset += 1;
        } else {
            self.scroll_edge_request = Some(ScrollEdgeRequest::Newer);
        }
    }

    pub fn scroll_up_by(&mut self, lines: usize) {
        let lines = lines.max(1);
        if lines >= self.scroll_offset {
            self.scroll_offset = 0;
            self.scroll_edge_request = Some(ScrollEdgeRequest::Older);
        } else {
            self.scroll_offset -= lines;
        }
    }

    pub fn scroll_down_by(&mut self, lines: usize) {
        let lines = lines.max(1);
        let max_scroll = self.max_scroll_offset();
        if self.scroll_offset.saturating_add(lines) >= max_scroll {
            self.scroll_offset = max_scroll;
            self.scroll_edge_request = Some(ScrollEdgeRequest::Newer);
        } else {
            self.scroll_offset += lines;
        }
    }

    pub fn scroll_up_mouse(&mut self) {
        self.scroll_up_by(MOUSE_SCROLL_LINES);
    }

    pub fn scroll_down_mouse(&mut self) {
        self.scroll_down_by(MOUSE_SCROLL_LINES);
    }

    pub fn scroll_page_up(&mut self) {
        let step = self.messages_viewport_height.saturating_sub(1).max(1);
        self.scroll_up_by(step);
    }

    pub fn scroll_page_down(&mut self) {
        let step = self.messages_viewport_height.saturating_sub(1).max(1);
        self.scroll_down_by(step);
    }

    /// Jump the transcript to the newest content and resume following so
    /// streamed output stays pinned at the bottom.
    pub fn scroll_to_bottom(&mut self) {
        self.scroll_offset = self.max_scroll_offset();
        self.follow_suspended = false;
    }

    pub fn scroll_to_message(&mut self, message_id: &str) {
        self.focused_message = Some(message_id.to_string());
        if let Some(first_line) = self.message_first_line(message_id) {
            self.scroll_offset = first_line.min(self.max_scroll_offset());
        }
    }

    /// Absolute first line of a message's body, computed from the cached
    /// per-message heights so that a jump to a message outside the current
    /// render window still re-anchors the window on the next frame.
    fn message_first_line(&self, message_id: &str) -> Option<usize> {
        let session_ctx = self.context.session.read();
        let messages = session_ctx.messages.get(&self.session_id)?;
        let order = render_order(messages);
        let pos = order
            .iter()
            .position(|&idx| messages[idx].id == message_id)?;

        let mut total = 0usize;
        for prev_pos in 0..pos {
            let idx = order[prev_pos];
            let msg = &messages[idx];
            total += ordered_spacing(messages, &order, prev_pos);
            total += self
                .layout_cache
                .get(&msg.id)
                .map(|cached| cached.height)
                .unwrap_or(0);
        }
        Some(total + ordered_spacing(messages, &order, pos))
    }

    fn max_scroll_offset(&self) -> usize {
        self.rendered_line_count
            .saturating_sub(self.messages_viewport_height)
    }

    fn is_near_bottom(&self, tolerance_lines: usize) -> bool {
        self.max_scroll_offset().saturating_sub(self.scroll_offset) <= tolerance_lines
    }
}

/// The in-flight assistant turn: the last assistant message that has not
/// completed and follows every completed assistant. A tool-call step is
/// finalized with a `tool-calls` finish reason before its tools run, so callers
/// that need the live turn must also consider the session status.
fn compute_pending_assistant_idx(messages: &[Message]) -> Option<usize> {
    let completed_assistant_idx = messages
        .iter()
        .rposition(|m| matches!(m.role, MessageRole::Assistant) && m.completed_at.is_some());
    messages
        .iter()
        .enumerate()
        .filter(|(idx, m)| {
            matches!(m.role, MessageRole::Assistant)
                && m.completed_at.is_none()
                && completed_assistant_idx.map_or(true, |completed| *idx > completed)
        })
        .map(|(idx, _)| idx)
        .last()
}

/// A user message that is accepted into the session queue but not yet consumed
/// by a run. Prefer the server's explicit `queued` marker; fall back to the
/// legacy position relative to the in-flight assistant for older snapshots.
fn is_queue_message(msg: &Message, idx: usize, pending_assistant_idx: Option<usize>) -> bool {
    matches!(msg.role, MessageRole::User)
        && (msg.queued || pending_assistant_idx.is_some_and(|pending| idx > pending))
}

/// Render order for the transcript. Queued user messages keep their natural
/// transcript position, below the live assistant turn (including its thinking
/// block), and rely on the explicit `queued` marker for the QUEUED badge and
/// the acknowledgement footer. Vanilla renders queued messages in place rather
/// than lifting them above the live turn, so this preserves parity.
fn render_order(messages: &[Message]) -> Vec<usize> {
    (0..messages.len()).collect()
}

fn ordered_spacing(messages: &[Message], order: &[usize], pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let prev_role = &messages[order[pos - 1]].role;
    let role = &messages[order[pos]].role;
    if *prev_role != *role || matches!(role, MessageRole::User) {
        1
    } else {
        0
    }
}

fn role_tag(role: &MessageRole) -> u8 {
    match role {
        MessageRole::User => 0,
        MessageRole::Assistant => 1,
        MessageRole::System => 2,
    }
}

/// Hashes cheap length/metadata fields. Two messages with equal length fields
/// are assumed to render identically for non-mutable (completed) messages.
fn hash_message_len_fields(msg: &Message, h: &mut DefaultHasher) {
    msg.content.len().hash(h);
    msg.parts.len().hash(h);
    for part in &msg.parts {
        match part {
            MessagePart::Text { text } => {
                0u8.hash(h);
                text.len().hash(h);
            }
            MessagePart::Reasoning { text } => {
                1u8.hash(h);
                text.len().hash(h);
            }
            MessagePart::File { path, mime } => {
                2u8.hash(h);
                path.len().hash(h);
                mime.len().hash(h);
            }
            MessagePart::Image { url } => {
                3u8.hash(h);
                url.len().hash(h);
            }
            MessagePart::ToolCall {
                id,
                name,
                arguments,
            } => {
                4u8.hash(h);
                id.len().hash(h);
                name.hash(h);
                arguments.len().hash(h);
            }
            MessagePart::ToolResult {
                id,
                result,
                is_error,
            } => {
                5u8.hash(h);
                id.len().hash(h);
                result.len().hash(h);
                is_error.hash(h);
            }
            MessagePart::Compaction { summary } => {
                6u8.hash(h);
                summary.len().hash(h);
            }
        }
    }
    msg.completed_at.is_some().hash(h);
    msg.finish.hash(h);
    msg.error.as_ref().map(|e| e.len()).hash(h);
    msg.agent.hash(h);
    msg.model.hash(h);
    msg.mode.hash(h);
    msg.tokens.input.hash(h);
    msg.tokens.output.hash(h);
    msg.tokens.reasoning.hash(h);
    msg.tokens.cache_read.hash(h);
    msg.tokens.cache_write.hash(h);
    msg.cost.to_bits().hash(h);
}

/// Full content hash, used for messages that can still mutate in place
/// (in-flight assistants and user messages without a completion timestamp).
fn hash_message_full_content(msg: &Message, h: &mut DefaultHasher) {
    msg.content.hash(h);
    for part in &msg.parts {
        match part {
            MessagePart::Text { text } => {
                0u8.hash(h);
                text.hash(h);
            }
            MessagePart::Reasoning { text } => {
                1u8.hash(h);
                text.hash(h);
            }
            MessagePart::File { path, mime } => {
                2u8.hash(h);
                path.hash(h);
                mime.hash(h);
            }
            MessagePart::Image { url } => {
                3u8.hash(h);
                url.hash(h);
            }
            MessagePart::ToolCall {
                id,
                name,
                arguments,
            } => {
                4u8.hash(h);
                id.hash(h);
                name.hash(h);
                arguments.hash(h);
            }
            MessagePart::ToolResult {
                id,
                result,
                is_error,
            } => {
                5u8.hash(h);
                id.hash(h);
                result.hash(h);
                is_error.hash(h);
            }
            MessagePart::Compaction { summary } => {
                6u8.hash(h);
                summary.hash(h);
            }
        }
    }
}

fn message_sig(ctx: &MessageRenderCtx, msg: &Message, idx: usize, globals_hash: u64) -> u64 {
    let mut h = DefaultHasher::new();
    globals_hash.hash(&mut h);
    msg.id.hash(&mut h);
    role_tag(&msg.role).hash(&mut h);
    hash_message_len_fields(msg, &mut h);

    let prev_role = if idx == 0 {
        None
    } else {
        Some(role_tag(&ctx.messages[idx - 1].role))
    };
    prev_role.hash(&mut h);

    let is_queued = is_queue_message(msg, idx, ctx.pending_assistant_idx);
    is_queued.hash(&mut h);
    msg.acknowledged.hash(&mut h);

    // Selected/hover styling changes the painted body, so the affected message
    // must re-layout. Hashing it per message (rather than only in `globals`)
    // limits the invalidation to the message whose hover/selection changed.
    let id = msg.id.as_str();
    (ctx.focused_message == Some(id)).hash(&mut h);
    (ctx.hovered_message == Some(id)).hash(&mut h);

    let is_active = matches!(msg.role, MessageRole::Assistant)
        && ctx.last_assistant_idx == Some(idx)
        && msg.finish.is_none()
        && msg.error.is_none();
    is_active.hash(&mut h);
    (ctx.last_assistant_idx == Some(idx)).hash(&mut h);

    if msg.completed_at.is_none() || ctx.last_assistant_idx == Some(idx) {
        hash_message_full_content(msg, &mut h);
    }
    h.finish()
}

/// Order-independent hash of the collapse/expand toggle sets.
fn toggle_state_hash(
    collapsed: &HashSet<String>,
    expanded: &HashSet<String>,
    expanded_code: &HashSet<String>,
    expanded_compactions: &HashSet<String>,
) -> u64 {
    let mut acc: u64 =
        (collapsed.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (expanded.len() as u64);
    for id in collapsed {
        let mut h = DefaultHasher::new();
        id.hash(&mut h);
        acc ^= h.finish();
    }
    for id in expanded {
        let mut h = DefaultHasher::new();
        id.hash(&mut h);
        acc ^= h.finish();
    }
    for id in expanded_code {
        let mut h = DefaultHasher::new();
        id.hash(&mut h);
        acc ^= h.finish().wrapping_mul(31);
    }
    for id in expanded_compactions {
        let mut h = DefaultHasher::new();
        id.hash(&mut h);
        acc ^= h.finish().wrapping_mul(37);
    }
    acc
}

/// A tool-call step is finalized with `finish_reason` set before its tools run,
/// so the old `finish.is_none()` check hid the in-flight state. Treat the
/// tool-call finish variants as live; other terminal finishes are not.
fn finish_allows_running_tool(finish: Option<&str>) -> bool {
    match finish {
        None => true,
        Some(reason) => reason.replace('-', "_").eq_ignore_ascii_case("tool_calls"),
    }
}

fn message_has_compaction(msg: &Message) -> bool {
    msg.parts
        .iter()
        .any(|part| matches!(part, MessagePart::Compaction { .. }))
}

/// Messages retained by a compaction marker, stopping before the next marker.
fn compaction_retained_messages(messages: &[Message], idx: usize) -> &[Message] {
    let start = idx.saturating_add(1);
    let end = messages[start..]
        .iter()
        .position(message_has_compaction)
        .map(|offset| start + offset)
        .unwrap_or(messages.len());
    &messages[start..end]
}

fn compaction_compacted_count(summary: &str) -> Option<usize> {
    summary
        .strip_prefix("Compacted ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn compaction_metadata_line(ctx: &MessageRenderCtx, idx: usize, summary: &str) -> String {
    let retained = compaction_retained_messages(ctx.messages, idx);
    let pending_prompt = retained
        .first()
        .is_some_and(|message| matches!(message.role, MessageRole::User));
    let tail = if pending_prompt {
        retained.len().saturating_sub(1)
    } else {
        retained.len()
    };
    let tool_results = retained
        .iter()
        .flat_map(|message| message.parts.iter())
        .filter(|part| matches!(part, MessagePart::ToolResult { .. }))
        .count();

    let compacted = compaction_compacted_count(summary).unwrap_or(idx);
    let mut parts = vec![format!("{compacted} messages compacted")];

    let mut kept = Vec::new();
    if !summary.trim().is_empty() {
        kept.push("summary".to_string());
    }
    if pending_prompt {
        kept.push("pending prompt".to_string());
    }
    if tail > 0 {
        kept.push(format!("{tail} current-turn messages"));
    }
    if tool_results > 0 {
        kept.push(format!("{tool_results} tool results"));
    }
    if !kept.is_empty() {
        parts.push(format!("kept {}", kept.join(" + ")));
    }

    let bytes = summary.len() as u64
        + retained
            .iter()
            .map(|message| message.estimated_context_bytes())
            .sum::<u64>();
    let tokens = (bytes / 4).max(1);
    if ctx.context_window > 0 {
        let percent = ((tokens as f64 / ctx.context_window as f64) * 100.0).round() as u64;
        parts.push(format!(
            "~{} tokens / {} context ({}%)",
            super::context_usage::format_compact_number(tokens),
            super::context_usage::format_compact_number(ctx.context_window),
            percent
        ));
    } else {
        parts.push(format!(
            "~{} tokens",
            super::context_usage::format_compact_number(tokens)
        ));
    }

    parts.join(" · ")
}

fn render_message_body(ctx: &MessageRenderCtx, msg: &Message, idx: usize) -> RenderedBody {
    #[cfg(test)]
    LAYOUT_RENDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    let mut out = RenderedBody::default();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut code_blocks: Vec<Vec<String>> = Vec::new();
    let mut line_to_message: Vec<Option<String>> = Vec::new();
    let mut visible_tool_ids: HashSet<String> = HashSet::new();

    match msg.role {
        MessageRole::User => {
            let is_queued = is_queue_message(msg, idx, ctx.pending_assistant_idx);
            let is_selected = ctx.focused_message == Some(msg.id.as_str());
            let is_hovered = !is_selected && ctx.hovered_message == Some(msg.id.as_str());
            let (message_bg, message_border) = if is_queued {
                (
                    message_palette::queued_message_bg(ctx.theme),
                    message_palette::queued_border_color(ctx.theme),
                )
            } else {
                let bg = if is_selected {
                    message_palette::selected_message_bg(ctx.theme)
                } else if is_hovered {
                    message_palette::user_message_hover_bg(ctx.theme)
                } else {
                    ctx.user_bg
                };
                (
                    bg,
                    user_border_color_for_agent(msg.agent.as_deref(), ctx.theme),
                )
            };
            let (user_lines, user_code_blocks) =
                super::session_message::render_user_message_with_code(
                    msg,
                    ctx.theme,
                    ctx.show_timestamps,
                    msg.agent.as_deref(),
                    is_queued,
                    msg.acknowledged,
                );
            code_blocks.extend(user_code_blocks);
            append_message_lines(
                &mut lines,
                &mut line_to_message,
                &msg.id,
                paint_block_lines(user_lines, message_bg, message_border, ctx.content_width),
            );
        }
        MessageRole::Assistant => {
            let message_bg = if ctx.focused_message == Some(msg.id.as_str()) {
                message_palette::selected_message_bg(ctx.theme)
            } else {
                ctx.assistant_bg
            };
            let message_border = ctx.assistant_border;
            let message_thinking_bg = ctx.thinking_bg;
            let message_thinking_border = ctx.thinking_border;
            let mut tool_results: HashMap<String, (String, bool)> = HashMap::new();
            for part in &msg.parts {
                if let MessagePart::ToolResult {
                    id,
                    result,
                    is_error,
                } = part
                {
                    tool_results.insert(id.clone(), (result.clone(), *is_error));
                }
            }
            let is_active_assistant = ctx.last_assistant_idx == Some(idx)
                && ctx.session_active
                && !ctx.awaiting_input
                && msg.error.is_none()
                && finish_allows_running_tool(msg.finish.as_deref());
            let assistant_marker = assistant_marker_color(msg.agent.as_deref(), ctx.theme);
            let unresolved_tool_calls = msg
                .parts
                .iter()
                .filter_map(|part| match part {
                    MessagePart::ToolCall { id, .. } if !tool_results.contains_key(id) => {
                        Some(id.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let running_tool_call = if is_active_assistant {
                unresolved_tool_calls.first().copied()
            } else {
                None
            };

            if msg.parts.is_empty() {
                let rendered = super::session_text::render_text_part_with_code(
                    &msg.content,
                    ctx.theme,
                    assistant_marker,
                );
                code_blocks.extend(rendered.code_blocks);
                let mut text_lines = rendered.lines;
                if ctx.semantic_hl {
                    text_lines = super::semantic_highlight::highlight_lines(text_lines, ctx.theme);
                }
                append_message_lines(
                    &mut lines,
                    &mut line_to_message,
                    &msg.id,
                    paint_block_lines(text_lines, message_bg, message_border, ctx.content_width),
                );
            } else {
                let mut prev_was_text = false;
                let mut prev_was_tool = false;
                let mut part_idx = 0;
                while part_idx < msg.parts.len() {
                    let part = &msg.parts[part_idx];
                    match part {
                        MessagePart::Text { text } => {
                            if prev_was_tool {
                                append_message_lines(
                                    &mut lines,
                                    &mut line_to_message,
                                    &msg.id,
                                    vec![Line::from("")],
                                );
                            }
                            let rendered = super::session_text::render_text_part_with_code(
                                text,
                                ctx.theme,
                                assistant_marker,
                            );
                            code_blocks.extend(rendered.code_blocks);
                            let mut text_lines = rendered.lines;
                            if ctx.semantic_hl {
                                text_lines = super::semantic_highlight::highlight_lines(
                                    text_lines, ctx.theme,
                                );
                            }
                            append_message_lines(
                                &mut lines,
                                &mut line_to_message,
                                &msg.id,
                                paint_block_lines(
                                    text_lines,
                                    message_bg,
                                    message_border,
                                    ctx.content_width,
                                ),
                            );
                            prev_was_text = true;
                            prev_was_tool = false;
                        }
                        MessagePart::Reasoning { text } => {
                            if ctx.show_thinking {
                                if prev_was_text || prev_was_tool {
                                    append_message_lines(
                                        &mut lines,
                                        &mut line_to_message,
                                        &msg.id,
                                        vec![Line::from("")],
                                    );
                                }
                                let reasoning_id = format!("{}:{part_idx}", msg.id);
                                let collapsed = ctx.collapsed_reasoning.contains(&reasoning_id);
                                let code_id_prefix = format!("{}:{part_idx}:code:", msg.id);
                                let expanded_code_blocks: HashSet<usize> = ctx
                                    .expanded_reasoning_code
                                    .iter()
                                    .filter_map(|id| {
                                        id.strip_prefix(&code_id_prefix)
                                            .and_then(|suffix| suffix.parse::<usize>().ok())
                                    })
                                    .collect();
                                let start_line = lines.len();
                                let rendered = super::session_text::render_reasoning_part(
                                    text,
                                    ctx.theme,
                                    collapsed,
                                    &expanded_code_blocks,
                                );
                                if !rendered.lines.is_empty() {
                                    let collapsible = rendered.collapsible;
                                    // BUG-022 follow-up: the toggle hit rows must land on the
                                    // visible "Thinking" header and "[click to collapse]"
                                    // footer, not the blank padding lines that
                                    // `paint_block_lines` adds around the block. Count the
                                    // wrapped heights so the mapping stays correct when the
                                    // terminal is narrow.
                                    let header_height = rendered
                                        .lines
                                        .first()
                                        .map(|line| painted_line_height(line, ctx.content_width))
                                        .unwrap_or(1);
                                    let footer_height = if collapsed || !collapsible {
                                        0
                                    } else {
                                        rendered
                                            .lines
                                            .last()
                                            .map(|line| {
                                                painted_line_height(line, ctx.content_width)
                                            })
                                            .unwrap_or(0)
                                    };
                                    // Map reasoning-body line indices to painted rows before
                                    // the lines are consumed. `paint_block_lines` prepends one
                                    // padding row and wraps every logical line.
                                    let mut painted_offsets =
                                        Vec::with_capacity(rendered.lines.len());
                                    let mut painted_cursor = 0usize;
                                    for line in &rendered.lines {
                                        painted_offsets.push(painted_cursor);
                                        painted_cursor +=
                                            painted_line_height(line, ctx.content_width);
                                    }
                                    let code_hit_rows: Vec<ThinkingCodeToggleHit> = rendered
                                        .code_hits
                                        .iter()
                                        .map(|hit| ThinkingCodeToggleHit {
                                            start_line: start_line
                                                + 1
                                                + painted_offsets[hit.start_line],
                                            end_line: start_line
                                                + 1
                                                + painted_offsets[hit.end_line],
                                            code_id: format!(
                                                "{}:{}:code:{}",
                                                msg.id, part_idx, hit.block_index
                                            ),
                                        })
                                        .collect();
                                    let painted = paint_block_lines(
                                        rendered.lines,
                                        message_thinking_bg,
                                        message_thinking_border,
                                        ctx.content_width,
                                    );
                                    append_message_lines(
                                        &mut lines,
                                        &mut line_to_message,
                                        &msg.id,
                                        painted,
                                    );
                                    out.thinking_code_hits.extend(code_hit_rows);
                                    if collapsible {
                                        let header_start = start_line + 1;
                                        let header_end =
                                            header_start + header_height.saturating_sub(1);
                                        out.thinking_hits.push(ThinkingToggleHit {
                                            start_line: header_start,
                                            end_line: header_end,
                                            reasoning_id: reasoning_id.clone(),
                                        });
                                        if footer_height > 0 {
                                            let footer_end = lines.len().saturating_sub(2);
                                            let footer_start = footer_end
                                                .saturating_sub(footer_height.saturating_sub(1));
                                            out.thinking_hits.push(ThinkingToggleHit {
                                                start_line: footer_start,
                                                end_line: footer_end,
                                                reasoning_id,
                                            });
                                        }
                                    }
                                }
                                prev_was_text = false;
                                prev_was_tool = false;
                            }
                        }
                        MessagePart::ToolCall {
                            id,
                            name,
                            arguments,
                        } => {
                            if prev_was_text {
                                append_message_lines(
                                    &mut lines,
                                    &mut line_to_message,
                                    &msg.id,
                                    vec![Line::from("")],
                                );
                            }
                            if !ctx.show_tool_calls {
                                let run_start = part_idx;
                                let mut run_end = run_start;
                                while matches!(
                                    msg.parts.get(run_end),
                                    Some(MessagePart::ToolCall { .. })
                                ) {
                                    run_end += 1;
                                }
                                let run_id = format!("{}:tools:{run_start}", msg.id);
                                let expanded_run = ctx.expanded_tool_calls.contains(&run_id);
                                let summary = tool_run_summary(
                                    &msg.parts[run_start..run_end],
                                    &tool_results,
                                    running_tool_call,
                                );
                                let start_line = lines.len();
                                append_message_lines(
                                    &mut lines,
                                    &mut line_to_message,
                                    &msg.id,
                                    vec![super::session_tool::render_tool_run_summary(
                                        summary.count,
                                        summary.state,
                                        summary.denied,
                                        expanded_run,
                                        ctx.activity_frame,
                                        ctx.animations_enabled,
                                        ctx.theme,
                                    )],
                                );
                                visible_tool_ids.insert(run_id.clone());
                                out.tool_hits.push(ToolToggleHit {
                                    line_index: start_line,
                                    tool_id: run_id,
                                });

                                if expanded_run {
                                    for run_part in &msg.parts[run_start..run_end] {
                                        if let MessagePart::ToolCall {
                                            id,
                                            name,
                                            arguments,
                                        } = run_part
                                        {
                                            let start_line = lines.len();
                                            let rendered = render_tool_call_part(
                                                id,
                                                name,
                                                arguments,
                                                &tool_results,
                                                running_tool_call,
                                                ctx.expanded_tool_calls.contains(id),
                                                ctx.show_tool_details,
                                                ctx.show_terminal_output,
                                                ctx.content_width,
                                                ctx.activity_frame,
                                                ctx.animations_enabled,
                                                ctx.theme,
                                            );
                                            append_rendered_tool_call(
                                                rendered,
                                                id,
                                                &msg.id,
                                                start_line,
                                                message_bg,
                                                message_border,
                                                ctx.content_width,
                                                &mut visible_tool_ids,
                                                &mut out.tool_hits,
                                                &mut lines,
                                                &mut line_to_message,
                                            );
                                        }
                                    }
                                }

                                part_idx = run_end;
                            } else {
                                let start_line = lines.len();
                                let rendered = render_tool_call_part(
                                    id,
                                    name,
                                    arguments,
                                    &tool_results,
                                    running_tool_call,
                                    ctx.expanded_tool_calls.contains(id),
                                    ctx.show_tool_details,
                                    ctx.show_terminal_output,
                                    ctx.content_width,
                                    ctx.activity_frame,
                                    ctx.animations_enabled,
                                    ctx.theme,
                                );
                                append_rendered_tool_call(
                                    rendered,
                                    id,
                                    &msg.id,
                                    start_line,
                                    message_bg,
                                    message_border,
                                    ctx.content_width,
                                    &mut visible_tool_ids,
                                    &mut out.tool_hits,
                                    &mut lines,
                                    &mut line_to_message,
                                );
                                part_idx += 1;
                            }
                            prev_was_text = false;
                            prev_was_tool = true;
                            continue;
                        }
                        MessagePart::ToolResult { .. } => {}
                        MessagePart::File { path, mime } => {
                            let file_line = Line::from(vec![
                                Span::styled("▸ ", Style::default().fg(assistant_marker)),
                                Span::styled("[file] ", Style::default().fg(ctx.theme.info)),
                                Span::styled(path.clone(), Style::default().fg(ctx.theme.text)),
                                Span::styled(
                                    format!(" ({})", mime),
                                    Style::default().fg(ctx.theme.text_muted),
                                ),
                            ]);
                            append_message_lines(
                                &mut lines,
                                &mut line_to_message,
                                &msg.id,
                                paint_block_lines(
                                    vec![file_line],
                                    message_bg,
                                    message_border,
                                    ctx.content_width,
                                ),
                            );
                        }
                        MessagePart::Image { url } => {
                            let image_line = Line::from(vec![
                                Span::styled("▸ ", Style::default().fg(assistant_marker)),
                                Span::styled("[image] ", Style::default().fg(ctx.theme.info)),
                                Span::styled(
                                    url.clone(),
                                    Style::default().fg(ctx.theme.text_muted),
                                ),
                            ]);
                            append_message_lines(
                                &mut lines,
                                &mut line_to_message,
                                &msg.id,
                                paint_block_lines(
                                    vec![image_line],
                                    message_bg,
                                    message_border,
                                    ctx.content_width,
                                ),
                            );
                        }
                        MessagePart::Compaction { summary } => {
                            // A visible, collapsible marker for manual `/compact`.
                            // The collapsed state keeps the brief "what survived"
                            // metadata visible; expanding reveals the exact text
                            // injected into the model.
                            if prev_was_text || prev_was_tool {
                                append_message_lines(
                                    &mut lines,
                                    &mut line_to_message,
                                    &msg.id,
                                    vec![Line::from("")],
                                );
                            }
                            let has_summary = !summary.trim().is_empty();
                            let expanded =
                                has_summary && ctx.expanded_compactions.contains(&msg.id);
                            let marker = if !has_summary {
                                "• "
                            } else if expanded {
                                "▾ "
                            } else {
                                "▸ "
                            };
                            let header = Line::from(vec![
                                Span::styled(marker, Style::default().fg(assistant_marker)),
                                Span::styled(
                                    "Session compacted",
                                    Style::default()
                                        .fg(ctx.theme.info)
                                        .add_modifier(Modifier::BOLD),
                                ),
                            ]);
                            let metadata = Line::from(Span::styled(
                                compaction_metadata_line(ctx, idx, summary),
                                Style::default().fg(ctx.theme.text_muted),
                            ));
                            let hint = if expanded {
                                "[click to collapse]"
                            } else {
                                "[click to expand injected context]"
                            };
                            let hint_style = Style::default()
                                .fg(ctx.theme.text_muted)
                                .add_modifier(Modifier::ITALIC);
                            let mut block_lines = vec![header, metadata];
                            if has_summary {
                                if expanded {
                                    block_lines.push(Line::from(Span::styled(
                                        "Injected context:",
                                        hint_style,
                                    )));
                                    let rendered = super::session_text::render_text_part_with_code(
                                        summary,
                                        ctx.theme,
                                        assistant_marker,
                                    );
                                    code_blocks.extend(rendered.code_blocks);
                                    block_lines.extend(rendered.lines);
                                }
                                block_lines.push(Line::from(Span::styled(hint, hint_style)));
                            }

                            // Compute painted row offsets before consuming the
                            // logical lines; `paint_block_lines` prepends one
                            // padding row and may wrap each line.
                            let mut offsets = Vec::with_capacity(block_lines.len());
                            let mut cursor = 0usize;
                            for line in &block_lines {
                                offsets.push(cursor);
                                cursor += painted_line_height(line, ctx.content_width);
                            }
                            let start_line = lines.len();
                            let header_offset = offsets[0];
                            let header_height = offsets
                                .get(1)
                                .copied()
                                .unwrap_or(cursor)
                                .saturating_sub(header_offset);
                            let footer_offset = *offsets.last().unwrap_or(&0);
                            let footer_height = cursor.saturating_sub(footer_offset);

                            append_message_lines(
                                &mut lines,
                                &mut line_to_message,
                                &msg.id,
                                paint_block_lines(
                                    block_lines,
                                    message_bg,
                                    message_border,
                                    ctx.content_width,
                                ),
                            );

                            if has_summary {
                                let header_start = start_line + 1 + header_offset;
                                out.compaction_hits.push(CompactionToggleHit {
                                    start_line: header_start,
                                    end_line: header_start + header_height.saturating_sub(1),
                                    compaction_id: msg.id.clone(),
                                });
                                let footer_start = start_line + 1 + footer_offset;
                                out.compaction_hits.push(CompactionToggleHit {
                                    start_line: footer_start,
                                    end_line: footer_start + footer_height.saturating_sub(1),
                                    compaction_id: msg.id.clone(),
                                });
                            }
                            prev_was_text = true;
                            prev_was_tool = false;
                        }
                    }
                    part_idx += 1;
                }
            }

            if let Some(footer) =
                assistant_footer(ctx.messages, idx, ctx.last_assistant_idx, msg, ctx.theme)
            {
                append_message_lines(
                    &mut lines,
                    &mut line_to_message,
                    &msg.id,
                    paint_block_lines(vec![footer], message_bg, message_border, ctx.content_width),
                );
            }

            let has_task_part = msg
                .parts
                .iter()
                .any(|part| matches!(part, MessagePart::ToolCall { name, .. } if name == "task"));
            if has_task_part {
                let hint = task_view_subagents_line(
                    ctx.theme,
                    ctx.keybind,
                    ctx.include_background_subagents,
                );
                append_message_lines(
                    &mut lines,
                    &mut line_to_message,
                    &msg.id,
                    paint_block_lines(
                        vec![Line::from(""), hint],
                        message_bg,
                        message_border,
                        ctx.content_width,
                    ),
                );
            }
        }
        MessageRole::System => {
            let system_lines: Vec<Line<'static>> = msg
                .content
                .lines()
                .map(|line_text| {
                    Line::from(Span::styled(
                        line_text.to_string(),
                        Style::default().fg(ctx.theme.text_muted),
                    ))
                })
                .collect();
            append_message_lines(&mut lines, &mut line_to_message, &msg.id, system_lines);
        }
    }

    out.copy_rows = copy_rows_for_message(&lines, &code_blocks);
    out.lines = lines;
    out
}

/// Classify rendered message rows for selection copy.
///
/// Fenced code blocks are rendered as `╭ <lang> ─…`, `│ <code>`, `╰─…` rows and
/// soft-wrapped at the pane width. This walks those rows and pairs each body
/// row with the raw source line from the same markdown text, so a copied
/// selection can emit source text instead of screen text.
fn copy_rows_for_message(lines: &[Line<'static>], code_blocks: &[Vec<String>]) -> Vec<CopyRow> {
    let mut copy_rows = vec![CopyRow::Normal; lines.len()];
    if code_blocks.is_empty() {
        return copy_rows;
    }

    let mut block_index = 0usize;
    let mut region: Option<CodeRegion> = None;
    let mut blank_after_region: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        let text = line_plain_text(line);
        // `paint_block_line` right-pads every row to the pane width, so the
        // trailing spaces must be trimmed too or the `╰───` footer never
        // matches and the region leaks into following prose/blocks.
        let trimmed = text.trim();

        if region.is_some() {
            if is_code_frame_footer(trimmed) {
                copy_rows[idx] = CopyRow::CodeChrome;
                region = None;
                blank_after_region = Some(idx + 1);
                continue;
            }

            let active = region.as_mut().expect("region checked above");
            if is_code_body_start(trimmed) {
                if let Some(block) = active.block.as_ref() {
                    let raw = block.get(active.next).cloned().unwrap_or_default();
                    copy_rows[idx] = CopyRow::CodeStart(raw);
                }
                active.next += 1;
            } else {
                copy_rows[idx] = CopyRow::CodeContinuation;
            }
            continue;
        }

        if trimmed.starts_with('╭') && trimmed.contains('─') {
            // The renderer pads each block with a blank row above and below.
            // Treat the pad row as chrome too so a full-block drag does not
            // copy leading/trailing blank lines.
            if idx > 0 && line_is_blank_text(&lines[idx - 1]) {
                copy_rows[idx - 1] = CopyRow::CodeChrome;
            }
            copy_rows[idx] = CopyRow::CodeChrome;
            let block = code_blocks.get(block_index).cloned();
            block_index += 1;
            region = Some(CodeRegion { block, next: 0 });
            continue;
        }

        if let Some(pad) = blank_after_region.take() {
            if idx == pad && line_is_blank_text(line) {
                copy_rows[idx] = CopyRow::CodeChrome;
            }
        }
    }

    copy_rows
}

struct CodeRegion {
    block: Option<Vec<String>>,
    next: usize,
}

/// Renderer body rows always start with the `│ ` gutter (or just `│` for a
/// blank source line). A wrapped continuation can also begin with `│` if the
/// source text happens to, so require the gutter space where it exists.
fn is_code_body_start(trimmed: &str) -> bool {
    trimmed == "│" || trimmed.starts_with("│ ")
}

/// The block footer is `╰` followed only by `─` characters.
fn is_code_frame_footer(trimmed: &str) -> bool {
    let mut chars = trimmed.chars();
    matches!(chars.next(), Some('╰')) && chars.all(|ch| ch == '─')
}

fn line_plain_text(line: &Line<'static>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn line_is_blank_text(line: &Line<'static>) -> bool {
    line_plain_text(line).trim().is_empty()
}

fn push_spacing_lines(
    lines: &mut Vec<Line<'static>>,
    line_to_message: &mut Vec<Option<String>>,
    count: usize,
) {
    for _ in 0..count {
        lines.push(Line::from(""));
        line_to_message.push(None);
    }
}

fn append_message_lines(
    lines: &mut Vec<Line<'static>>,
    line_to_message: &mut Vec<Option<String>>,
    message_id: &str,
    new_lines: Vec<Line<'static>>,
) {
    if new_lines.is_empty() {
        return;
    }
    let marker = Some(message_id.to_string());
    for _ in 0..new_lines.len() {
        line_to_message.push(marker.clone());
    }
    lines.extend(new_lines);
}

struct ToolRunSummary {
    count: usize,
    state: super::session_tool::ToolState,
    denied: bool,
}

fn tool_run_summary(
    parts: &[MessagePart],
    tool_results: &HashMap<String, (String, bool)>,
    running_tool_call: Option<&str>,
) -> ToolRunSummary {
    let mut count = 0;
    let mut state = super::session_tool::ToolState::Completed;
    let mut denied = false;

    for part in parts {
        let MessagePart::ToolCall { id, .. } = part else {
            continue;
        };
        count += 1;
        let tool_state = tool_call_state(id, tool_results, running_tool_call);
        state = combine_tool_state(state, tool_state);
        if tool_results.get(id).is_some_and(|(result, is_error)| {
            *is_error && super::session_tool::is_denied_result(result)
        }) {
            denied = true;
        }
    }

    ToolRunSummary {
        count,
        state,
        denied,
    }
}

fn combine_tool_state(
    current: super::session_tool::ToolState,
    next: super::session_tool::ToolState,
) -> super::session_tool::ToolState {
    use super::session_tool::ToolState;
    match (current, next) {
        (ToolState::Failed, _) | (_, ToolState::Failed) => ToolState::Failed,
        (ToolState::Running, _) | (_, ToolState::Running) => ToolState::Running,
        (ToolState::Pending, _) | (_, ToolState::Pending) => ToolState::Pending,
        _ => ToolState::Completed,
    }
}

fn tool_call_state(
    id: &str,
    tool_results: &HashMap<String, (String, bool)>,
    running_tool_call: Option<&str>,
) -> super::session_tool::ToolState {
    if let Some((_, is_error)) = tool_results.get(id) {
        if *is_error {
            super::session_tool::ToolState::Failed
        } else {
            super::session_tool::ToolState::Completed
        }
    } else if running_tool_call == Some(id) {
        super::session_tool::ToolState::Running
    } else {
        super::session_tool::ToolState::Pending
    }
}

#[allow(clippy::too_many_arguments)]
fn render_tool_call_part(
    id: &str,
    name: &str,
    arguments: &str,
    tool_results: &HashMap<String, (String, bool)>,
    running_tool_call: Option<&str>,
    expanded: bool,
    show_tool_details: bool,
    show_terminal_output: bool,
    width: usize,
    activity_frame: usize,
    animations_enabled: bool,
    theme: &crate::theme::Theme,
) -> super::session_tool::ToolCallRender {
    super::session_tool::render_tool_call(
        id,
        name,
        arguments,
        tool_call_state(id, tool_results, running_tool_call),
        tool_results,
        show_tool_details,
        show_terminal_output,
        expanded,
        width,
        activity_frame,
        animations_enabled,
        theme,
    )
}

fn append_rendered_tool_call(
    rendered: super::session_tool::ToolCallRender,
    id: &str,
    message_id: &str,
    start_line: usize,
    background: Color,
    border_color: Color,
    width: usize,
    visible_tool_ids: &mut HashSet<String>,
    tool_toggle_hits: &mut Vec<ToolToggleHit>,
    lines: &mut Vec<Line<'static>>,
    line_to_message: &mut Vec<Option<String>>,
) {
    if rendered.lines.is_empty() {
        return;
    }
    // FEAT-055: tool lines go through the same block pipeline as every other
    // message part so they get the gutter, background, padding, and wrapping.
    let painted = paint_block_lines(rendered.lines, background, border_color, width);
    if painted.is_empty() {
        return;
    }
    let end_line = start_line + painted.len() - 1;
    if rendered.collapsible {
        visible_tool_ids.insert(id.to_string());
        tool_toggle_hits.push(ToolToggleHit {
            line_index: start_line,
            tool_id: id.to_string(),
        });
        if end_line > start_line {
            tool_toggle_hits.push(ToolToggleHit {
                line_index: end_line,
                tool_id: id.to_string(),
            });
        }
    }
    append_message_lines(lines, line_to_message, message_id, painted);
}

/// Prepend the transcript's left frame to every rendered line.
///
/// A queued line uses the orange strip as its frame cell and drops the leading
/// strip glyph that would otherwise sit one column to the right of the frame,
/// so the strip starts at the same column as the prompt input box border.
fn paint_left_frame(
    lines: Vec<Line<'static>>,
    line_is_queued: &[bool],
    line_is_selected: &[bool],
    theme: &crate::theme::Theme,
) -> Vec<Line<'static>> {
    let queued_color = message_palette::queued_border_color(theme);
    let selected_color = message_palette::selected_message_border(theme);
    lines
        .into_iter()
        .enumerate()
        .map(|(idx, mut line)| {
            let is_queued = line_is_queued.get(idx).copied().unwrap_or(false);
            let is_selected = line_is_selected.get(idx).copied().unwrap_or(false);
            let background = line
                .style
                .bg
                .or_else(|| line.spans.first().and_then(|span| span.style.bg))
                .unwrap_or(theme.background_panel);
            let mut spans = std::mem::take(&mut line.spans);
            if is_queued {
                if let Some(first) = spans.first_mut() {
                    let content = first.content.to_string();
                    if let Some(rest) = content.strip_prefix('┃') {
                        *first = Span::styled(rest.to_string(), first.style);
                    }
                }
            }
            let (glyph, color) = if is_queued {
                ("┃", queued_color)
            } else if is_selected {
                ("┃", selected_color)
            } else {
                ("│", theme.border)
            };
            let mut framed = Vec::with_capacity(spans.len() + 1);
            framed.push(Span::styled(
                glyph,
                Style::default().fg(color).bg(background),
            ));
            framed.extend(spans);
            line.spans = framed;
            line
        })
        .collect()
}

fn paint_block_lines(
    lines: Vec<Line<'static>>,
    background: Color,
    border_color: Color,
    width: usize,
) -> Vec<Line<'static>> {
    let painted: Vec<Line<'static>> = lines
        .into_iter()
        .flat_map(|line| wrap_block_line(line, width))
        .map(|line| paint_block_line(line, background, border_color, width))
        .collect();

    if painted.is_empty() {
        return painted;
    }

    let gutter = painted
        .first()
        .and_then(|line| line.spans.first())
        .map(|span| span.content.to_string())
        .filter(|value| is_gutter_span(value.as_str()));

    let padding_line = if let Some(gutter) = gutter {
        paint_block_line(
            Line::from(vec![Span::raw(gutter)]),
            background,
            border_color,
            width,
        )
    } else {
        paint_block_line(Line::from(""), background, border_color, width)
    };

    let mut padded = Vec::with_capacity(painted.len() + 2);
    padded.push(padding_line.clone());
    padded.extend(painted);
    padded.push(padding_line);
    padded
}

fn paint_block_line(
    line: Line<'static>,
    background: Color,
    border_color: Color,
    width: usize,
) -> Line<'static> {
    let mut styled = Vec::with_capacity(line.spans.len() + 1);
    let mut rendered_width = 0usize;

    for (idx, span) in line.spans.into_iter().enumerate() {
        rendered_width += UnicodeWidthStr::width(span.content.as_ref());
        let style = if idx == 0 && is_gutter_span(span.content.as_ref()) {
            span.style.fg(border_color).bg(background)
        } else {
            span.style.bg(background)
        };
        styled.push(Span::styled(span.content, style));
    }

    if rendered_width < width {
        styled.push(Span::styled(
            " ".repeat(width - rendered_width),
            Style::default().bg(background),
        ));
    }

    Line::from(styled)
}

fn wrap_block_line(line: Line<'static>, width: usize) -> Vec<Line<'static>> {
    if width == 0 || line.spans.is_empty() {
        return vec![line];
    }

    let mut iter = line.spans.into_iter();
    let Some(gutter) = iter.next() else {
        return vec![Line::from("")];
    };
    if !is_gutter_span(gutter.content.as_ref()) {
        let mut all_spans = vec![gutter];
        all_spans.extend(iter);
        let wrapped = wrap_spans(all_spans, width);
        return wrapped.into_iter().map(Line::from).collect();
    }

    let body_spans: Vec<Span<'static>> = iter.collect();
    let gutter_width = UnicodeWidthStr::width(gutter.content.as_ref());
    if gutter_width >= width {
        return vec![Line::from(vec![gutter])];
    }

    let body_width = width
        .saturating_sub(gutter_width)
        .saturating_sub(MESSAGE_BLOCK_RIGHT_PADDING);
    if body_width == 0 {
        return vec![Line::from(vec![gutter])];
    }
    let wrapped_body = wrap_spans(body_spans, body_width);
    wrapped_body
        .into_iter()
        .map(|body| {
            let mut spans = Vec::with_capacity(body.len() + 1);
            spans.push(gutter.clone());
            spans.extend(body);
            Line::from(spans)
        })
        .collect()
}

/// Number of terminal rows a single logical line occupies once
/// `paint_block_lines` wraps it, excluding the block padding.
fn painted_line_height(line: &Line<'static>, width: usize) -> usize {
    wrap_block_line(line.clone(), width).len().max(1)
}

fn is_gutter_span(content: &str) -> bool {
    let mut has_border = false;
    for ch in content.chars() {
        match ch {
            '│' | '┃' => has_border = true,
            ' ' => {}
            _ => return false,
        }
    }
    has_border
}

fn point_in_optional_rect(area: Option<Rect>, col: u16, row: u16) -> bool {
    let Some(area) = area else {
        return false;
    };
    let max_x = area.x.saturating_add(area.width);
    let max_y = area.y.saturating_add(area.height);
    col >= area.x && col < max_x && row >= area.y && row < max_y
}

fn tint_sidebar_overlay(background: Color, accent: Color) -> Color {
    match (background, accent) {
        (Color::Rgb(br, bg, bb), Color::Rgb(ar, ag, ab)) => {
            // 80% base + 20% accent: colored but still subtle.
            let blend = |b: u8, a: u8| -> u8 { ((u16::from(b) * 4 + u16::from(a)) / 5) as u8 };
            Color::Rgb(blend(br, ar), blend(bg, ag), blend(bb, ab))
        }
        _ => background,
    }
}

/// FEAT-055: word-aware wrapping with a hard-break fallback.
///
/// Breaks at whitespace so whole words move to the next line, preserving span
/// styles and explicit `\n`. A single token wider than `width` is hard-broken
/// so over-width paths/flags still make progress (parity with markdown
/// `Paragraph::wrap`).
fn wrap_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Vec<Span<'static>>> {
    if width == 0 {
        return vec![spans];
    }

    let mut tokens: Vec<(char, Style)> = Vec::new();
    for span in spans {
        for ch in span.content.chars() {
            tokens.push((ch, span.style));
        }
    }

    let mut lines: Vec<Vec<(char, Style)>> = Vec::new();
    let mut current: Vec<(char, Style)> = Vec::new();
    let mut current_width = 0usize;

    let mut index = 0;
    while index < tokens.len() {
        let (ch, _style) = tokens[index];
        if ch == '\n' {
            lines.push(std::mem::take(&mut current));
            current_width = 0;
            index += 1;
            continue;
        }

        if ch == ' ' {
            let mut end = index;
            let mut run_width = 0usize;
            while end < tokens.len() && tokens[end].0 == ' ' {
                run_width += UnicodeWidthChar::width(' ').unwrap_or(0);
                end += 1;
            }
            if current_width + run_width > width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                current_width = 0;
            } else {
                current.extend_from_slice(&tokens[index..end]);
                current_width += run_width;
            }
            index = end;
            continue;
        }

        let mut end = index;
        let mut run_width = 0usize;
        while end < tokens.len() && tokens[end].0 != ' ' && tokens[end].0 != '\n' {
            run_width += UnicodeWidthChar::width(tokens[end].0).unwrap_or(0);
            end += 1;
        }

        if run_width > width {
            // Hard-break a word that cannot fit on any line.
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                current_width = 0;
            }
            let mut cursor = index;
            while cursor < end {
                let char_width = UnicodeWidthChar::width(tokens[cursor].0).unwrap_or(0);
                if current_width + char_width > width && !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                    current_width = 0;
                }
                current.push(tokens[cursor]);
                current_width += char_width;
                cursor += 1;
            }
        } else {
            if current_width + run_width > width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                current_width = 0;
            }
            current.extend_from_slice(&tokens[index..end]);
            current_width += run_width;
        }
        index = end;
    }

    lines.push(current);

    lines
        .into_iter()
        .map(|line| {
            let mut merged: Vec<Span<'static>> = Vec::new();
            for (ch, style) in line {
                push_merged_span(&mut merged, ch, style);
            }
            merged
        })
        .collect()
}

fn push_merged_span(line: &mut Vec<Span<'static>>, ch: char, style: Style) {
    if let Some(last) = line.last_mut() {
        if last.style == style {
            last.content.to_mut().push(ch);
            return;
        }
    }

    line.push(Span::styled(ch.to_string(), style));
}

fn assistant_footer(
    messages: &[Message],
    idx: usize,
    last_assistant_idx: Option<usize>,
    message: &Message,
    theme: &crate::theme::Theme,
) -> Option<Line<'static>> {
    if !matches!(message.role, MessageRole::Assistant) {
        return None;
    }

    let is_last_assistant = last_assistant_idx == Some(idx);
    let is_interrupted = is_assistant_interrupted(message);
    let is_final = is_assistant_final(message);

    if !is_last_assistant && !is_final && !is_interrupted {
        return None;
    }

    let mode = footer_mode_label(messages, idx, message);
    let mut spans = vec![
        Span::styled(
            "▣ ",
            Style::default().fg(if is_interrupted {
                theme.text_muted
            } else {
                assistant_marker_color(message.agent.as_deref(), theme)
            }),
        ),
        Span::styled(titlecase(mode), Style::default().fg(theme.text)),
    ];

    if let Some(duration) = assistant_duration(messages, idx, message, is_final) {
        spans.push(Span::styled(" · ", Style::default().fg(theme.text_muted)));
        spans.push(Span::styled(
            duration,
            Style::default().fg(theme.text_muted),
        ));
    }

    if is_interrupted {
        spans.push(Span::styled(
            " · interrupted",
            Style::default().fg(theme.text_muted),
        ));
    }

    Some(Line::from(spans))
}

/// Resolve the mode label shown in the assistant footer.
///
/// The `mode` metadata is normally the agent name, but some message-creation
/// paths omit it (interrupted/errored turns and in-flight streaming steps).
/// Falling back to the synthetic `default` made the footer appear to switch
/// mode as a user scrolled past such a turn (BUG-053). Prefer the message's
/// own agent, then the nearest assistant turn's mode/agent, so the footer
/// stays on the agent that actually ran the turn.
fn footer_mode_label<'a>(messages: &'a [Message], idx: usize, message: &'a Message) -> &'a str {
    fn turn_label(message: &Message) -> Option<&str> {
        message.mode.as_deref().or(message.agent.as_deref())
    }

    turn_label(message)
        .or_else(|| {
            messages
                .get(..idx)
                .unwrap_or(&[])
                .iter()
                .rev()
                .find_map(turn_label)
        })
        .or_else(|| {
            messages
                .get(idx + 1..)
                .unwrap_or(&[])
                .iter()
                .find_map(turn_label)
        })
        .unwrap_or("default")
}

fn assistant_duration(
    messages: &[Message],
    idx: usize,
    message: &Message,
    is_final: bool,
) -> Option<String> {
    if !is_final {
        return None;
    }
    let user_start = messages[..idx]
        .iter()
        .rev()
        .find(|m| matches!(m.role, MessageRole::User))
        .map(|m| m.created_at.timestamp_millis())?;
    let end = message.completed_at?.timestamp_millis();
    if end <= user_start {
        return None;
    }

    let elapsed = (end - user_start) as u64;
    if elapsed < 1_000 {
        Some(format!("{elapsed}ms"))
    } else {
        Some(format!("{:.1}s", elapsed as f64 / 1_000.0))
    }
}

fn is_assistant_final(message: &Message) -> bool {
    matches!(
        message.finish.as_deref(),
        Some(reason) if reason != "tool-calls" && reason != "unknown"
    )
}

fn is_assistant_interrupted(message: &Message) -> bool {
    if message.finish.as_deref() == Some("abort") {
        return true;
    }
    message
        .error
        .as_deref()
        .map(|err| {
            let lower = err.to_ascii_lowercase();
            lower.contains("messageabortederror")
                || lower.contains("abortederror")
                || lower.contains("abort")
        })
        .unwrap_or(false)
}

fn assistant_marker_color(agent: Option<&str>, theme: &crate::theme::Theme) -> Color {
    let Some(agent) = agent else {
        return theme.primary;
    };
    let mut hasher = DefaultHasher::new();
    agent.hash(&mut hasher);
    theme.agent_color(hasher.finish() as usize)
}

fn user_border_color_for_agent(agent: Option<&str>, theme: &crate::theme::Theme) -> Color {
    let Some(agent) = agent else {
        return theme.primary;
    };
    let mut hasher = DefaultHasher::new();
    agent.hash(&mut hasher);
    theme.agent_color(hasher.finish() as usize)
}

fn titlecase(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Extract the agent label from a subagent child session title of the form
/// `"<description> (@<agent> subagent)"`, matching the reference
/// `SubagentFooter` regex `/@(\w+) subagent/`. Falls back to `"Subagent"`.
fn subagent_label(title: &str) -> String {
    if let Some(at) = title.rfind('@') {
        let rest = &title[at + 1..];
        let name: String = rest
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '-')
            .collect();
        let after = rest[name.len()..].trim_start();
        if !name.is_empty() && after.starts_with("subagent") {
            return titlecase(&name);
        }
    }
    "Subagent".to_string()
}

/// The `ctrl+x down view subagents` hint rendered on assistant messages that
/// contain a `task` tool part, mirroring the reference `AssistantMessage`. When
/// experimental background subagents are enabled, the reference also surfaces
/// `ctrl+b background`.
fn task_view_subagents_line(
    theme: &crate::theme::Theme,
    keybind: &crate::context::KeybindRegistry,
    include_background: bool,
) -> Line<'static> {
    let mut spans = vec![
        Span::styled(
            keybind.leader_chord("session_child_first"),
            Style::default().fg(theme.text),
        ),
        Span::styled(" view subagents", Style::default().fg(theme.text_muted)),
    ];
    if include_background {
        spans.push(Span::styled(
            format!("  {}", keybind.print("session_background")),
            Style::default().fg(theme.text),
        ));
        spans.push(Span::styled(
            " background",
            Style::default().fg(theme.text_muted),
        ));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_call(id: &str) -> MessagePart {
        MessagePart::ToolCall {
            id: id.to_string(),
            name: "read".to_string(),
            arguments: "{}".to_string(),
        }
    }

    #[test]
    fn subagent_label_reads_agent_name_from_title() {
        assert_eq!(
            subagent_label("Research the API (@explore subagent)"),
            "Explore"
        );
        assert_eq!(subagent_label("Do a thing (@general subagent)"), "General");
        assert_eq!(subagent_label("A normal session"), "Subagent");
        assert_eq!(subagent_label(""), "Subagent");
    }

    #[test]
    fn assistant_footer_hides_model_name() {
        let theme = crate::theme::Theme::dark();
        let mut msg = message("m1", MessageRole::Assistant, "answer", true);
        msg.mode = Some("build".to_string());
        msg.model = Some("deepseek/deepseek-flash".to_string());
        let messages = vec![msg.clone()];

        let line = assistant_footer(&messages, 0, Some(0), &msg, &theme).expect("footer");
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();

        assert!(
            text.contains("Build"),
            "footer should keep the mode label: {text}"
        );
        assert!(
            !text.contains("deepseek/deepseek-flash"),
            "footer must not render the model name: {text}"
        );
    }

    #[test]
    fn assistant_footer_falls_back_to_agent_when_mode_metadata_missing() {
        let theme = crate::theme::Theme::dark();
        let mut msg = message("m1", MessageRole::Assistant, "provider error", true);
        msg.agent = Some("build".to_string());
        msg.finish = Some("error".to_string());
        let messages = vec![msg.clone()];

        let line = assistant_footer(&messages, 0, Some(0), &msg, &theme).expect("footer");
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();

        assert!(
            text.contains("Build"),
            "footer should use the turn agent when mode is missing: {text}"
        );
        assert!(
            !text.contains("Default"),
            "footer must not fall back to the synthetic Default: {text}"
        );
    }

    #[test]
    fn assistant_footer_inherits_mode_from_nearest_turn() {
        let theme = crate::theme::Theme::dark();
        let mut prior = message("m1", MessageRole::Assistant, "done", true);
        prior.mode = Some("build".to_string());
        prior.finish = Some("stop".to_string());
        let pending = message("m2", MessageRole::Assistant, "streaming", false);
        let messages = vec![prior, pending.clone()];

        let line = assistant_footer(&messages, 1, Some(1), &pending, &theme).expect("footer");
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();

        assert!(
            text.contains("Build"),
            "in-flight turn should inherit the nearest mode: {text}"
        );
        assert!(
            !text.contains("Default"),
            "footer must not fall back to the synthetic Default: {text}"
        );
    }

    #[test]
    fn task_hint_uses_leader_chord_and_muted_suffix() {
        let theme = crate::theme::Theme::dark();
        let keybind = crate::context::KeybindRegistry::new();
        let line = task_view_subagents_line(&theme, &keybind, false);
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(text, "ctrl+x down view subagents");
    }

    #[test]
    fn task_hint_includes_background_when_capability_enabled() {
        let theme = crate::theme::Theme::dark();
        let keybind = crate::context::KeybindRegistry::new();
        let line = task_view_subagents_line(&theme, &keybind, true);
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(text, "ctrl+x down view subagents  ctrl+b background");
    }

    #[test]
    fn tool_run_summary_counts_calls_and_prefers_active_state() {
        let parts = vec![tool_call("one"), tool_call("two"), tool_call("three")];
        let mut results = HashMap::new();
        results.insert("one".to_string(), ("ok".to_string(), false));

        let summary = tool_run_summary(&parts, &results, Some("two"));

        assert_eq!(summary.count, 3);
        assert_eq!(
            summary.state,
            super::super::session_tool::ToolState::Running
        );
        assert!(!summary.denied);
    }

    #[test]
    fn tool_run_summary_surfaces_failures_and_denials() {
        let parts = vec![tool_call("one"), tool_call("two")];
        let mut results = HashMap::new();
        results.insert("one".to_string(), ("permission denied".to_string(), true));
        results.insert("two".to_string(), ("ok".to_string(), false));

        let summary = tool_run_summary(&parts, &results, None);

        assert_eq!(summary.count, 2);
        assert_eq!(summary.state, super::super::session_tool::ToolState::Failed);
        assert!(summary.denied);
    }

    #[test]
    fn tool_run_summary_renders_singular_and_plural_labels() {
        let theme = crate::theme::Theme::dark();
        let singular = super::super::session_tool::render_tool_run_summary(
            1,
            super::super::session_tool::ToolState::Completed,
            false,
            false,
            0,
            true,
            &theme,
        );
        let plural = super::super::session_tool::render_tool_run_summary(
            2,
            super::super::session_tool::ToolState::Completed,
            false,
            false,
            0,
            true,
            &theme,
        );

        let singular_text = singular
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        let plural_text = plural
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();

        assert!(singular_text.contains("1 tool call"));
        assert!(plural_text.contains("2 tool calls"));
    }

    #[test]
    fn tool_call_finish_reasons_keep_running_state_live() {
        assert!(finish_allows_running_tool(None));
        assert!(finish_allows_running_tool(Some("tool-calls")));
        assert!(finish_allows_running_tool(Some("tool_calls")));
        assert!(!finish_allows_running_tool(Some("stop")));
        assert!(!finish_allows_running_tool(Some("abort")));
        assert!(!finish_allows_running_tool(Some("length")));
    }

    #[test]
    fn in_flight_tool_call_with_tool_calls_finish_renders_running_indicator() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.show_tool_calls.write() = true;
        let session_id = "test-session".to_string();
        {
            let mut session_ctx = context.session.write();
            session_ctx.set_status(&session_id, SessionStatus::Running);
            session_ctx.set_messages(
                &session_id,
                vec![Message {
                    id: "m1".to_string(),
                    role: MessageRole::Assistant,
                    content: String::new(),
                    created_at: chrono::Utc::now(),
                    agent: None,
                    model: None,
                    mode: None,
                    // A tool-call step is finalized before its tools execute.
                    finish: Some("tool-calls".to_string()),
                    error: None,
                    completed_at: Some(chrono::Utc::now()),
                    queued: false,
                    acknowledged: false,
                    cost: 0.0,
                    tokens: Default::default(),
                    parts: vec![MessagePart::ToolCall {
                        id: "call-1".to_string(),
                        name: "grep".to_string(),
                        arguments: r#"{"pattern":"TODO","path":"src"}"#.to_string(),
                    }],
                }],
            );
        }

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");

        assert!(
            !row_containing(&terminal, "⠋").is_empty(),
            "in-flight tool row must show an animated glyph"
        );
        assert!(
            !row_containing(&terminal, "running…").is_empty(),
            "in-flight tool row must say running…"
        );
        assert!(
            !row_containing(&terminal, "grep").is_empty(),
            "the tool call itself must be visible"
        );
    }

    fn joined(lines: &[Vec<Span<'static>>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn wrap_spans_moves_whole_words_to_the_next_line() {
        let lines = wrap_spans(vec![Span::raw("hello world foo")], 11);
        assert_eq!(joined(&lines), vec!["hello world", "foo"]);
    }

    #[test]
    fn wrap_spans_hard_breaks_tokens_wider_than_the_line() {
        let lines = wrap_spans(vec![Span::raw("abcdefghij")], 4);
        assert_eq!(joined(&lines), vec!["abcd", "efgh", "ij"]);
    }

    #[test]
    fn wrap_spans_preserves_explicit_newlines() {
        let lines = wrap_spans(vec![Span::raw("one\ntwo")], 10);
        assert_eq!(joined(&lines), vec!["one", "two"]);
    }

    fn draw_session(prompt_hidden: bool) -> (Option<Rect>, String) {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.prompt_hidden.write() = prompt_hidden;
        let mut prompt = Prompt::new(context.clone());
        prompt.set_input("pending draft".to_string());
        let mut session = SessionView::new(context.clone(), "test-session".to_string());

        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        let mut prompt_area = None;
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let draft = prompt.get_input().to_string();
        (prompt_area, draft)
    }

    #[test]
    fn hidden_prompt_reserves_zero_rows_with_a_non_empty_draft() {
        let (prompt_area, draft) = draw_session(true);
        assert!(
            prompt_area.is_none(),
            "hidden prompt must not reserve a render area"
        );
        assert_eq!(draft, "pending draft");
    }

    #[test]
    fn visible_prompt_reserves_rows_with_a_non_empty_draft() {
        let (prompt_area, draft) = draw_session(false);
        assert!(
            prompt_area.is_some(),
            "visible prompt must reserve a render area"
        );
        assert_eq!(draft, "pending draft");
    }

    #[test]
    fn visible_prompt_is_pinned_to_the_bottom_for_a_short_transcript() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.prompt_hidden.write() = false;
        let session_id = "short-pinned-prompt".to_string();
        context.session.write().set_messages(
            &session_id,
            vec![
                message("m1", MessageRole::User, "start prompt", true),
                message("m2", MessageRole::Assistant, "short answer", true),
            ],
        );
        let mut prompt = Prompt::new(context.clone());
        prompt.set_input("pending draft".to_string());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");

        let mut prompt_area = None;
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    prompt_area = session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        let area = prompt_area.expect("visible prompt area");
        let content_bottom = 1 + (24 - 2);
        assert_eq!(
            area.y + area.height,
            content_bottom,
            "a short transcript must keep the prompt pinned to the bottom of the content area"
        );
    }

    #[test]
    fn prompt_stays_pinned_when_scrolled_up_and_toggled() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.prompt_hidden.write() = false;
        let session_id = "scrolled-pinned-prompt".to_string();
        long_session(&session_id, &context, 80);
        let mut prompt = Prompt::new(context.clone());
        prompt.set_input("visible while scrolled".to_string());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");

        for _ in 0..3 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        session.scroll_up_by(50);
        let scrolled_offset = session.scroll_offset();
        assert!(
            scrolled_offset > 0 && scrolled_offset < session.scroll_limits().1,
            "test must be scrolled away from the bottom"
        );

        let content_bottom = 1 + (30 - 2);
        let mut prompt_area = None;
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let area = prompt_area.expect("scrolled-up prompt must stay visible");
        assert_eq!(
            area.y + area.height,
            content_bottom,
            "scrolled-up prompt must stay pinned to the bottom"
        );
        assert_eq!(
            session.scroll_offset(),
            scrolled_offset,
            "showing the pinned prompt must not jump the transcript"
        );

        *context.prompt_hidden.write() = true;
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            prompt_area.is_none(),
            "Ctrl+T hide must still collapse the prompt to zero rows"
        );
        assert_eq!(
            session.scroll_offset(),
            scrolled_offset,
            "hiding the prompt must not jump the transcript"
        );

        *context.prompt_hidden.write() = false;
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let area = prompt_area.expect("toggling the prompt back on must show it");
        assert_eq!(
            area.y + area.height,
            content_bottom,
            "reappearing prompt must be pinned to the bottom while scrolled up"
        );
        assert_eq!(
            session.scroll_offset(),
            scrolled_offset,
            "showing the prompt again must not jump the transcript"
        );
    }

    #[test]
    fn prompt_stays_pinned_while_scrolled_up_for_empty_hidden_and_typed_states() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.prompt_hidden.write() = false;
        let session_id = "typing-scrolled-prompt".to_string();
        long_session(&session_id, &context, 80);
        let mut prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");

        for _ in 0..3 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        session.scroll_up_by(50);
        let scrolled_offset = session.scroll_offset();
        let content_bottom = 1 + (30 - 2);
        let mut prompt_area = None;

        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let area = prompt_area
            .expect("an empty prompt with Ctrl+T visible must stay shown while scrolled up");
        assert_eq!(
            area.y + area.height,
            content_bottom,
            "empty prompt must stay pinned to the bottom while scrolled up"
        );
        assert_eq!(session.scroll_offset(), scrolled_offset);

        *context.prompt_hidden.write() = true;
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            prompt_area.is_none(),
            "Ctrl+T hidden must collapse the prompt to zero rows while scrolled up"
        );
        assert_eq!(session.scroll_offset(), scrolled_offset);

        *context.prompt_hidden.write() = false;
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let area = prompt_area
            .expect("Ctrl+T shown must bring the empty prompt back pinned while scrolled up");
        assert_eq!(area.y + area.height, content_bottom);
        assert_eq!(session.scroll_offset(), scrolled_offset);

        prompt.set_input("typing while scrolled".to_string());
        terminal
            .draw(|frame| {
                prompt_area = session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let area = prompt_area.expect("typing must keep the prompt visible");
        assert_eq!(
            area.y + area.height,
            content_bottom,
            "typing while scrolled up must pin the prompt to the bottom"
        );
        assert_eq!(
            session.scroll_offset(),
            scrolled_offset,
            "typing while scrolled up must not jump the transcript"
        );
    }

    #[test]
    fn header_title_strips_hash_prefix_and_markdown_emphasis() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        for width in [60u16, 100u16] {
            let context = Arc::new(AppContext::new());
            let session_id = context
                .session
                .write()
                .create_session(Some("**Track the bug**".to_string()));
            let prompt = Prompt::new(context.clone());
            let mut session = SessionView::new(context.clone(), session_id);
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).expect("terminal");
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
            assert!(
                row_containing(&terminal, "Track the bug").len() == 1,
                "width {width}: cleaned title must render in the header"
            );
            assert!(
                row_containing(&terminal, "**").is_empty()
                    && row_containing(&terminal, "# Track").is_empty(),
                "width {width}: header must not show markdown emphasis or a # prefix"
            );
        }
    }

    #[test]
    fn header_readout_shows_token_consumption_and_tok_s() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        for width in [60u16, 100u16] {
            let context = Arc::new(AppContext::new());
            let session_id = "header-readout".to_string();
            let mut assistant = message("a1", MessageRole::Assistant, "done", true);
            assistant.created_at = chrono::Utc::now() - chrono::Duration::seconds(5);
            assistant.completed_at = Some(chrono::Utc::now());
            assistant.tokens = crate::context::TokenUsage {
                input: 900,
                output: 300,
                reasoning: 0,
                cache_read: 0,
                cache_write: 0,
            };
            context.session.write().set_messages(
                &session_id,
                vec![message("u1", MessageRole::User, "hello", true), assistant],
            );
            let prompt = Prompt::new(context.clone());
            let mut session = SessionView::new(context.clone(), session_id);
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).expect("terminal");
            for _ in 0..2 {
                terminal
                    .draw(|frame| {
                        session.render(frame, frame.size(), &prompt);
                    })
                    .expect("draw");
            }
            let rows = row_containing(&terminal, "1.2K · 60.0 tok/s");
            assert_eq!(
                rows.len(),
                1,
                "width {width}: header readout must show token consumption and tok/s"
            );
            if width >= 100 {
                assert_eq!(
                    rows[0],
                    row_containing(&terminal, "New Session")[0],
                    "wide terminals must keep the readout on the top-right header row"
                );
            }
        }
    }

    fn message(id: &str, role: MessageRole, text: &str, completed: bool) -> Message {
        Message {
            id: id.to_string(),
            role,
            content: text.to_string(),
            created_at: chrono::Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: completed.then(chrono::Utc::now),
            queued: false,
            acknowledged: false,
            cost: 0.0,
            tokens: Default::default(),
            parts: vec![MessagePart::Text {
                text: text.to_string(),
            }],
        }
    }

    fn row_containing(
        terminal: &ratatui::Terminal<ratatui::backend::TestBackend>,
        needle: &str,
    ) -> Vec<usize> {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .filter(|&y| {
                let mut row = String::new();
                for x in 0..buffer.area.width {
                    row.push_str(buffer.get(x, y).symbol());
                }
                row.contains(needle)
            })
            .map(usize::from)
            .collect()
    }

    #[test]
    fn continuation_prompt_renders_once_in_order_and_stays_put() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "test-session".to_string();
        // The interrupt-then-continue shape: a completed turn, the sent
        // continuation prompt, then the in-flight assistant reply.
        context.session.write().set_messages(
            &session_id,
            vec![
                message("m1", MessageRole::User, "start", true),
                message("m2", MessageRole::Assistant, "first answer", true),
                message("m3", MessageRole::User, "continuation prompt", true),
                message("m4", MessageRole::Assistant, "partial", false),
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");

        // Warm-up draws settle the follow-content layout (rendered line count).
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        let measure = |terminal: &ratatui::Terminal<TestBackend>| {
            let prompt_rows = row_containing(terminal, "continuation prompt");
            assert_eq!(
                prompt_rows.len(),
                1,
                "continuation prompt must render exactly once"
            );
            let answer_rows = row_containing(terminal, "first answer");
            assert!(
                answer_rows
                    .last()
                    .is_some_and(|answer| prompt_rows[0] > *answer),
                "continuation prompt must render after the answer"
            );
            prompt_rows[0]
        };

        let first_row = measure(&terminal);

        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let second_row = measure(&terminal);
        assert_eq!(
            first_row, second_row,
            "continuation prompt must not move across frames"
        );
    }

    #[test]
    fn queued_message_rows_do_not_jitter_while_streaming() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "queued-jitter-regression".to_string();
        let mut messages = vec![
            message("u1", MessageRole::User, "start prompt", true),
            message("a1", MessageRole::Assistant, "first answer", true),
            message("a2", MessageRole::Assistant, "partial", false),
            message("q1", MessageRole::User, "QUEUED-ONE", true),
            message("q2", MessageRole::User, "QUEUED-TWO", true),
            message("q3", MessageRole::User, "QUEUED-THREE", true),
        ];
        context
            .session
            .write()
            .set_messages(&session_id, messages.clone());

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        // A tall terminal keeps the transcript shorter than the pane (unclamped),
        // which is where the one-line pane-sizing lag used to shift queued rows.
        let mut terminal = Terminal::new(TestBackend::new(80, 60)).expect("terminal");
        for _ in 0..3 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        let rows = |terminal: &Terminal<TestBackend>| {
            (
                row_containing(terminal, "QUEUED-ONE"),
                row_containing(terminal, "QUEUED-TWO"),
                row_containing(terminal, "QUEUED-THREE"),
            )
        };

        let mut assistant_text = "partial".to_string();
        for step in 0..8 {
            assistant_text.push_str(&format!("\nline {step}"));
            messages[2].content = assistant_text.clone();
            messages[2].parts = vec![MessagePart::Text {
                text: assistant_text.clone(),
            }];
            context
                .session
                .write()
                .set_messages(&session_id, messages.clone());

            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
            let after_stream = rows(&terminal);

            // A redraw with no new content must not move the queued rows.
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
            let settled = rows(&terminal);

            assert_eq!(
                after_stream, settled,
                "queued rows must not move on a no-op redraw (step {step}): \
                 {after_stream:?} vs {settled:?}"
            );
            assert!(
                session.rendered_line_count <= session.messages_viewport_height,
                "test must stay in the unclamped regime (step {step})"
            );
        }
        assert_eq!(
            session.scroll_offset, 0,
            "an unclamped transcript must not scroll"
        );
    }

    #[test]
    fn queued_messages_render_below_the_live_assistant_turn() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "queued-order".to_string();
        let mut q1 = message("q1", MessageRole::User, "QUEUE-ONE", true);
        q1.queued = true;
        let mut q2 = message("q2", MessageRole::User, "QUEUE-TWO", true);
        q2.queued = true;
        context
            .session
            .write()
            .set_status(&session_id, SessionStatus::Running);
        context.session.write().set_messages(
            &session_id,
            vec![
                message("u1", MessageRole::User, "start prompt", true),
                message("a1", MessageRole::Assistant, "first answer", true),
                message("a2", MessageRole::Assistant, "LIVE-BUILD-TEXT", false),
                q1,
                q2,
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 40)).expect("terminal");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");

        let queue_one = row_containing(&terminal, "QUEUE-ONE");
        let queue_two = row_containing(&terminal, "QUEUE-TWO");
        let build = row_containing(&terminal, "LIVE-BUILD-TEXT");
        assert!(!queue_one.is_empty(), "queued message must be visible");
        assert!(!queue_two.is_empty(), "queued message must be visible");
        assert!(!build.is_empty(), "live assistant turn must be visible");
        let build_bottom = *build.iter().max().expect("live turn rows");
        assert!(
            queue_one.iter().all(|row| *row > build_bottom),
            "queue row {queue_one:?} must render below the live turn {build:?}"
        );
        assert!(
            queue_two.iter().all(|row| *row > build_bottom),
            "queue row {queue_two:?} must render below the live turn {build:?}"
        );
        assert!(
            !row_containing(&terminal, "will be considered").is_empty(),
            "pending queue rows must keep the acknowledgement footer"
        );
    }

    #[test]
    fn queued_message_stays_below_a_finalized_tool_call_turn() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "queued-tool-phase".to_string();
        let mut queued = message("q1", MessageRole::User, "QUEUE-DURING-TOOL", true);
        queued.queued = true;

        // A tool-call step is finalized before its tools execute, so the
        // pending-assistant index is None while the tool row is still live.
        let mut assistant = message("a1", MessageRole::Assistant, "BUILD-STEP", true);
        assistant.finish = Some("tool-calls".to_string());
        assistant.completed_at = Some(chrono::Utc::now());
        assistant.parts = vec![
            MessagePart::Text {
                text: "BUILD-STEP".to_string(),
            },
            MessagePart::ToolCall {
                id: "call-1".to_string(),
                name: "grep".to_string(),
                arguments: r#"{"pattern":"TODO"}"#.to_string(),
            },
        ];

        context
            .session
            .write()
            .set_status(&session_id, SessionStatus::Running);
        context.session.write().set_messages(
            &session_id,
            vec![
                message("u1", MessageRole::User, "start prompt", true),
                assistant,
                queued,
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");

        let queue_rows = row_containing(&terminal, "QUEUE-DURING-TOOL");
        let build_rows = row_containing(&terminal, "BUILD-STEP");
        assert!(!queue_rows.is_empty() && !build_rows.is_empty());
        assert!(
            queue_rows[0] > *build_rows.iter().max().expect("live turn rows"),
            "queue row {queue_rows:?} must render below the live tool-call turn {build_rows:?}"
        );
        assert!(
            !row_containing(&terminal, "will be considered").is_empty(),
            "a queued message during a tool call must keep the acknowledgement footer"
        );
    }

    #[test]
    fn queued_message_renders_below_a_live_thinking_block() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.show_thinking.write() = true;
        let session_id = "queued-thinking".to_string();
        context
            .session
            .write()
            .set_status(&session_id, SessionStatus::Running);

        let mut assistant = message("a1", MessageRole::Assistant, "", false);
        assistant.parts = vec![MessagePart::Reasoning {
            text: "THINKING-BEFORE-QUEUE".to_string(),
        }];

        let mut queued = message("q1", MessageRole::User, "QUEUE-DURING-THINKING", true);
        queued.queued = true;

        context.session.write().set_messages(
            &session_id,
            vec![
                message("u1", MessageRole::User, "start prompt", true),
                assistant,
                queued,
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 40)).expect("terminal");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");

        let thinking_rows = row_containing(&terminal, "THINKING-BEFORE-QUEUE");
        let queued_rows = row_containing(&terminal, "QUEUE-DURING-THINKING");
        assert!(!thinking_rows.is_empty(), "thinking block must be visible");
        assert!(!queued_rows.is_empty(), "queued message must be visible");
        assert!(
            thinking_rows
                .iter()
                .all(|row| *row < *queued_rows.iter().min().expect("queued rows")),
            "queued row {queued_rows:?} must render below the thinking block {thinking_rows:?}"
        );
        assert!(
            !row_containing(&terminal, "will be considered").is_empty(),
            "a queued message below the thinking block must keep the acknowledgement footer"
        );
    }

    #[test]
    fn ingested_message_returns_to_transcript_order_and_drops_the_badge() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "queued-ingested".to_string();
        // The server consumed the queued prompt: the marker is gone, the prior
        // turn completed, and the next assistant turn is streaming.
        context
            .session
            .write()
            .set_status(&session_id, SessionStatus::Running);
        context.session.write().set_messages(
            &session_id,
            vec![
                message("u1", MessageRole::User, "start prompt", true),
                message("a1", MessageRole::Assistant, "first answer", true),
                message("q1", MessageRole::User, "INGESTED-PROMPT", true),
                message("a2", MessageRole::Assistant, "NEXT-BUILD-TEXT", false),
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 40)).expect("terminal");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");

        let ingested = row_containing(&terminal, "INGESTED-PROMPT");
        let next_build = row_containing(&terminal, "NEXT-BUILD-TEXT");
        assert!(!ingested.is_empty() && !next_build.is_empty());
        assert!(
            ingested[0] < next_build[0],
            "ingested prompt must sit above the assistant turn it started"
        );
        assert!(
            row_containing(&terminal, "will be considered").is_empty(),
            "an ingested prompt must not keep the queued acknowledgement footer"
        );
    }

    #[test]
    fn queued_strip_aligns_with_the_prompt_input_border_and_uses_build_orange() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.prompt_hidden.write() = false;
        let session_id = "queued-align".to_string();
        let mut queued = message("q1", MessageRole::User, "QUEUE-ALIGN-TEXT", true);
        queued.queued = true;
        context.session.write().set_messages(
            &session_id,
            vec![
                message("u1", MessageRole::User, "start prompt", true),
                message("a1", MessageRole::Assistant, "answer", true),
                queued,
            ],
        );

        let mut prompt = Prompt::new(context.clone());
        prompt.set_input("align prompt".to_string());
        let mut session = SessionView::new(context.clone(), session_id);
        let mut terminal = Terminal::new(TestBackend::new(80, 40)).expect("terminal");
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        let column_of = |needle: &str, glyph: &str| -> u16 {
            let buffer = terminal.backend().buffer();
            let y = row_containing(&terminal, needle)[0] as u16;
            (0..buffer.area.width)
                .find(|&x| buffer.get(x, y).symbol() == glyph)
                .expect("glyph in row")
        };

        let queued_col = column_of("QUEUE-ALIGN-TEXT", "┃");
        let prompt_col = column_of("align prompt", "┃");
        assert_eq!(
            queued_col, prompt_col,
            "queued strip must align with the prompt input border"
        );

        let buffer = terminal.backend().buffer();
        let y = row_containing(&terminal, "QUEUE-ALIGN-TEXT")[0] as u16;
        let build_orange = context.theme.read().warning;
        assert_eq!(
            buffer.get(queued_col, y).fg,
            build_orange,
            "queued strip must use the standard build indicator orange"
        );
    }

    fn long_session(session_id: &str, context: &Arc<AppContext>, count: usize) {
        let messages: Vec<Message> = (0..count)
            .map(|i| {
                let role = if i % 2 == 0 {
                    MessageRole::User
                } else {
                    MessageRole::Assistant
                };
                message(
                    &format!("m{i}"),
                    role,
                    &format!("message body number {i}"),
                    true,
                )
            })
            .collect();
        context.session.write().set_messages(session_id, messages);
    }

    #[test]
    fn per_frame_layout_is_bounded_by_the_window_not_history_size() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        use std::sync::atomic::Ordering;

        let context = Arc::new(AppContext::new());
        let session_id = "long-session".to_string();
        long_session(&session_id, &context, 2000);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");

        // Warm-up draws seed the per-message height cache (one full layout).
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        assert!(
            session.rendered_line_count > 2000,
            "scroll semantics must still use the whole-session line total"
        );

        LAYOUT_RENDERS.store(0, Ordering::Relaxed);
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        let laid_out = LAYOUT_RENDERS.load(Ordering::Relaxed);

        assert!(laid_out > 0, "the visible window must still be laid out");
        assert!(
            laid_out < 100,
            "per-frame layout must be bounded by the window, laid out {laid_out} of 2000 messages"
        );
    }

    #[test]
    fn timeline_jump_to_pre_cutoff_message_renders_it() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "jump-session".to_string();
        let mut messages = vec![message("m0", MessageRole::User, "OLDEST-MARKER", true)];
        for i in 1..200 {
            let role = if i % 2 == 0 {
                MessageRole::User
            } else {
                MessageRole::Assistant
            };
            messages.push(message(
                &format!("m{i}"),
                role,
                &format!("filler body number {i}"),
                true,
            ));
        }
        messages[50] = message("m50", MessageRole::Assistant, "MIDDLE-CUTOFF-MARKER", true);
        context.session.write().set_messages(&session_id, messages);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");

        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        // Move to the newest message so older messages fall outside the window.
        session.scroll_to_message("m199");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            row_containing(&terminal, "OLDEST-MARKER").is_empty(),
            "oldest message must be outside the render window before the jump"
        );
        assert!(
            row_containing(&terminal, "MIDDLE-CUTOFF-MARKER").is_empty(),
            "middle message must be outside the render window before the jump"
        );

        // A timeline jump to a mid-history message must re-anchor the window and
        // display that message, not merely move an abstract offset.
        session.scroll_to_message("m50");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            !row_containing(&terminal, "MIDDLE-CUTOFF-MARKER").is_empty(),
            "timeline jump must render the pre-cutoff message"
        );

        // A jump to the very oldest message must also render it.
        session.scroll_to_message("m0");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            !row_containing(&terminal, "OLDEST-MARKER").is_empty(),
            "timeline jump to the top must render the oldest message"
        );
    }

    #[test]
    fn follow_tail_keeps_newest_content_visible_under_windowing() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "follow-session".to_string();
        long_session(&session_id, &context, 80);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        for _ in 0..3 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        // While pinned near the bottom, newly streamed content must stay visible.
        context.session.write().add_message(
            &session_id,
            message("m80", MessageRole::Assistant, "NEWEST-TAIL-MARKER", true),
        );
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        assert!(
            !row_containing(&terminal, "NEWEST-TAIL-MARKER").is_empty(),
            "follow must keep the newest content pinned at the bottom"
        );
    }

    #[test]
    fn scroll_to_bottom_jumps_to_max_offset_and_resumes_follow() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "bottom-session".to_string();
        long_session(&session_id, &context, 80);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        for _ in 0..3 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        session.scroll_up_by(50);
        assert!(
            session.scroll_offset() < session.scroll_limits().1,
            "scrolling up must move away from the bottom"
        );

        session.scroll_to_bottom();
        assert_eq!(
            session.scroll_offset(),
            session.scroll_limits().1,
            "scroll_to_bottom must land on the max offset"
        );
    }

    #[test]
    fn scrolling_up_pages_in_older_content_under_windowing() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "scroll-session".to_string();
        let mut messages = vec![message("m0", MessageRole::User, "OLDEST-MARKER", true)];
        for i in 1..200 {
            let role = if i % 2 == 0 {
                MessageRole::User
            } else {
                MessageRole::Assistant
            };
            messages.push(message(
                &format!("m{i}"),
                role,
                &format!("filler body number {i}"),
                true,
            ));
        }
        context.session.write().set_messages(&session_id, messages);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        assert!(
            row_containing(&terminal, "OLDEST-MARKER").is_empty(),
            "oldest message starts outside the window at the bottom"
        );

        session.scroll_up_by(10_000);
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            !row_containing(&terminal, "OLDEST-MARKER").is_empty(),
            "scrolling up must page older content into the window"
        );
    }

    #[test]
    fn windowed_toggle_click_hits_visible_block() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.show_thinking.write() = true;
        let session_id = "click-session".to_string();
        let reasoning = "thinking line\n".repeat(40);
        let msg = Message {
            id: "m0".to_string(),
            role: MessageRole::Assistant,
            content: String::new(),
            created_at: chrono::Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: Some("stop".to_string()),
            error: None,
            completed_at: Some(chrono::Utc::now()),
            queued: false,
            acknowledged: false,
            cost: 0.0,
            tokens: Default::default(),
            parts: vec![
                MessagePart::Reasoning { text: reasoning },
                MessagePart::Text {
                    text: "answer".to_string(),
                },
            ],
        };
        context.session.write().set_messages(&session_id, vec![msg]);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        let area = session.last_messages_area.expect("messages area");
        let top = session.scroll_offset;
        let bottom = top + usize::from(area.height);
        let hit = session
            .thinking_toggle_hits
            .iter()
            .find(|hit| hit.start_line < bottom && hit.end_line >= top)
            .expect("a visible reasoning toggle hit");
        let line_index = hit.start_line.max(top);
        let row = area.y + (line_index - top) as u16;

        assert!(
            session.handle_click(area.x + 1, row),
            "click on a windowed toggle line must still toggle the block"
        );
    }

    fn reasoning_message(id: &str, reasoning: &str) -> Message {
        Message {
            id: id.to_string(),
            role: MessageRole::Assistant,
            content: String::new(),
            created_at: chrono::Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: Some(chrono::Utc::now()),
            queued: false,
            acknowledged: false,
            cost: 0.0,
            tokens: Default::default(),
            parts: vec![MessagePart::Reasoning {
                text: reasoning.to_string(),
            }],
        }
    }

    fn compaction_message(id: &str, summary: &str) -> Message {
        Message {
            id: id.to_string(),
            role: MessageRole::Assistant,
            content: String::new(),
            created_at: chrono::Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: Some(chrono::Utc::now()),
            queued: false,
            acknowledged: false,
            cost: 0.0,
            tokens: Default::default(),
            parts: vec![MessagePart::Compaction {
                summary: summary.to_string(),
            }],
        }
    }

    #[test]
    fn clicking_the_visible_thinking_affordances_toggles_the_block() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.show_thinking.write() = true;
        let session_id = "test-session".to_string();
        context.session.write().set_messages(
            &session_id,
            vec![reasoning_message(
                "m1",
                "First line\nSecond line\nThird line",
            )],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");

        fn draw(terminal: &mut Terminal<TestBackend>, session: &mut SessionView, prompt: &Prompt) {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), prompt);
                })
                .expect("draw");
        }

        // Warm-up draws settle the layout.
        draw(&mut terminal, &mut session, &prompt);
        draw(&mut terminal, &mut session, &prompt);

        let hint_rows = row_containing(&terminal, "[click to collapse]");
        assert_eq!(
            hint_rows.len(),
            1,
            "expanded reasoning should show the collapse hint"
        );
        let hint_row = u16::try_from(hint_rows[0]).expect("row fits u16");
        let col = session
            .last_messages_area
            .expect("messages area")
            .x
            .saturating_add(1);
        assert!(
            session.handle_click(col, hint_row),
            "clicking the [click to collapse] hint must register as a toggle"
        );

        draw(&mut terminal, &mut session, &prompt);
        assert!(
            row_containing(&terminal, "[click to collapse]").is_empty(),
            "block must collapse after clicking the hint"
        );
        let header_rows = row_containing(&terminal, "▶ Thinking");
        assert_eq!(header_rows.len(), 1, "collapsed reasoning shows its header");
        let header_row = u16::try_from(header_rows[0]).expect("row fits u16");
        assert!(
            session.handle_click(col, header_row),
            "clicking the Thinking header must register as a toggle"
        );

        draw(&mut terminal, &mut session, &prompt);
        assert_eq!(
            row_containing(&terminal, "[click to collapse]").len(),
            1,
            "block must expand again after clicking the header"
        );
    }

    #[test]
    fn compaction_block_shows_metadata_and_toggles_the_full_injected_summary() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "test-session".to_string();
        let summary = format!(
            "Compacted 3 messages. Retained: pending user prompt.\n\n## Goal\nFix the compaction view.\n\n## Recent conversation\nAssistant: {}\n\nEND_OF_SUMMARY_MARKER",
            "detail ".repeat(110)
        );
        context.session.write().set_messages(
            &session_id,
            vec![
                compaction_message("m1", &summary),
                message("m2", MessageRole::User, "follow up", false),
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).expect("terminal");

        fn draw(terminal: &mut Terminal<TestBackend>, session: &mut SessionView, prompt: &Prompt) {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), prompt);
                })
                .expect("draw");
        }

        draw(&mut terminal, &mut session, &prompt);
        draw(&mut terminal, &mut session, &prompt);

        assert_eq!(
            row_containing(&terminal, "Session compacted").len(),
            1,
            "collapsed compaction block shows its header"
        );
        assert_eq!(
            row_containing(&terminal, "3 messages compacted").len(),
            1,
            "brief metadata must show what was compacted"
        );
        assert_eq!(
            row_containing(&terminal, "kept summary + pending prompt").len(),
            1,
            "brief metadata must show what survived"
        );
        assert!(
            !row_containing(&terminal, "tokens").is_empty(),
            "post-compaction token estimate must be visible"
        );
        assert!(
            row_containing(&terminal, "Injected context:").is_empty(),
            "the full injection stays collapsed by default"
        );
        assert!(
            row_containing(&terminal, "END_OF_SUMMARY_MARKER").is_empty(),
            "full summary is hidden while collapsed"
        );

        let area = session.last_messages_area.expect("messages area");
        let header_row = u16::try_from(row_containing(&terminal, "Session compacted")[0])
            .expect("header row fits u16");
        assert!(
            session.handle_click(area.x + 1, header_row),
            "clicking the header must toggle the compaction block"
        );
        assert!(
            session.expanded_compactions.contains("m1"),
            "header click must mark the compaction block expanded; hits={:?}, row={header_row}",
            session.compaction_toggle_hits
        );
        draw(&mut terminal, &mut session, &prompt);

        assert_eq!(
            row_containing(&terminal, "Injected context:").len(),
            1,
            "expanded compaction block labels the injected context"
        );
        assert_eq!(
            row_containing(&terminal, "END_OF_SUMMARY_MARKER").len(),
            1,
            "the full injected summary must be rendered, not truncated at 500 chars"
        );
        assert_eq!(
            row_containing(&terminal, "[click to collapse]").len(),
            1,
            "expanded compaction block shows the collapse hint"
        );

        let footer_row = u16::try_from(row_containing(&terminal, "[click to collapse]")[0])
            .expect("footer row fits u16");
        assert!(
            session.handle_click(area.x + 1, footer_row),
            "clicking the collapse hint must toggle the compaction block"
        );
        draw(&mut terminal, &mut session, &prompt);

        assert!(
            row_containing(&terminal, "Injected context:").is_empty(),
            "collapsed block hides the injected context"
        );
        assert!(
            row_containing(&terminal, "END_OF_SUMMARY_MARKER").is_empty(),
            "collapsed block hides the full summary"
        );
        assert_eq!(
            row_containing(&terminal, "[click to expand injected context]").len(),
            1,
            "collapsed block shows the expand hint"
        );
    }

    #[test]
    fn clicking_a_concealed_reasoning_code_block_expands_it_in_place() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.show_thinking.write() = true;
        let session_id = "test-session".to_string();
        context.session.write().set_messages(
            &session_id,
            vec![reasoning_message(
                "m1",
                "before\n```rust\nfn main() {}\n```\nafter",
            )],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");

        fn draw(terminal: &mut Terminal<TestBackend>, session: &mut SessionView, prompt: &Prompt) {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), prompt);
                })
                .expect("draw");
        }

        draw(&mut terminal, &mut session, &prompt);
        draw(&mut terminal, &mut session, &prompt);

        assert_eq!(
            row_containing(&terminal, "▶ [rust - 1 lines]").len(),
            1,
            "collapsed inner code block should show its summary"
        );
        assert!(
            row_containing(&terminal, "fn main").is_empty(),
            "code must stay hidden until expanded"
        );

        let summary_row =
            u16::try_from(row_containing(&terminal, "▶ [rust - 1 lines]")[0]).expect("fits u16");
        let area = session.last_messages_area.expect("messages area");
        assert!(
            session.handle_click(area.x + 1, summary_row),
            "clicking the concealed code summary must register as a toggle"
        );

        draw(&mut terminal, &mut session, &prompt);
        assert!(
            !row_containing(&terminal, "fn main").is_empty(),
            "expanded inner code block must render its source"
        );
        assert!(
            row_containing(&terminal, "▶ [rust - 1 lines]").is_empty(),
            "summary is replaced by the expanded block"
        );
        assert_eq!(
            row_containing(&terminal, "[click to collapse]").len(),
            1,
            "the enclosing thinking block must remain expanded"
        );

        let label_row = u16::try_from(row_containing(&terminal, "▾")[0]).expect("fits u16");
        assert!(
            session.handle_click(area.x + 1, label_row),
            "clicking the expanded label must collapse the inner block"
        );
        draw(&mut terminal, &mut session, &prompt);
        assert_eq!(
            row_containing(&terminal, "▶ [rust - 1 lines]").len(),
            1,
            "inner block collapses back to its summary"
        );
        assert!(
            row_containing(&terminal, "fn main").is_empty(),
            "collapsed inner block hides its source again"
        );
    }

    fn rendered_code_rows(text: &str, width: usize) -> Vec<CopyRow> {
        let theme = crate::theme::Theme::dark();
        let rendered = crate::components::session_text::render_text_part_with_code(
            text,
            &theme,
            theme.primary,
        );
        let lines = paint_block_lines(rendered.lines, theme.background_panel, theme.primary, width);
        copy_rows_for_message(&lines, &rendered.code_blocks)
    }

    fn code_starts(rows: &[CopyRow]) -> Vec<&str> {
        rows.iter()
            .filter_map(|row| match row {
                CopyRow::CodeStart(raw) => Some(raw.as_str()),
                _ => None,
            })
            .collect()
    }

    fn rendered_rows_with_text(text: &str, width: usize) -> Vec<(String, CopyRow)> {
        let theme = crate::theme::Theme::dark();
        let rendered = crate::components::session_text::render_text_part_with_code(
            text,
            &theme,
            theme.primary,
        );
        let lines = paint_block_lines(rendered.lines, theme.background_panel, theme.primary, width);
        let rows = copy_rows_for_message(&lines, &rendered.code_blocks);
        lines.iter().map(line_plain_text).zip(rows).collect()
    }

    #[test]
    fn fenced_code_copy_rows_use_raw_source_with_indentation() {
        let text = "```bash\nsudo sh -c \"zgrep -h 'pharos/add_funds'\" \\\n  | grep '\"request\": \"POST'\n```";
        let rows = rendered_code_rows(text, 200);

        assert_eq!(
            code_starts(&rows),
            vec![
                "sudo sh -c \"zgrep -h 'pharos/add_funds'\" \\",
                "  | grep '\"request\": \"POST'",
            ],
            "code rows must copy source lines, including authored indentation"
        );
        assert!(
            rows.iter().any(CopyRow::is_chrome),
            "frame rows must be classified as chrome"
        );
        assert!(
            !rows
                .iter()
                .any(|row| matches!(row, CopyRow::CodeStart(raw) if raw.contains('│'))),
            "the gutter must never leak into copied source"
        );
    }

    #[test]
    fn wrapped_code_copy_row_yields_one_full_source_line() {
        let text = "```bash\nsudo sh -c 'zgrep -h pharos/add_funds /var/log/nginx/api_external-access.log*'\n```";
        let rows = rendered_code_rows(text, 40);

        assert_eq!(
            code_starts(&rows),
            vec!["sudo sh -c 'zgrep -h pharos/add_funds /var/log/nginx/api_external-access.log*'"],
            "a soft-wrapped source line must stay one copied line"
        );
        assert!(
            rows.iter()
                .any(|row| matches!(row, CopyRow::CodeContinuation)),
            "wrapped rows must be classified as continuations"
        );
    }

    #[test]
    fn fenced_code_copy_plan_handles_multiple_blocks_in_one_message() {
        let text = "Run it with the project's Python 2.7 environment:\n\n```bash\npython manage.py export_appointments_csv\n```\n\nOr specify dates/output:\n\n```bash\npython manage.py export_appointments_csv \\\n  --start 2025-01-01 \\\n  --end 2026-06-30 \\\n  --output ~/exports/appointments_2025-01-01_to_2026-06-30.csv\n```";
        let expected = vec![
            "python manage.py export_appointments_csv",
            "python manage.py export_appointments_csv \\",
            "  --start 2025-01-01 \\",
            "  --end 2026-06-30 \\",
            "  --output ~/exports/appointments_2025-01-01_to_2026-06-30.csv",
        ];

        for width in [200usize, 60] {
            let rows_with_text = rendered_rows_with_text(text, width);
            let rows: Vec<CopyRow> = rows_with_text.iter().map(|(_, row)| row.clone()).collect();
            assert_eq!(
                code_starts(&rows),
                expected,
                "width {width}: every block must pair with its own source lines"
            );
            assert!(
                !rows
                    .iter()
                    .any(|row| matches!(row, CopyRow::CodeStart(raw) if raw.is_empty())),
                "width {width}: the second block must not emit empty source rows"
            );
            for (text, row) in &rows_with_text {
                if text.contains('╭') || text.contains('╰') {
                    assert!(
                        row.is_chrome(),
                        "width {width}: fence row must be chrome, got {row:?} for {text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn prose_after_a_fenced_block_stays_normal() {
        let rows = rendered_rows_with_text("```bash\necho hi\n```\n\nAfter the block.", 120);
        let after = rows
            .iter()
            .find(|(text, _)| text.contains("After the block"))
            .expect("prose row");
        assert_eq!(
            after.1,
            CopyRow::Normal,
            "a closing fence must end the code region before following prose"
        );
    }

    #[test]
    fn prose_rows_are_not_reclassified_as_code() {
        let text = "A short prose answer with `inline code`.";
        let rows = rendered_code_rows(text, 120);
        assert!(
            rows.iter().all(|row| matches!(row, CopyRow::Normal)),
            "prose must keep normal selection-copy behavior"
        );
    }

    #[test]
    fn painted_session_exposes_code_copy_rows_and_chrome() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "test-session".to_string();
        let text = "```bash\nsudo sh -c \"x\" \\\n  | grep y\n```";
        context.session.write().set_messages(
            &session_id,
            vec![
                message("m1", MessageRole::User, "run this", true),
                message("m2", MessageRole::Assistant, text, true),
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("terminal");

        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        let header_rows = row_containing(&terminal, "╭ bash");
        assert_eq!(header_rows.len(), 1, "code frame header must render");
        assert!(
            session.is_code_chrome_screen_row(header_rows[0] as u16),
            "frame header must be marked as non-copyable chrome"
        );

        let code_line = session
            .copy_rows
            .iter()
            .find_map(|(line, row)| match row {
                CopyRow::CodeStart(raw) if raw == "  | grep y" => Some(*line),
                _ => None,
            })
            .expect("source line copy row");
        let area = session.messages_area().expect("messages area");
        let row = area.y + (code_line - session.scroll_offset) as u16;
        assert!(
            !session.is_code_chrome_screen_row(row),
            "code body rows must stay highlightable"
        );
        assert!(
            matches!(session.copy_row(code_line), Some(CopyRow::CodeStart(raw)) if raw == "  | grep y"),
            "window mapping must keep the raw source line"
        );
    }

    #[test]
    fn click_on_a_message_targets_message_actions() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "test-session".to_string();
        context.session.write().set_messages(
            &session_id,
            vec![
                message("m1", MessageRole::User, "hello from the user", true),
                message("m2", MessageRole::Assistant, "assistant reply", true),
            ],
        );

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }

        let area = session.messages_area().expect("messages area");
        let row = row_containing(&terminal, "hello from the user")[0] as u16;
        assert!(row >= area.y && row < area.y + area.height);

        // A plain message click is not consumed as a toggle; it records the
        // target so the app can open Message Actions on mouse-up.
        assert!(!session.handle_click(area.x + 1, row));
        assert_eq!(session.take_pending_message_click().as_deref(), Some("m1"));
        assert_eq!(session.focused_message(), Some("m1"));
        assert_eq!(session.take_pending_message_click(), None);
    }

    #[test]
    fn scrolled_click_maps_to_the_correct_message() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "scrolled-click-session".to_string();
        let messages: Vec<Message> = (0..200)
            .map(|i| {
                let role = if i % 2 == 0 {
                    MessageRole::User
                } else {
                    MessageRole::Assistant
                };
                message(&format!("m{i}"), role, &format!("unique-body-{i:04}"), true)
            })
            .collect();
        context.session.write().set_messages(&session_id, messages);

        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("terminal");
        for _ in 0..2 {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), &prompt);
                })
                .expect("draw");
        }
        session.scroll_to_bottom();
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");

        let area = session.messages_area().expect("messages area");
        assert!(
            session.scroll_offset() > 0,
            "the session must be scrolled so the window offset is non-zero"
        );

        // Find a message that is actually visible in the scrolled window and
        // click the row its text occupies. The resolved target must be that
        // message (regression: BUG-106 indexed the window-relative map with an
        // absolute line and returned None or the wrong message).
        let mut target = None;
        for i in (0..200).rev() {
            let token = format!("unique-body-{i:04}");
            if let Some(&row) = row_containing(&terminal, &token).first() {
                target = Some((row as u16, format!("m{i}")));
                break;
            }
        }
        let (row, expected) = target.expect("a visible message row in the scrolled window");
        assert!(row >= area.y && row < area.y + area.height);
        assert!(
            !session.handle_click(area.x + 1, row),
            "a plain message click is not a toggle"
        );
        assert_eq!(
            session.take_pending_message_click(),
            Some(expected.clone()),
            "a click on a scrolled message must target that exact message"
        );
        // Hover resolves the same message at the same point (shared mapping).
        assert_eq!(
            session.message_at_screen(area.x + 1, row).as_deref(),
            Some(expected.as_str())
        );

        // The first and last visible rows must map consistently too (they may
        // be spacing rows with no message, which is fine as long as both sides
        // agree on the absolute -> window translation).
        for row in [area.y, area.y + area.height - 1] {
            let line = session.scroll_offset() + usize::from(row - area.y);
            let expected = session
                .line_to_message
                .get(line.saturating_sub(session.window_start_line))
                .cloned()
                .flatten();
            assert!(!session.handle_click(area.x + 1, row));
            assert_eq!(session.take_pending_message_click(), expected);
        }
    }

    #[test]
    fn message_sig_changes_when_hover_or_selection_targets_the_message() {
        use crate::context::KeybindRegistry;

        let theme = crate::theme::Theme::dark();
        let msgs = vec![
            message("m1", MessageRole::User, "hello", true),
            message("m2", MessageRole::Assistant, "reply", true),
        ];
        let collapsed = HashSet::new();
        let expanded = HashSet::new();
        let expanded_code = HashSet::new();
        let keybind = KeybindRegistry::new();

        let make_ctx =
            |focused: Option<&'static str>, hovered: Option<&'static str>| MessageRenderCtx {
                messages: &msgs,
                focused_message: focused,
                hovered_message: hovered,
                last_assistant_idx: Some(1),
                pending_assistant_idx: None,
                theme: &theme,
                user_bg: message_palette::user_message_bg(&theme),
                assistant_bg: message_palette::assistant_message_bg(&theme),
                thinking_bg: message_palette::thinking_message_bg(&theme),
                assistant_border: message_palette::assistant_border_color(&theme),
                thinking_border: message_palette::thinking_border_color(&theme),
                show_thinking: false,
                show_timestamps: false,
                show_tool_calls: false,
                show_tool_details: false,
                show_terminal_output: false,
                semantic_hl: false,
                collapsed_reasoning: &collapsed,
                expanded_reasoning_code: &expanded_code,
                expanded_tool_calls: &expanded,
                expanded_compactions: &expanded,
                keybind: &keybind,
                include_background_subagents: false,
                content_width: 80,
                context_window: 0,
                activity_frame: 0,
                animations_enabled: true,
                session_active: false,
                awaiting_input: false,
            };

        let base = message_sig(&make_ctx(None, None), &msgs[0], 0, 0);
        let hovered = message_sig(&make_ctx(None, Some("m1")), &msgs[0], 0, 0);
        let selected = message_sig(&make_ctx(Some("m1"), None), &msgs[0], 0, 0);
        assert_ne!(base, hovered, "hover must bust this message's cache");
        assert_ne!(base, selected, "selection must bust this message's cache");

        // Another message's hover/selection must not invalidate this one.
        let other = message_sig(&make_ctx(Some("m2"), Some("m2")), &msgs[0], 0, 0);
        assert_eq!(base, other);
        assert_eq!(
            base,
            message_sig(&make_ctx(None, None), &msgs[0], 0, 0),
            "identical emphasis state must hash identically"
        );
    }

    #[test]
    fn user_message_render_paints_grey_hover_and_selected_orange_bar() {
        use crate::components::message_palette as palette;
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        let session_id = "style-session".to_string();
        context.session.write().set_messages(
            &session_id,
            vec![message("m1", MessageRole::User, "hello world", true)],
        );
        let theme = context.theme.read().clone();
        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(60, 20)).expect("terminal");
        fn draw(terminal: &mut Terminal<TestBackend>, session: &mut SessionView, prompt: &Prompt) {
            terminal
                .draw(|frame| {
                    session.render(frame, frame.size(), prompt);
                })
                .expect("draw");
        }
        draw(&mut terminal, &mut session, &prompt);
        draw(&mut terminal, &mut session, &prompt);

        let area = session.messages_area().expect("messages area");
        let sample_x = area.x + 4;

        let row = row_containing(&terminal, "hello world")[0] as u16;
        assert_eq!(
            terminal.backend().buffer().get(sample_x, row).bg,
            palette::user_message_bg(&theme),
            "default user message must use the grey user background"
        );

        assert!(session.set_hovered_message(Some("m1".to_string())));
        draw(&mut terminal, &mut session, &prompt);
        let row = row_containing(&terminal, "hello world")[0] as u16;
        assert_eq!(
            terminal.backend().buffer().get(sample_x, row).bg,
            palette::user_message_hover_bg(&theme),
            "hover must lighten the user message background"
        );

        assert!(session.set_hovered_message(None));
        session.scroll_to_message("m1");
        draw(&mut terminal, &mut session, &prompt);
        let row = row_containing(&terminal, "hello world")[0] as u16;
        let buffer = terminal.backend().buffer();
        assert_eq!(
            buffer.get(sample_x, row).bg,
            palette::selected_message_bg(&theme),
            "selected message must use the selected background"
        );
        let frame = buffer.get(area.x, row);
        assert_eq!(
            frame.symbol(),
            "┃",
            "selected message shows the orange bar glyph"
        );
        assert_eq!(
            frame.fg,
            palette::selected_message_border(&theme),
            "selected message bar must be the accent orange"
        );
    }

    #[test]
    fn scroll_to_message_updates_focused_message() {
        let context = Arc::new(AppContext::new());
        let session_id = "test-session".to_string();
        context.session.write().set_messages(
            &session_id,
            vec![
                message("m1", MessageRole::User, "first", true),
                message("m2", MessageRole::Assistant, "second", true),
            ],
        );
        let mut session = SessionView::new(context.clone(), session_id.clone());
        session.scroll_to_message("m2");
        assert_eq!(session.focused_message(), Some("m2"));
    }

    #[test]
    fn page_edge_and_loading_indicator_are_bounded_to_loaded_page() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let context = Arc::new(AppContext::new());
        *context.show_header.write() = false;
        let session_id = "paged-view".to_string();
        let messages: Vec<Message> = (0..20)
            .map(|i| {
                message(
                    &format!("p{i}"),
                    if i % 2 == 0 {
                        MessageRole::User
                    } else {
                        MessageRole::Assistant
                    },
                    &format!("page body line {i}"),
                    true,
                )
            })
            .collect();
        {
            let mut session_ctx = context.session.write();
            session_ctx.set_paged_messages(
                &session_id,
                messages,
                Some("100:p0".to_string()),
                Some("119:p19".to_string()),
                true,
                false,
                Some(200),
            );
            session_ctx.begin_transcript_load(&session_id, TranscriptLoadKind::Older);
        }
        let prompt = Prompt::new(context.clone());
        let mut session = SessionView::new(context.clone(), session_id.clone());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(
            !row_containing(&terminal, "Loading older messages").is_empty(),
            "page load must show a visible loading indicator"
        );

        session.scroll_up_by(1);
        session.scroll_up_by(1000);
        assert_eq!(
            session.take_scroll_edge_request(),
            Some(ScrollEdgeRequest::Older),
            "scrolling past the top asks for an older page"
        );

        // Replacing the page and queuing Bottom must anchor after measuring
        // the new page instead of using the old page's line total.
        {
            let mut session_ctx = context.session.write();
            session_ctx.set_paged_messages(
                &session_id,
                vec![
                    message("old0", MessageRole::User, "old page line 0", true),
                    message("old1", MessageRole::Assistant, "old page line 1", true),
                ],
                None,
                Some("99:old1".to_string()),
                false,
                true,
                Some(200),
            );
        }
        session.set_pending_scroll(PendingScroll::Bottom);
        terminal
            .draw(|frame| {
                session.render(frame, frame.size(), &prompt);
            })
            .expect("draw");
        assert!(session.scroll_offset() <= session.max_scroll_offset());
        assert!(session.rendered_line_count > 0);
    }
}
