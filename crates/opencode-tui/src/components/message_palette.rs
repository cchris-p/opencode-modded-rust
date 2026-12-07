use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ratatui::style::Color;

use crate::theme::Theme;

/// Accent color the prompt input box paints for the `build` agent. The queued
/// strip reuses it so the strip matches the standard build indicator orange.
fn build_accent_color(theme: &Theme) -> Color {
    if theme.agent_colors.is_empty() {
        return theme.primary;
    }

    let mut hasher = DefaultHasher::new();
    "build".hash(&mut hasher);
    theme.agent_colors[(hasher.finish() as usize) % theme.agent_colors.len()]
}

/// Every conversation surface (user, assistant, thinking) shares the dialog
/// `background_panel` treatment so the transcript reads as one uniform field,
/// exactly like an open menu. Line-level hierarchy is carried by borders,
/// glyphs, and foreground color instead of background lightness.
pub fn user_message_bg(theme: &Theme) -> Color {
    theme.background_panel
}

/// Queued messages use a distinct grey (`background_element`) so a pending turn
/// stands out from the surrounding conversation without a new color token.
pub fn queued_message_bg(theme: &Theme) -> Color {
    theme.background_element
}

/// Orange strip drawn beside a queued message. Uses the standard build
/// indicator orange so it is consistent with the prompt input box.
pub fn queued_border_color(theme: &Theme) -> Color {
    build_accent_color(theme)
}

pub fn assistant_message_bg(theme: &Theme) -> Color {
    theme.background_panel
}

pub fn thinking_message_bg(theme: &Theme) -> Color {
    theme.background_panel
}

pub fn assistant_border_color(theme: &Theme) -> Color {
    theme.info
}

pub fn thinking_border_color(theme: &Theme) -> Color {
    theme.background_element
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_surfaces_share_theme_panel_background() {
        let mut theme = Theme::dark();
        theme.background_panel = Color::Rgb(9, 8, 7);

        assert_eq!(user_message_bg(&theme), theme.background_panel);
        assert_eq!(assistant_message_bg(&theme), theme.background_panel);
        assert_eq!(thinking_message_bg(&theme), theme.background_panel);
    }

    #[test]
    fn queued_surface_uses_grey_background_and_orange_border() {
        let mut theme = Theme::dark();
        theme.background_panel = Color::Rgb(9, 8, 7);
        theme.background_element = Color::Rgb(40, 40, 40);

        assert_eq!(queued_message_bg(&theme), theme.background_element);
        assert_ne!(queued_message_bg(&theme), user_message_bg(&theme));
        assert_eq!(queued_border_color(&theme), build_accent_color(&theme));
        assert_eq!(queued_border_color(&theme), theme.warning);
        assert_ne!(queued_border_color(&theme), Color::Rgb(236, 91, 43));
    }
}
