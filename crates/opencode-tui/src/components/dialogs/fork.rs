use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

use crate::api::ForkBoundary;
use crate::theme::Theme;

#[derive(Clone, Debug)]
pub struct ForkEntry {
    pub boundary: ForkBoundary,
    pub preview: String,
    pub timestamp: String,
}

pub struct ForkDialog {
    entries: Vec<ForkEntry>,
    state: ListState,
    session_id: Option<String>,
    open: bool,
}

impl ForkDialog {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            state: ListState::default(),
            session_id: None,
            open: false,
        }
    }

    /// Open the dialog with `entries` (Full session first, then user messages
    /// newest first). When `preselect` names a message, its row is focused.
    pub fn open(&mut self, session_id: String, entries: Vec<ForkEntry>, preselect: Option<&str>) {
        self.session_id = Some(session_id);
        let selected = preselect
            .and_then(|message_id| {
                entries.iter().position(
                    |entry| matches!(&entry.boundary, ForkBoundary::Before(id) if id == message_id),
                )
            })
            .unwrap_or(0);
        self.state.select(if entries.is_empty() {
            None
        } else {
            Some(selected)
        });
        self.entries = entries;
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn move_up(&mut self) {
        if let Some(i) = self.state.selected() {
            if i > 0 {
                self.state.select(Some(i - 1));
            }
        }
    }

    pub fn move_down(&mut self) {
        if let Some(i) = self.state.selected() {
            if i < self.entries.len().saturating_sub(1) {
                self.state.select(Some(i + 1));
            }
        }
    }

    pub fn selected_entry(&self) -> Option<&ForkEntry> {
        self.state.selected().and_then(|i| self.entries.get(i))
    }

    pub fn selected_boundary(&self) -> Option<ForkBoundary> {
        self.selected_entry().map(|entry| entry.boundary.clone())
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.open {
            return;
        }
        let dialog_width = 70u16.min(area.width.saturating_sub(4));
        let dialog_height = 20u16.min(area.height.saturating_sub(4));
        let dialog_area = centered_rect(dialog_width, dialog_height, area);
        frame.render_widget(Clear, dialog_area);
        let block = Block::default()
            .title(Span::styled(
                " Fork Session ",
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.background_panel));
        let inner = super::dialog_inner(block.inner(dialog_area));
        frame.render_widget(block, dialog_area);
        if self.entries.is_empty() {
            let empty = Paragraph::new("No messages to fork from")
                .style(Style::default().fg(theme.text_muted));
            frame.render_widget(empty, inner);
            return;
        }
        let hint = Paragraph::new("Enter to confirm, Esc to cancel.")
            .style(Style::default().fg(theme.text_muted));
        frame.render_widget(
            hint,
            Rect {
                x: inner.x,
                y: inner.y,
                width: inner.width,
                height: 1,
            },
        );
        let list_area = Rect {
            x: inner.x,
            y: inner.y + 2,
            width: inner.width,
            height: inner.height.saturating_sub(2),
        };
        let items: Vec<ListItem> = self
            .entries
            .iter()
            .map(|entry| {
                let (icon, preview) = match &entry.boundary {
                    ForkBoundary::FullSession => ("[F]", entry.preview.as_str()),
                    ForkBoundary::Before(_) => ("[U]", entry.preview.as_str()),
                };
                let mut spans = vec![
                    Span::styled(format!("{} ", icon), Style::default().fg(theme.primary)),
                    Span::styled(preview, Style::default().fg(theme.text)),
                ];
                if !entry.timestamp.is_empty() {
                    spans.push(Span::styled(
                        format!("  {}", entry.timestamp),
                        Style::default().fg(theme.text_muted),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        let list = List::new(items).highlight_style(
            Style::default()
                .bg(theme.background_element)
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, list_area, &mut self.state.clone());
    }
}

impl Default for ForkDialog {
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

    fn entries() -> Vec<ForkEntry> {
        vec![
            ForkEntry {
                boundary: ForkBoundary::FullSession,
                preview: "Full session".to_string(),
                timestamp: String::new(),
            },
            ForkEntry {
                boundary: ForkBoundary::Before("m3".to_string()),
                preview: "third".to_string(),
                timestamp: "00:00:03".to_string(),
            },
            ForkEntry {
                boundary: ForkBoundary::Before("m1".to_string()),
                preview: "first".to_string(),
                timestamp: "00:00:01".to_string(),
            },
        ]
    }

    #[test]
    fn opens_on_full_session_by_default() {
        let mut dialog = ForkDialog::new();
        dialog.open("s".to_string(), entries(), None);
        assert_eq!(dialog.selected_boundary(), Some(ForkBoundary::FullSession));
    }

    #[test]
    fn preselect_focuses_matching_message() {
        let mut dialog = ForkDialog::new();
        dialog.open("s".to_string(), entries(), Some("m1"));
        assert_eq!(
            dialog.selected_boundary(),
            Some(ForkBoundary::Before("m1".to_string()))
        );
    }

    #[test]
    fn navigation_is_clamped() {
        let mut dialog = ForkDialog::new();
        dialog.open("s".to_string(), entries(), None);
        dialog.move_up();
        assert_eq!(dialog.selected_boundary(), Some(ForkBoundary::FullSession));
        dialog.move_down();
        dialog.move_down();
        dialog.move_down();
        assert_eq!(
            dialog.selected_boundary(),
            Some(ForkBoundary::Before("m1".to_string()))
        );
    }
}
