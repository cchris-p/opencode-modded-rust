use std::collections::HashSet;

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use super::markdown::MarkdownRenderer;
use crate::theme::Theme;

/// Render a text part and return the raw source lines of its code blocks.
pub fn render_text_part_with_code(text: &str, theme: &Theme, marker_color: Color) -> RenderedText {
    let renderer = MarkdownRenderer::new(theme.clone());
    let rendered = renderer.render_markdown(text);
    let mut with_marker = Vec::new();
    for line in rendered.lines {
        let mut spans = vec![Span::styled("  ", Style::default().fg(marker_color))];
        spans.extend(line.spans);
        with_marker.push(Line::from(spans));
    }
    RenderedText {
        lines: with_marker,
        code_blocks: rendered.code_blocks,
    }
}

pub struct RenderedText {
    pub lines: Vec<Line<'static>>,
    pub code_blocks: Vec<Vec<String>>,
}

/// Render a reasoning/thinking part with muted styling and collapsible header.
pub struct ReasoningRender {
    pub lines: Vec<Line<'static>>,
    pub collapsible: bool,
    /// Clickable code-block toggles inside the rendered body. Line numbers are
    /// indices into `lines`.
    pub code_hits: Vec<ReasoningCodeHit>,
}

/// A code block inside a reasoning body that the user can expand/collapse.
#[derive(Clone, Copy, Debug)]
pub struct ReasoningCodeHit {
    pub block_index: usize,
    pub start_line: usize,
    pub end_line: usize,
}

#[cfg(test)]
mod tests {
    use super::{render_reasoning_part, render_text_part_with_code};
    use crate::theme::Theme;
    use std::collections::HashSet;

