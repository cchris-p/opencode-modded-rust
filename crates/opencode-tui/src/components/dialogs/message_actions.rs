use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

use crate::theme::Theme;

/// Per-message actions. ORT renames vanilla's "Revert" to "Rewind prompt"
/// because real file revert is not implemented: it only restores the selected
/// user message's text to the prompt input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageAction {
    JumpTo,
    RewindPrompt,
    Copy,
    Fork,
}

#[derive(Clone, Debug)]
pub struct MessageActionItem {
    pub action: MessageAction,
    pub label: &'static str,
    pub description: &'static str,
    pub enabled: bool,
}

pub struct MessageActionsDialog {
    items: Vec<MessageActionItem>,
    state: ListState,
    session_id: Option<String>,
    message_id: Option<String>,
    open: bool,
}

impl MessageActionsDialog {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            state: ListState::default(),
            session_id: None,
            message_id: None,
            open: false,
        }
    }

    pub fn open(&mut self, session_id: String, message_id: String, items: Vec<MessageActionItem>) {
        self.session_id = Some(session_id);
        self.message_id = Some(message_id);
        self.state
            .select(if items.is_empty() { None } else { Some(0) });
        self.items = items;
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

    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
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
            if i < self.items.len().saturating_sub(1) {
                self.state.select(Some(i + 1));
            }
        }
    }

    pub fn selected_item(&self) -> Option<&MessageActionItem> {
        self.state.selected().and_then(|i| self.items.get(i))
    }

    /// The action to run on Enter, or `None` when the focused row is disabled.
    pub fn selected_action(&self) -> Option<MessageAction> {
        self.selected_item()
            .filter(|item| item.enabled)
            .map(|item| item.action)
    }

    /// Geometry of the dialog and its option list for `area`. Shared by the
    /// renderer and mouse hit-testing so a click resolves the row the user sees.
    fn layout(&self, area: Rect) -> (Rect, Rect) {
        let dialog_width = 60u16.min(area.width.saturating_sub(4));
        let dialog_height = 16u16.min(area.height.saturating_sub(4));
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

    /// Resolve a screen point to an option row, or `None` when the point is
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
        (index < self.items.len()).then_some(index)
    }

    /// Select `index` and report whether that row is enabled (safe to fire).
    pub fn select_row(&mut self, index: usize) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        self.state.select(Some(index));
        item.enabled
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.open {
            return;
        }
        let (dialog_area, list_area) = self.layout(area);
        frame.render_widget(Clear, dialog_area);
        let block = Block::default()
            .title(Span::styled(
                " Message Actions ",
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
        if self.items.is_empty() {
            let empty =
                Paragraph::new("No actions available").style(Style::default().fg(theme.text_muted));
            frame.render_widget(empty, inner);
            return;
        }
        let hint = Paragraph::new("Enter to select, Esc to cancel.")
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
            .items
            .iter()
            .map(|item| {
                let (label_color, description_color) = if item.enabled {
                    (theme.text, theme.text_muted)
                } else {
                    (theme.text_muted, theme.text_muted)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{}  ", item.label),
                        Style::default().fg(label_color),
                    ),
                    Span::styled(item.description, Style::default().fg(description_color)),
                ]))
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

impl Default for MessageActionsDialog {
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

    fn items() -> Vec<MessageActionItem> {
        vec![
            MessageActionItem {
                action: MessageAction::RewindPrompt,
                label: "Rewind prompt",
                description: "restore this prompt to the input",
                enabled: true,
            },
            MessageActionItem {
                action: MessageAction::Copy,
                label: "Copy",
                description: "message text to clipboard",
                enabled: false,
            },
            MessageActionItem {
                action: MessageAction::Fork,
                label: "Fork",
                description: "create a new session",
                enabled: true,
            },
        ]
    }

    fn opened() -> MessageActionsDialog {
        let mut dialog = MessageActionsDialog::new();
        dialog.open("s".to_string(), "m".to_string(), items());
        dialog
    }

    #[test]
    fn row_at_resolves_rows_and_separates_backdrop_from_frame() {
        let area = Rect::new(0, 0, 120, 40);
        let dialog = opened();
        let (dialog_area, list_area) = dialog.layout(area);

        assert!(dialog.contains(area, dialog_area.x + 1, dialog_area.y + 1));
        for index in 0..3u16 {
            let row = list_area.y + index;
            assert_eq!(
                dialog.row_at(area, list_area.x + 1, row),
                Some(index as usize)
            );
        }
        // A click on the title/hint row is inside the frame but not a row.
        assert_eq!(dialog.row_at(area, dialog_area.x + 1, dialog_area.y), None);
        assert!(dialog.contains(area, dialog_area.x + 1, dialog_area.y));

        // A click outside the frame is a backdrop click, not a row.
        assert!(!dialog.contains(area, 0, 0));
        assert_eq!(dialog.row_at(area, 0, 0), None);
    }

    #[test]
    fn select_row_respects_the_enabled_gate() {
        let mut dialog = opened();
        assert!(dialog.select_row(0));
        assert_eq!(dialog.selected_action(), Some(MessageAction::RewindPrompt));
        assert!(!dialog.select_row(1), "a disabled row must not fire");
        assert_eq!(dialog.selected_action(), None);
        assert!(dialog.select_row(2));
        assert_eq!(dialog.selected_action(), Some(MessageAction::Fork));
    }
}
