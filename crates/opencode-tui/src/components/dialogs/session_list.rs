use chrono::{Local, TimeZone};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

use crate::theme::Theme;
use crate::ui::session_title_display;

use super::text_input::{DialogTextInput, TextEdit};

#[derive(Clone, Debug)]
pub struct SessionItem {
    pub id: String,
    pub title: String,
    pub directory: String,
    pub parent_id: Option<String>,
    pub updated_at: i64,
    pub is_busy: bool,
}

#[derive(Clone, Debug)]
pub enum DeleteState {
    Armed(String),
    Confirmed(String),
}

pub struct SessionListDialog {
    sessions: Vec<SessionItem>,
    filtered: Vec<usize>,
    query: DialogTextInput,
    state: ListState,
    open: bool,
    active_session_id: Option<String>,
    pending_delete_session_id: Option<String>,
    rename_session_id: Option<String>,
    rename_input: DialogTextInput,
}

impl SessionListDialog {
    pub fn new() -> Self {
        let mut state = ListState::default();
        state.select(Some(0));
        Self {
            sessions: Vec::new(),
            filtered: Vec::new(),
            query: DialogTextInput::new(),
            state,
            open: false,
            active_session_id: None,
            pending_delete_session_id: None,
            rename_session_id: None,
            rename_input: DialogTextInput::new(),
        }
    }

    pub fn set_sessions(&mut self, mut sessions: Vec<SessionItem>) {
        sessions.retain(|s| s.parent_id.is_none());
        sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        self.sessions = sessions;
        self.filter();
    }

    pub fn update_session_title(&mut self, session_id: &str, title: String, updated_at: i64) {
        let selected_id = self.selected_session_id();
        if let Some(session) = self
            .sessions
            .iter_mut()
            .find(|session| session.id == session_id)
        {
            session.title = title;
            session.updated_at = updated_at;
            self.filter_preserving_selection(selected_id.as_deref());
        }
    }

