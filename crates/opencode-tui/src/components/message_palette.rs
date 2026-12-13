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

/// Lift an RGB color by `delta` per channel (clamped). Used to derive a subtle
/// hover/selected ramp from the theme's grey so it works on dark and light
/// themes without a dedicated token per state.
fn lighten(color: Color, delta: u8) -> Color {
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(
            r.saturating_add(delta),
            g.saturating_add(delta),
            b.saturating_add(delta),
        ),
        other => other,
    }
}

/// A user-sent message gets a dedicated grey (`background_element`) so it stands
/// apart from the assistant/panel background.
pub fn user_message_bg(theme: &Theme) -> Color {
    theme.background_element
}

/// Hovered user message: a lighter grey than the default user background.
pub fn user_message_hover_bg(theme: &Theme) -> Color {
    lighten(user_message_bg(theme), 14)
}

/// Selected/targeted message: a distinct grey (lighter still) behind the orange
/// left bar so the message Message Actions will act on is obvious.
pub fn selected_message_bg(theme: &Theme) -> Color {
    lighten(user_message_bg(theme), 28)
}

/// Orange vertical bar drawn at the selected message's left edge. Reuses the
/// standard build-indicator orange already used for queued strips.
pub fn selected_message_border(theme: &Theme) -> Color {
    build_accent_color(theme)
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

    fn sum(color: Color) -> u32 {
        match color {
            Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b),
            _ => 0,
        }
    }

    #[test]
    fn user_message_is_grey_and_distinct_from_the_panel() {
        let mut theme = Theme::dark();
        theme.background_panel = Color::Rgb(9, 8, 7);
        theme.background_element = Color::Rgb(40, 40, 40);

        assert_eq!(user_message_bg(&theme), theme.background_element);
        assert_ne!(user_message_bg(&theme), theme.background_panel);
        assert_eq!(assistant_message_bg(&theme), theme.background_panel);
        assert_eq!(thinking_message_bg(&theme), theme.background_panel);
    }

    #[test]
    fn hover_and_selected_are_lighter_than_the_default_user_grey() {
        let mut theme = Theme::dark();
        theme.background_element = Color::Rgb(40, 40, 40);

        let base = user_message_bg(&theme);
        let hover = user_message_hover_bg(&theme);
        let selected = selected_message_bg(&theme);
        assert!(sum(hover) > sum(base), "hover must be lighter than default");
        assert!(
            sum(selected) > sum(hover),
            "selected must be lighter than hover"
        );
        assert_eq!(selected_message_border(&theme), build_accent_color(&theme));
        assert_eq!(selected_message_border(&theme), theme.warning);
    }

    #[test]
    fn queued_surface_uses_grey_background_and_orange_border() {
        let mut theme = Theme::dark();
        theme.background_panel = Color::Rgb(9, 8, 7);
        theme.background_element = Color::Rgb(40, 40, 40);

        assert_eq!(queued_message_bg(&theme), theme.background_element);
        assert_ne!(queued_message_bg(&theme), theme.background_panel);
        assert_eq!(queued_border_color(&theme), build_accent_color(&theme));
        assert_eq!(queued_border_color(&theme), theme.warning);
        assert_ne!(queued_border_color(&theme), Color::Rgb(236, 91, 43));
    }
}
