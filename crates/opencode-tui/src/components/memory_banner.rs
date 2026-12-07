//! Persistent, non-blocking memory-pressure banner.
//!
//! Unlike the transient [`super::Toast`], this banner stays on screen while the
//! memory level is `Warning` or `Critical` so the user always sees how much
//! headroom is left to wrap up a session.

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Block, Borders, Paragraph, Wrap},
    Frame,
};

use crate::memory::MemoryLevel;
use crate::theme::Theme;

const HORIZONTAL_INSET: u16 = 2;
const MAX_TEXT_WIDTH: u16 = 100;

/// Number of rows the banner needs at `width`.
pub fn desired_height(text: &str, width: u16) -> u16 {
    let text_width = text_width(width).max(1) as usize;
    let lines = text.chars().count().div_ceil(text_width).max(1);
    (lines as u16).clamp(1, 3)
}

pub fn render(frame: &mut Frame, area: Rect, theme: &Theme, level: MemoryLevel, text: &str) {
    if area.width < 8 || area.height == 0 {
        return;
    }

    let (fg, bg, modifier) = match level {
        MemoryLevel::Critical => (theme.background, theme.error, Modifier::BOLD),
        _ => (theme.warning, theme.background_panel, Modifier::BOLD),
    };

    let paragraph = Paragraph::new(text.to_string())
        .style(Style::default().fg(fg).bg(bg).add_modifier(modifier))
        .block(
            Block::default()
                .borders(Borders::LEFT | Borders::RIGHT)
                .border_style(Style::default().fg(bg).bg(bg)),
        )
        .wrap(Wrap { trim: true });

    frame.render_widget(paragraph, area);
}

/// Width available for banner text, clamped so very wide terminals keep the
/// banner readable instead of stretching the message across the whole screen.
pub fn text_width(available_width: u16) -> u16 {
    available_width
        .saturating_sub(HORIZONTAL_INSET * 2)
        .min(MAX_TEXT_WIDTH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_grows_with_text_and_clamps() {
        assert_eq!(desired_height("short", 80), 1);
        assert_eq!(desired_height(&"x".repeat(200), 40), 3);
    }

    #[test]
    fn text_width_is_inset_and_capped() {
        assert_eq!(text_width(40), 36);
        assert_eq!(text_width(400), MAX_TEXT_WIDTH);
    }
}