    fn text_of(lines: &[ratatui::text::Line<'static>]) -> String {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn text_part_uses_padding_without_selectable_marker() {
        let theme = Theme::default();

        let lines = render_text_part_with_code("I have enough", &theme, theme.primary).lines;

        let first_span = lines
            .first()
            .and_then(|line| line.spans.first())
            .expect("rendered text should have a leading padding span");
        assert_eq!(first_span.content.as_ref(), "  ");
        assert!(!first_span.content.contains('▸'));
    }

    #[test]
    fn shown_reasoning_emits_content_not_only_a_count() {
        let theme = Theme::default();

        let rendered =
            render_reasoning_part("First line\nSecond line", &theme, false, &HashSet::new());

        let body = text_of(&rendered.lines);
        assert!(rendered.collapsible);
        assert!(body.contains("First line"));
        assert!(body.contains("Second line"));
        assert!(!body.contains("lines)"));
    }

    #[test]
    fn collapsed_reasoning_shows_only_the_count_header() {
        let theme = Theme::default();

        let rendered =
            render_reasoning_part("First line\nSecond line", &theme, true, &HashSet::new());

        let body = text_of(&rendered.lines);
        assert!(body.contains("Thinking (2 lines)"));
        assert!(!body.contains("First line"));
    }

    #[test]
    fn concealed_reasoning_code_block_is_a_clickable_summary() {
        let theme = Theme::default();
        let text = "before\n```rust\nfn main() {}\n```\nafter";

        let rendered = render_reasoning_part(text, &theme, false, &HashSet::new());
        let body = text_of(&rendered.lines);

        assert!(body.contains("▶ [rust - 1 lines]"));
        assert!(!body.contains("fn main"));
        assert_eq!(rendered.code_hits.len(), 1);
        let hit = rendered.code_hits[0];
        assert_eq!(hit.block_index, 0);
        assert!(body.lines().nth(hit.start_line).unwrap().contains("[rust"));
    }

    #[test]
    fn expanded_reasoning_code_block_renders_its_source() {
        let theme = Theme::default();
        let text = "before\n```rust\nfn main() {}\n```\nafter";
        let expanded = HashSet::from([0usize]);

        let rendered = render_reasoning_part(text, &theme, false, &expanded);
        let body = text_of(&rendered.lines);

        assert!(body.contains('▾'));
        assert!(body.contains("rust"));
        assert!(body.contains("fn main"));
        assert!(!body.contains("▶ [rust"));
        assert_eq!(rendered.code_hits.len(), 1);
        assert_eq!(rendered.code_hits[0].block_index, 0);
    }

    #[test]
    fn expanded_inner_block_does_not_collapse_thinking_header() {
        let theme = Theme::default();
        let text = "```bash\necho hi\n```";
        let rendered = render_reasoning_part(text, &theme, false, &HashSet::from([0usize]));

        assert_eq!(rendered.lines[0].spans[0].content.as_ref(), "▼ Thinking");
        assert!(rendered.collapsible);
    }
}

/// Render a reasoning part.
///
/// BUG-022: collapse is now an explicit, per-block user action. When
/// `collapsed` is false (the default whenever `/thinking` is on) the actual
/// reasoning content is emitted, including the in-progress streamed part.
/// `collapsed` renders only the `▶ Thinking (N lines)` header.
///
/// BUG-105: fenced code blocks inside the body stay concealed by default, but
/// their `▶ [lang - N lines]` summaries are clickable. Callers pass the set of
/// block indices the user has expanded; expanded blocks render in full with
/// their syntax colors preserved, and `code_hits` reports the toggle rows.
pub fn render_reasoning_part(
    text: &str,
    theme: &Theme,
    collapsed: bool,
    expanded_code_blocks: &HashSet<usize>,
) -> ReasoningRender {
    let cleaned = text.replace("[REDACTED]", "").trim().to_string();
    if cleaned.is_empty() {
        return ReasoningRender {
            lines: Vec::new(),
            collapsible: false,
            code_hits: Vec::new(),
        };
    }

    let renderer = MarkdownRenderer::new(theme.clone())
        .with_concealed(true)
        .with_concealed_expanded(expanded_code_blocks.clone());
    let rendered = renderer.render_markdown(&cleaned);
    let total_content_lines = rendered.lines.len();
    let collapsible = !rendered.lines.is_empty();

    if collapsed {
        let lines = vec![Line::from(Span::styled(
            format!("▶ Thinking ({} lines)", total_content_lines),
            Style::default()
                .fg(theme.text_muted)
                .add_modifier(Modifier::ITALIC),
        ))];
        return ReasoningRender {
            lines,
            collapsible,
            code_hits: Vec::new(),
        };
    }

    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        if collapsible {
            "▼ Thinking"
        } else {
            "Thinking"
        },
        Style::default()
            .fg(theme.text_muted)
            .add_modifier(Modifier::ITALIC),
    )));

    // Expanded code blocks keep their syntax colors; everything else in the
    // reasoning body is muted to match the thinking style.
    let expanded_ranges: Vec<(usize, usize)> = rendered
        .code_block_hits
        .iter()
        .filter(|hit| hit.expanded)
        .map(|hit| (hit.block_start, hit.block_end))
        .collect();

    // The header occupies line 0, so body rows shift by one.
    let mut code_hits = Vec::with_capacity(rendered.code_block_hits.len());
    for hit in &rendered.code_block_hits {
        code_hits.push(ReasoningCodeHit {
            block_index: hit.block_index,
            start_line: hit.toggle_start + 1,
            end_line: hit.toggle_end + 1,
        });
    }

    for (idx, line) in rendered.lines.into_iter().enumerate() {
        let in_expanded_code = expanded_ranges
            .iter()
            .any(|(start, end)| idx >= *start && idx <= *end);
        let mut spans = vec![Span::styled("  ", Style::default().fg(theme.text_muted))];
        spans.extend(line.spans.into_iter().map(|span| {
            if in_expanded_code {
                span
            } else {
                let style = span.style.fg(theme.text_muted);
                Span::styled(span.content, style)
            }
        }));
        lines.push(Line::from(spans));
    }

    if collapsible {
        lines.push(Line::from(Span::styled(
            "  [click to collapse]",
            Style::default().fg(theme.text_muted),
        )));
    }

    ReasoningRender {
        lines,
        collapsible,
        code_hits,
    }
}