    pub fn open(&mut self, current_session_id: Option<&str>) {
        self.open = true;
        self.query.clear();
        self.pending_delete_session_id = None;
        self.rename_session_id = None;
        self.rename_input.clear();
        self.active_session_id = current_session_id.map(|id| id.to_string());
        self.filter();

        if let Some(current_id) = current_session_id {
            if let Some(filtered_index) = self
                .filtered
                .iter()
                .position(|idx| self.sessions.get(*idx).is_some_and(|s| s.id == current_id))
            {
                self.state.select(Some(filtered_index));
            }
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.pending_delete_session_id = None;
        self.rename_session_id = None;
        self.rename_input.clear();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_renaming(&self) -> bool {
        self.rename_session_id.is_some()
    }

    pub fn query(&self) -> &str {
        self.query.value()
    }

    pub fn apply_edit(&mut self, edit: TextEdit) -> bool {
        let changed = self.query.apply(edit);
        if changed {
            self.pending_delete_session_id = None;
            self.filter();
        }
        changed
    }

    pub fn handle_input(&mut self, c: char) {
        self.apply_edit(TextEdit::Insert(c));
    }

    pub fn handle_backspace(&mut self) {
        self.apply_edit(TextEdit::Backspace);
    }

    pub fn move_up(&mut self) {
        if let Some(selected) = self.state.selected() {
            if selected > 0 {
                self.state.select(Some(selected - 1));
                self.pending_delete_session_id = None;
            }
        }
    }

    pub fn move_down(&mut self) {
        if let Some(selected) = self.state.selected() {
            if selected < self.filtered.len().saturating_sub(1) {
                self.state.select(Some(selected + 1));
                self.pending_delete_session_id = None;
            }
        }
    }

    pub fn selected_session_id(&self) -> Option<String> {
        self.state
            .selected()
            .and_then(|idx| self.filtered.get(idx))
            .and_then(|session_idx| self.sessions.get(*session_idx))
            .map(|s| s.id.clone())
    }

    pub fn start_rename_selected(&mut self) -> bool {
        let Some(selected_id) = self.selected_session_id() else {
            return false;
        };
        let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.id == selected_id)
        else {
            return false;
        };
        self.pending_delete_session_id = None;
        self.rename_session_id = Some(session.id.clone());
        self.rename_input.set(session.title.clone());
        true
    }

    pub fn cancel_rename(&mut self) {
        self.rename_session_id = None;
        self.rename_input.clear();
    }

    pub fn handle_rename_input(&mut self, c: char) {
        self.rename_input.insert_char(c);
    }

    pub fn handle_rename_backspace(&mut self) {
        self.rename_input.backspace();
    }

    pub fn handle_rename_delete(&mut self) {
        self.rename_input.delete();
    }

    pub fn rename_move_left(&mut self) {
        self.rename_input.move_left();
    }

    pub fn rename_move_right(&mut self) {
        self.rename_input.move_right();
    }

    pub fn rename_move_word_left(&mut self) {
        self.rename_input.move_word_left();
    }

    pub fn rename_move_word_right(&mut self) {
        self.rename_input.move_word_right();
    }

    pub fn rename_move_home(&mut self) {
        self.rename_input.move_home();
    }

    pub fn rename_move_end(&mut self) {
        self.rename_input.move_end();
    }

    pub fn confirm_rename(&mut self) -> Option<(String, String)> {
        let session_id = self.rename_session_id.clone()?;
        let title = self.rename_input.value().trim().to_string();
        if title.is_empty() {
            return None;
        }
        self.rename_session_id = None;
        self.rename_input.clear();
        Some((session_id, title))
    }

    pub fn trigger_delete_selected(&mut self) -> Option<DeleteState> {
        let selected_id = self.selected_session_id()?;
        if self.pending_delete_session_id.as_deref() == Some(selected_id.as_str()) {
            self.pending_delete_session_id = None;
            return Some(DeleteState::Confirmed(selected_id));
        }
        self.pending_delete_session_id = Some(selected_id.clone());
        Some(DeleteState::Armed(selected_id))
    }

    fn filter(&mut self) {
        self.filter_preserving_selection(None);
    }

    fn filter_preserving_selection(&mut self, selected_id: Option<&str>) {
        let query = self.query.value().to_lowercase();
        self.filtered = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| {
                session.title.to_lowercase().contains(&query)
                    || session.id.to_lowercase().contains(&query)
                    || session.directory.to_lowercase().contains(&query)
            })
            .map(|(idx, _)| idx)
            .collect();
        let selected = selected_id
            .and_then(|id| {
                self.filtered
                    .iter()
                    .position(|idx| self.sessions.get(*idx).is_some_and(|s| s.id == id))
            })
            .or_else(|| (!self.filtered.is_empty()).then_some(0));
        self.state.select(selected);
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.open {
            return;
        }

        let dialog_area = centered_rect(82, 24, area);
        frame.render_widget(Clear, dialog_area);

        let block = Block::default()
            .title(Span::styled(
                " Sessions ",
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.background_panel));
        let inner = super::dialog_inner(block.inner(dialog_area));
        frame.render_widget(block, dialog_area);

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(inner);

        frame.render_widget(
            Paragraph::new(Line::from({
                let (before, after) = self.query.split_at_cursor();
                vec![
                    Span::styled("> ", Style::default().fg(theme.primary)),
                    Span::styled(before, Style::default().fg(theme.text)),
                    Span::styled("▏", Style::default().fg(theme.primary)),
                    Span::styled(after, Style::default().fg(theme.text)),
                ]
            })),
            layout[0],
        );

        let items: Vec<ListItem> = self
            .filtered
            .iter()
            .filter_map(|idx| self.sessions.get(*idx))
            .map(|session| {
                let is_current = self.active_session_id.as_deref() == Some(session.id.as_str());
                let is_pending_delete =
                    self.pending_delete_session_id.as_deref() == Some(session.id.as_str());
                let (category, time_label) = format_session_time(session.updated_at);
                let title = if is_pending_delete {
                    "Press ctrl+d again to confirm delete".to_string()
                } else {
                    session_title_display(&session.title)
                };
                let title_style = if is_pending_delete {
                    Style::default()
                        .fg(theme.error)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.text)
                };
                let marker = if is_current { "● " } else { "  " };
                let busy = if session.is_busy { "◌ " } else { "  " };
                ListItem::new(Line::from(vec![
                    Span::styled(
                        marker,
                        Style::default().fg(if is_current {
                            theme.success
                        } else {
                            theme.text_muted
                        }),
                    ),
                    Span::styled(
                        busy,
                        Style::default().fg(if session.is_busy {
                            theme.warning
                        } else {
                            theme.text_muted
                        }),
                    ),
                    Span::styled(title, title_style),
                    Span::styled(
                        format!(
                            "  {}  {}  {}  {}",
                            category, time_label, session.id, session.directory
                        ),
                        Style::default().fg(theme.text_muted),
                    ),
                ]))
            })
            .collect();

