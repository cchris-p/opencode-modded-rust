use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

use crate::theme::Theme;

/// Per-message actions, ordered to match vanilla's Message Actions dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageAction {
    JumpTo,
    Revert,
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

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if !self.open {
            return;
        }
        let dialog_width = 60u16.min(area.width.saturating_sub(4));
        let dialog_height = 16u16.min(area.height.saturating_sub(4));
        let dialog_area = centered_rect(dialog_width, dialog_height, area);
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
        let inner = super::dialog_inner(block.inner(dialog_area));
        frame.render_widget(block, dialog_area);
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
        let list_area = Rect {
            x: inner.x,
            y: inner.y + 2,
            width: inner.width,
            height: inner.height.saturating_sub(2),
        };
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
