use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

use crate::theme::Theme;

use super::text_input::{DialogTextInput, TextEdit};

#[derive(Clone, Debug)]
pub struct StashItem {
    pub input: String,
    pub created_at: i64,
}

pub struct PromptStashDialog {
    entries: Vec<StashItem>,
    filtered: Vec<usize>,
    query: DialogTextInput,
    state: ListState,
    open: bool,
}

impl PromptStashDialog {
    pub fn new() -> Self {
        let mut state = ListState::default();
        state.select(Some(0));
        Self {
            entries: Vec::new(),
            filtered: Vec::new(),
            query: DialogTextInput::new(),
            state,
            open: false,
        }
    }

    pub fn set_entries(&mut self, entries: Vec<StashItem>) {
        self.entries = entries;
        self.filter();
    }

    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.filter();
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn query(&self) -> &str {
        self.query.value()
    }

    pub fn apply_edit(&mut self, edit: TextEdit) -> bool {
        let changed = self.query.apply(edit);
        if changed {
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
            }
        }
    }

    pub fn move_down(&mut self) {
        if let Some(selected) = self.state.selected() {
            if selected < self.filtered.len().saturating_sub(1) {
                self.state.select(Some(selected + 1));
            }
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.state
            .selected()
            .and_then(|idx| self.filtered.get(idx))
            .copied()
    }

    pub fn remove_selected(&mut self) -> Option<usize> {
        let index = self.selected_index()?;
        if index >= self.entries.len() {
            return None;
        }
        self.entries.remove(index);
        self.filter();
        Some(index)
    }

    fn filter(&mut self) {
        let query = self.query.value().to_ascii_lowercase();
        self.filtered = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.input.to_ascii_lowercase().contains(&query))
            .map(|(idx, _)| idx)
            .collect();
        self.state.select(if self.filtered.is_empty() {
            None
        } else {
            Some(0)
        });
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.open {
            return;
        }

        let dialog_area = centered_rect(84, 20, area);
        frame.render_widget(Clear, dialog_area);

        let block = Block::default()
            .title(Span::styled(
                " Prompt Stash ",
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

        let items = self
            .filtered
            .iter()
            .filter_map(|idx| self.entries.get(*idx))
            .map(|entry| {
                let preview = entry.input.lines().next().unwrap_or_default().trim();
                let time = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(entry.created_at)
                    .map(|dt| {
                        dt.with_timezone(&chrono::Local)
                            .format("%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|| "-".to_string());
                ListItem::new(Line::from(vec![
                    Span::styled(preview, Style::default().fg(theme.text)),
                    Span::styled(format!("  {}", time), Style::default().fg(theme.text_muted)),
                ]))
            })
            .collect::<Vec<_>>();

        frame.render_stateful_widget(
            List::new(items).highlight_style(
                Style::default()
                    .bg(theme.background_element)
                    .add_modifier(Modifier::BOLD),
            ),
            layout[1],
            &mut self.state.clone(),
        );

        frame.render_widget(
            Paragraph::new("Enter load  Ctrl+D delete  Esc close")
                .style(Style::default().fg(theme.text_muted)),
            layout[2],
        );
    }
}

impl Default for PromptStashDialog {
    fn default() -> Self {
        Self::new()
    }
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    super::centered_rect(width, height, area)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(input: &str, created_at: i64) -> StashItem {
        StashItem {
            input: input.to_string(),
            created_at,
        }
    }

    #[test]
    fn search_accepts_d_and_supports_word_skip() {
        let mut dialog = PromptStashDialog::new();
        dialog.set_entries(vec![entry("delta one", 1), entry("other", 2)]);
        dialog.open();

        assert!(dialog.apply_edit(TextEdit::Insert('d')));
        assert_eq!(dialog.query(), "d");
        assert_eq!(dialog.filtered.len(), 1);

        for c in "elta one".chars() {
            dialog.apply_edit(TextEdit::Insert(c));
        }
        assert_eq!(dialog.query(), "delta one");

        assert!(!dialog.apply_edit(TextEdit::WordLeft));
        assert!(dialog.apply_edit(TextEdit::Insert('X')));
        assert_eq!(dialog.query(), "delta Xone");
    }
}
