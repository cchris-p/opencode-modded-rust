use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ratatui::{
    style::Color,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::markdown::MarkdownRenderer;
use crate::context::{Message, MessagePart};
use crate::theme::Theme;

/// Render a user message and return the raw source lines of its code blocks.
pub fn render_user_message_with_code(
    msg: &Message,
    theme: &Theme,
    show_timestamps: bool,
    agent: Option<&str>,
    queued: bool,
    acknowledged: bool,
) -> (Vec<Line<'static>>, Vec<Vec<String>>) {
    let mut lines = Vec::new();
    let mut code_blocks = Vec::new();
    let border_char = if queued { "┃ " } else { "  " };
    let border_style = if queued {
        Style::default().fg(super::message_palette::queued_border_color(theme))
    } else {
        Style::default().fg(user_border_color_for_agent(agent, theme))
    };

    if msg.parts.is_empty() {
        for line_text in msg.content.lines() {
            lines.push(Line::from(vec![
                Span::styled(border_char, border_style),
                Span::styled(line_text.to_string(), Style::default().fg(theme.text)),
            ]));
        }
    } else {
        for part in &msg.parts {
            match part {
                MessagePart::Text { text } => {
                    // Attached-file messages carry synthetic context: a
                    // "Called the Read tool..." header, the file body, and a
                    // `<system-reminder>` AGENTS.md block. Vanilla injects this
                    // but does not display it, so drop it entirely. New
                    // messages are already filtered upstream by the part's
                    // `synthetic` flag; this also covers messages stored before
                    // that flag was set.
                    if is_instruction_reminder(text)
                        || text
                            .trim_start()
                            .starts_with("Called the Read tool with the following input:")
                    {
                        continue;
                    }
                    let md_renderer = MarkdownRenderer::new(theme.clone());
                    let rendered = md_renderer.render_markdown(text);
                    code_blocks.extend(rendered.code_blocks);
                    for md_line in rendered.lines {
                        let mut spans = vec![Span::styled(border_char, border_style)];
                        spans.extend(md_line.spans);
                        lines.push(Line::from(spans));
                    }
                }
                MessagePart::File { path, mime } => {
                    lines.push(Line::from(vec![
                        Span::styled(border_char, border_style),
                        Span::styled(
                            mime_badge(mime),
                            Style::default().fg(theme.info).add_modifier(Modifier::BOLD),
                        ),
                        Span::raw(" "),
                        Span::styled(path.clone(), Style::default().fg(theme.text)),
                    ]));
                }
                MessagePart::Image { url } => {
                    lines.push(Line::from(vec![
                        Span::styled(border_char, border_style),
                        Span::styled("[image] ", Style::default().fg(theme.info)),
                        Span::styled(url.clone(), Style::default().fg(theme.text_muted)),
                    ]));
                }
                _ => {}
            }
        }
    }

    if queued {
        // Queued prompts show only the acknowledgement footer (no `QUEUED`
        // badge); the footer is the debug indicator that the prompt was
        // accepted and will be considered.
        if !lines.is_empty() {
            lines.push(Line::from(vec![
                Span::styled(border_char, border_style),
                Span::styled(
                    "\u{2713} acknowledged \u{00b7} will be considered",
                    Style::default().fg(theme.success),
                ),
            ]));
        }
    } else if acknowledged {
        // The run consumed the queued prompt: tell the user it was ingested and
        // is now being considered, so a queued message is never left ambiguous.
        if !lines.is_empty() {
            lines.push(Line::from(vec![
                Span::styled(border_char, border_style),
                Span::styled(
                    " \u{2713} acknowledged \u{00b7} now being considered",
                    Style::default()
                        .fg(theme.success)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
        }
    } else if show_timestamps {
        let ts = msg.created_at.format("%H:%M").to_string();
        if !lines.is_empty() {
            lines.push(Line::from(vec![
                Span::styled(border_char, border_style),
                Span::styled(ts, Style::default().fg(theme.text_muted)),
            ]));
        }
    }

    if queued {
        // Grey background so the pending turn is visually separated from the
        // surrounding transcript while keeping the badge's own background.
        let queued_bg = theme.background_element;
        for line in &mut lines {
            line.style = line.style.bg(queued_bg);
            for span in &mut line.spans {
                if span.style.bg.is_none() {
                    span.style = span.style.bg(queued_bg);
                }
            }
        }
    }

    (lines, code_blocks)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use ratatui::style::Color;

    use super::render_user_message_with_code;
    use crate::context::{Message, MessagePart, MessageRole, TokenUsage};
    use crate::theme::Theme;

    #[test]
    fn user_message_uses_padding_without_selectable_gutter() {
        let theme = Theme::default();
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "I have enough".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        };

        let lines = render_user_message_with_code(&message, &theme, false, None, false, false).0;

        let first_span = lines
            .first()
            .and_then(|line| line.spans.first())
            .expect("rendered message should have a leading padding span");
        assert_eq!(first_span.content.as_ref(), "  ");
        assert!(!first_span.content.contains('┃'));
    }

    #[test]
    fn queued_message_uses_orange_strip_and_grey_background() {
        let mut theme = Theme::default();
        theme.background_element = Color::Rgb(40, 40, 40);
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "queued work".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        };

        let lines = render_user_message_with_code(&message, &theme, false, None, true, false).0;
        assert!(!lines.is_empty());

        let strip = lines
            .first()
            .and_then(|line| line.spans.first())
            .expect("queued message should have a leading strip span");
        assert_eq!(strip.content.as_ref(), "┃ ");
        assert_eq!(
            strip.style.fg,
            Some(super::super::message_palette::queued_border_color(&theme))
        );

        for line in &lines {
            assert_eq!(
                line.style.bg,
                Some(theme.background_element),
                "every queued line must carry the grey background"
            );
        }
        let body = &lines[0].spans[1..];
        assert!(!body.is_empty(), "queued message must render body text");
        for span in body {
            assert_eq!(
                span.style.bg,
                Some(theme.background_element),
                "queued body span {:?} must use the grey background",
                span.content
            );
        }
    }

    #[test]
    fn queued_user_message_renders_footer_instead_of_timestamp() {
        let theme = Theme::default();
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "queued work".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        };

        let lines = render_user_message_with_code(&message, &theme, true, None, true, false).0;
        assert!(
            !lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.content.contains("QUEUED")),
            "the queued row must not render a QUEUED badge"
        );
        let footer = lines.last().expect("queued message should render a footer");
        let text: String = footer
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            text.contains("acknowledged") && text.contains("will be considered"),
            "queued footer must be the acknowledgement indicator: {text:?}"
        );

        let timestamp_rows = lines.iter().filter(|line| {
            line.spans
                .iter()
                .any(|span| span.content.contains(':') && span.content.len() == 5)
        });
        assert_eq!(
            timestamp_rows.count(),
            0,
            "footer must replace the timestamp row"
        );
    }

    #[test]
    fn queued_footer_shows_even_without_timestamps() {
        let theme = Theme::default();
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "queued work".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        };

        let lines = render_user_message_with_code(&message, &theme, false, None, true, false).0;
        let footer = lines.last().expect("queued message should render a footer");
        let text: String = footer
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            text.contains("acknowledged"),
            "queued footer must always show: {text:?}"
        );
        assert!(
            !lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.content.contains("QUEUED")),
            "the queued row must not render a QUEUED badge"
        );
    }

    #[test]
    fn queued_message_shows_acknowledgement_footer() {
        let theme = Theme::default();
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "queued work".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        };

        let lines = render_user_message_with_code(&message, &theme, false, None, true, false).0;
        let footer = lines.last().expect("queued message should render a footer");
        let text: String = footer
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            text.contains("acknowledged"),
            "queued footer must acknowledge ingestion: {text:?}"
        );
        assert!(text.contains('\u{2713}'), "footer must carry a check mark");
    }

    #[test]
    fn ingested_message_shows_now_being_considered_footer() {
        let theme = Theme::default();
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "queued work".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: Vec::new(),
        };

        let lines = render_user_message_with_code(&message, &theme, true, None, false, true).0;
        let footer = lines
            .last()
            .expect("acknowledged message should render a footer");
        let text: String = footer
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            text.contains("now being considered"),
            "ingested footer must state the message is being considered: {text:?}"
        );
        assert!(
            !text.contains(':'),
            "acknowledgement footer replaces the timestamp row: {text:?}"
        );
    }

    #[test]
    fn attached_file_metadata_and_instructions_are_hidden() {
        let theme = Theme::default();
        let message = Message {
            id: "msg-1".to_string(),
            role: MessageRole::User,
            content: "look at @ui-ux-items.md".to_string(),
            created_at: Utc::now(),
            agent: None,
            model: None,
            mode: None,
            finish: None,
            error: None,
            completed_at: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            queued: false,
            acknowledged: false,
            parts: vec![
                MessagePart::Text {
                    text: "look at @ui-ux-items.md".to_string(),
                },
                MessagePart::Text {
                    text: "Called the Read tool with the following input: \
                           {\"filePath\":\"/x/ui-ux-items.md\"}"
                        .to_string(),
                },
                MessagePart::Text {
                    text: "You should see 21 decks".to_string(),
                },
                MessagePart::Text {
                    text: "<system-reminder>\nInstructions from: /x/AGENTS.md\n\
                           SECRET INSTRUCTION BODY\n</system-reminder>"
                        .to_string(),
                },
                MessagePart::File {
                    path: "ui-ux-items.md".to_string(),
                    mime: "text/markdown".to_string(),
                },
            ],
        };

        let lines = render_user_message_with_code(&message, &theme, false, None, false, false).0;
        let all = lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join("|");

        assert!(
            !all.contains("Called the Read tool"),
            "read-tool metadata must be hidden: {all}"
        );
        assert!(
            !all.contains("SECRET INSTRUCTION BODY"),
            "instruction body must be hidden: {all}"
        );
        assert!(
            !all.contains("[instructions]"),
            "no instruction indicator should be rendered: {all}"
        );
        assert!(
            all.contains("look at @ui-ux-items.md"),
            "typed prompt text must remain: {all}"
        );

        let body = lines
            .iter()
            .find(|line| {
                line.spans
                    .iter()
                    .any(|span| span.content.contains("21 decks"))
            })
            .expect("file body line");
        let body_span = body
            .spans
            .iter()
            .find(|span| span.content.contains("21 decks"))
            .expect("file body span");
        assert_eq!(
            body_span.style.fg,
            Some(theme.text),
            "attached file body keeps normal text color"
        );
    }
}

/// Whether `text` is a `<system-reminder>` block carrying instruction files
/// (e.g. `AGENTS.md`). These are injected for the model but never shown in the
/// transcript, matching vanilla.
fn is_instruction_reminder(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.starts_with("<system-reminder>")
        && trimmed.ends_with("</system-reminder>")
        && trimmed
            .lines()
            .any(|line| line.trim().starts_with("Instructions from: "))
}

fn mime_badge(mime: &str) -> String {
    let short = if let Some(sub) = mime.strip_prefix("image/") {
        sub.to_uppercase()
    } else if let Some(sub) = mime.strip_prefix("text/") {
        sub.to_uppercase()
    } else if let Some(sub) = mime.strip_prefix("application/") {
        sub.to_uppercase()
    } else {
        mime.to_uppercase()
    };
    format!("[{}]", short)
}

fn user_border_color_for_agent(agent: Option<&str>, theme: &Theme) -> Color {
    let Some(agent) = agent else {
        return theme.primary;
    };
    if theme.agent_colors.is_empty() {
        return theme.primary;
    }
    let mut hasher = DefaultHasher::new();
    agent.hash(&mut hasher);
    let idx = (hasher.finish() as usize) % theme.agent_colors.len();
    theme.agent_colors[idx]
}
