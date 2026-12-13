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

    /// Geometry of the dialog and its entry list for `area`. Shared by the
    /// renderer and mouse hit-testing so a click resolves the row the user sees.
    fn layout(&self, area: Rect) -> (Rect, Rect) {
        let dialog_width = 70u16.min(area.width.saturating_sub(4));
        let dialog_height = 20u16.min(area.height.saturating_sub(4));
        let dialog_area = centered_rect(dialog_width, dialog_height, area);
        let inner = super::dialog_inner(Block::default().borders(Borders::ALL).inner(dialog_area));
        let list_area = Rect {
            x: inner.x,
            y: inner.y + 2,
            width: inner.width,
            height: inner.height.saturating_sub(2),
        };
        (dialog_area, list_area)
    }

    /// True when a screen point falls inside the dialog frame.
    pub fn contains(&self, area: Rect, col: u16, row: u16) -> bool {
        self.open && point_in(self.layout(area).0, col, row)
    }

    /// Resolve a screen point to an entry row, or `None` when the point is
    /// outside the dialog or not on a rendered row.
    pub fn row_at(&self, area: Rect, col: u16, row: u16) -> Option<usize> {
        if !self.open {
            return None;
        }
        let (dialog_area, list_area) = self.layout(area);
        if !point_in(dialog_area, col, row) || !point_in(list_area, col, row) {
            return None;
        }
        let index = usize::from(row - list_area.y);
        (index < self.entries.len()).then_some(index)
    }

    /// Select the entry at `index`.
    pub fn select_row(&mut self, index: usize) {
        if index < self.entries.len() {
            self.state.select(Some(index));
        }
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.open {
            return;
        }
        let (dialog_area, list_area) = self.layout(area);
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
        frame.render_widget(block, dialog_area);
        let inner = Rect {
            x: list_area.x,
            y: list_area.y.saturating_sub(2),
            width: list_area.width,
            height: list_area.height.saturating_add(2),
        };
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

fn point_in(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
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

    #[test]
    fn row_at_resolves_rows_and_separates_backdrop_from_frame() {
        let area = Rect::new(0, 0, 120, 40);
        let mut dialog = ForkDialog::new();
        dialog.open("s".to_string(), entries(), None);
        let (dialog_area, list_area) = dialog.layout(area);

        assert!(dialog.contains(area, dialog_area.x + 1, dialog_area.y + 1));
        for index in 0..3u16 {
            let row = list_area.y + index;
            assert_eq!(
                dialog.row_at(area, list_area.x + 1, row),
                Some(index as usize)
            );
        }
        assert_eq!(dialog.row_at(area, dialog_area.x + 1, dialog_area.y), None);
        assert!(!dialog.contains(area, 0, 0));
        assert_eq!(dialog.row_at(area, 0, 0), None);
    }

    #[test]
    fn select_row_updates_the_selected_boundary() {
        let mut dialog = ForkDialog::new();
        dialog.open("s".to_string(), entries(), None);
        dialog.select_row(2);
        assert_eq!(
            dialog.selected_boundary(),
            Some(ForkBoundary::Before("m1".to_string()))
        );
    }
}