        let list = List::new(items).highlight_style(
            Style::default()
                .bg(theme.background_element)
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, layout[1], &mut self.state.clone());

        let action_line = if self.is_renaming() {
            let (before, after) = self.rename_input.split_at_cursor();
            Line::from(vec![
                Span::styled("Rename: ", Style::default().fg(theme.primary)),
                Span::styled(before.to_string(), Style::default().fg(theme.text)),
                Span::styled("▏", Style::default().fg(theme.primary)),
                Span::styled(after.to_string(), Style::default().fg(theme.text)),
            ])
        } else {
            Line::from(vec![
                Span::styled("ctrl+r", Style::default().fg(theme.primary)),
                Span::styled(" rename  ", Style::default().fg(theme.text_muted)),
                Span::styled("ctrl+d", Style::default().fg(theme.primary)),
                Span::styled(" delete", Style::default().fg(theme.text_muted)),
            ])
        };
        frame.render_widget(Paragraph::new(action_line), layout[2]);

        let footer = if self.is_renaming() {
            Paragraph::new(Line::from(vec![
                Span::styled("←/→ move", Style::default().fg(theme.primary)),
                Span::styled("  Enter", Style::default().fg(theme.primary)),
                Span::styled(" save  ", Style::default().fg(theme.text_muted)),
                Span::styled("Esc", Style::default().fg(theme.primary)),
                Span::styled(" cancel", Style::default().fg(theme.text_muted)),
            ]))
        } else {
            Paragraph::new(Line::from(vec![
                Span::styled("Enter", Style::default().fg(theme.primary)),
                Span::styled(" open session  ", Style::default().fg(theme.text_muted)),
                Span::styled("Esc", Style::default().fg(theme.primary)),
                Span::styled(" close", Style::default().fg(theme.text_muted)),
            ]))
        };
        frame.render_widget(footer, layout[3]);
    }
}

impl Default for SessionListDialog {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str, updated_at: i64) -> SessionItem {
        SessionItem {
            id: id.to_string(),
            title: title.to_string(),
            directory: "/tmp/project".to_string(),
            parent_id: None,
            updated_at,
            is_busy: false,
        }
    }

    #[test]
    fn update_session_title_updates_existing_row_without_reopening() {
        let mut dialog = SessionListDialog::new();
        dialog.set_sessions(vec![
            item("ses_a", "Old title", 1),
            item("ses_b", "Other", 2),
        ]);
        dialog.open(Some("ses_a"));

        dialog.update_session_title("ses_a", "New title".to_string(), 3);

        let session = dialog
            .sessions
            .iter()
            .find(|session| session.id == "ses_a")
            .expect("updated session should remain in the list");
        assert_eq!(session.title, "New title");
        assert_eq!(session.updated_at, 3);
        assert_eq!(dialog.selected_session_id().as_deref(), Some("ses_a"));
    }

    #[test]
    fn filter_input_supports_caret_and_word_skip() {
        let mut dialog = SessionListDialog::new();
        dialog.set_sessions(vec![
            item("ses_a", "alpha Xbeta", 1),
            item("ses_b", "unrelated", 2),
        ]);
        dialog.open(None);

        for c in "alpha beta".chars() {
            dialog.apply_edit(TextEdit::Insert(c));
        }
        assert_eq!(dialog.query(), "alpha beta");
        assert!(dialog.filtered.is_empty());

        assert!(!dialog.apply_edit(TextEdit::WordLeft));
        assert!(dialog.apply_edit(TextEdit::Insert('X')));
        assert_eq!(dialog.query(), "alpha Xbeta");
        assert_eq!(dialog.filtered.len(), 1);
    }
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    super::centered_rect(width, height, area)
}

fn format_session_time(updated_at_ms: i64) -> (String, String) {
    let Some(updated_local) = Local.timestamp_millis_opt(updated_at_ms).single() else {
        return ("Unknown".to_string(), "--:--".to_string());
    };

    let now = Local::now();
    let category = if updated_local.date_naive() == now.date_naive() {
        "Today".to_string()
    } else {
        updated_local.format("%Y-%m-%d").to_string()
    };

    (category, updated_local.format("%H:%M").to_string())
}
