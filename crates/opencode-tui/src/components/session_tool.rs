use std::collections::HashMap;

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use serde::Deserialize;
use serde_json::Value;
use unicode_width::UnicodeWidthChar;

use crate::theme::Theme;

use super::spinner::braille_frame;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolState {
    Pending,
    Running,
    Completed,
    Failed,
}

/// Animated glyph for an in-flight tool call. Falls back to the previous static
/// half-circle when the user has disabled animations.
pub fn running_glyph(activity_frame: usize, animations_enabled: bool) -> &'static str {
    if animations_enabled {
        braille_frame(activity_frame)
    } else {
        "◐"
    }
}

fn state_icon(
    state: ToolState,
    fallback: &'static str,
    activity_frame: usize,
    animations_enabled: bool,
) -> &'static str {
    if matches!(state, ToolState::Running) {
        running_glyph(activity_frame, animations_enabled)
    } else {
        fallback
    }
}

pub fn render_tool_run_summary(
    count: usize,
    state: ToolState,
    is_denied: bool,
    expanded: bool,
    activity_frame: usize,
    animations_enabled: bool,
    theme: &Theme,
) -> Line<'static> {
    let bg = theme.background_panel;
    let (fallback_icon, icon_style, name_style) = styles_for_state(state, is_denied, theme);
    let state_icon = state_icon(state, fallback_icon, activity_frame, animations_enabled);
    let label = if count == 1 {
        "1 tool call".to_string()
    } else {
        format!("{} tool calls", count)
    };
    let mut spans = vec![
        block_prefix(theme, bg),
        Span::styled(format!("{} ", state_icon), icon_style.bg(bg)),
        Span::styled("● ", icon_style.bg(bg)),
        Span::styled(label, name_style.bg(bg)),
    ];
    if matches!(state, ToolState::Running) {
        spans.push(Span::styled(
            "  running…",
            Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD)
                .bg(bg),
        ));
    }
    if is_denied {
        spans.push(Span::styled(
            "  denied",
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD)
                .bg(bg),
        ));
    }
    spans.push(Span::styled(
        format!("  {}", if expanded { "▾" } else { "▸" }),
        Style::default().fg(theme.text_muted).bg(bg),
    ));
    Line::from(spans)
}

/// Threshold: tool results longer than this are "block" tools with expandable output
const BLOCK_RESULT_THRESHOLD: usize = 3;

/// Map tool name to a semantic glyph
pub fn tool_glyph(name: &str) -> &'static str {
    match name {
        "bash" | "shell" => "$",
        "read" | "readFile" | "read_file" => "→",
        "write" | "writeFile" | "write_file" => "←",
        "edit" | "editFile" | "edit_file" => "←",
        "glob" | "grep" | "search" | "ripgrep" => "✱",
        "list" | "ls" | "listDir" | "list_dir" => "→",
        "webfetch" | "web_fetch" | "fetch" => "%",
        "codesearch" | "code_search" => "◇",
        "websearch" | "web_search" => "◈",
        "task" | "subagent" => "#",
        "apply_patch" | "applyPatch" => "%",
        "todowrite" | "todo_write" | "todoRead" | "todo_read" => "☐",
        _ => "⚙",
    }
}

/// Returns true if this tool renders as a block.
///
/// FEAT-055: this is now the single inline-vs-block authority (the dead
/// `ToolRenderMode` classification was folded in). Bash/shell plus the
/// edit-style and todo tools always render blocks; everything else escalates
/// to block mode once its output exceeds the preview threshold.
fn is_block_tool(name: &str, result: Option<&(String, bool)>) -> bool {
    match normalize_tool_name(name).as_str() {
        "bash" | "shell" | "write" | "writefile" | "write_file" | "edit" | "editfile"
        | "edit_file" | "multiedit" | "apply_patch" | "applypatch" | "task" | "subagent"
        | "todowrite" | "todo_write" | "question" | "glob" | "grep" | "search" | "ripgrep"
        | "list" | "ls" | "listdir" | "list_dir" => return true,
        _ => {}
    }
    if let Some((result_text, _)) = result {
        result_text.lines().count() > BLOCK_RESULT_THRESHOLD
    } else {
        false
    }
}

/// Result of rendering a tool call: the lines plus whether its output can be
/// collapsed/expanded by clicking the block.
pub struct ToolCallRender {
    pub lines: Vec<Line<'static>>,
    pub collapsible: bool,
}

#[derive(Debug, Default, Deserialize)]
struct QuestionArguments {
    #[serde(default)]
    questions: Vec<QuestionRenderPrompt>,
}

#[derive(Debug, Default, Deserialize)]
struct QuestionRenderPrompt {
    #[serde(default)]
    question: String,
    #[serde(default)]
    header: Option<String>,
    #[serde(default)]
    options: Vec<QuestionRenderOption>,
}

#[derive(Debug, Default, Deserialize)]
struct QuestionRenderOption {
    #[serde(default)]
    label: String,
    #[serde(default)]
    description: Option<String>,
}

const QUESTION_RESULT_PREFIX: &str = "User has answered your questions: ";
const QUESTION_RESULT_SUFFIX: &str = ". You can now continue with the user's answers in mind.";

/// FEAT-085: recover the per-question answers from the model-facing result text
/// generated by `to_model_output` in `opencode-tool`. Each question is anchored
/// by its known text (`"Q"="...`), so commas and quotes inside answers do not
/// break the pairing. Unknown/unanswered questions resolve to an empty answer.
fn parse_question_answers(questions: &[QuestionRenderPrompt], content: &str) -> Vec<Vec<String>> {
    let body = content
        .strip_prefix(QUESTION_RESULT_PREFIX)
        .and_then(|rest| rest.strip_suffix(QUESTION_RESULT_SUFFIX))
        .unwrap_or(content);

    let markers: Vec<Option<(usize, usize)>> = questions
        .iter()
        .map(|question| {
            let marker = format!("\"{}\"=\"", question.question);
            body.find(&marker)
                .map(|start| (start, start + marker.len()))
        })
        .collect();

    let mut answers = Vec::with_capacity(questions.len());
    for (index, marker) in markers.iter().enumerate() {
        let Some((_, value_start)) = marker else {
            answers.push(Vec::new());
            continue;
        };
        let value_end = match markers.get(index + 1).and_then(Option::as_ref) {
            // Strip the `, ` separator that precedes the next question marker.
            Some((next_start, _)) => next_start.saturating_sub(2),
            None => body.len(),
        };
        if *value_start > value_end {
            answers.push(Vec::new());
            continue;
        }
        let raw = body[*value_start..value_end].trim();
        let raw = raw.strip_suffix('"').unwrap_or(raw).trim();
        if raw.is_empty() || raw == "Unanswered" {
            answers.push(Vec::new());
        } else {
            answers.push(
                raw.split(", ")
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect(),
            );
        }
    }
    answers
}

/// FEAT-085: render a completed (or dismissed) question request as a Q&A
/// summary box. Compact by default; `expanded` reveals every option so the user
/// can see what they did not choose. Returns `None` when the arguments are not
/// a usable question payload so the caller can fall back to generic rendering.
fn render_question_block(
    arguments: &str,
    state: ToolState,
    result: Option<&(String, bool)>,
    expanded: bool,
    activity_frame: usize,
    animations_enabled: bool,
    theme: &Theme,
) -> Option<ToolCallRender> {
    let parsed = serde_json::from_str::<QuestionArguments>(arguments.trim()).ok()?;
    if parsed.questions.is_empty() {
        return None;
    }
    let questions = parsed.questions;
    let bg = theme.background_panel;
    let is_error = result.is_some_and(|(_, is_error)| *is_error);
    let content = result.map(|(text, _)| text.as_str()).unwrap_or("");
    let answers = parse_question_answers(&questions, content);

    let (fallback_icon, icon_style, name_style) = styles_for_state(state, is_error, theme);
    let state_icon = state_icon(state, fallback_icon, activity_frame, animations_enabled);
    let answered = answers.iter().filter(|answer| !answer.is_empty()).count();

    let mut header = vec![
        block_prefix(theme, bg),
        Span::styled(format!("{} ", state_icon), icon_style.bg(bg)),
        Span::styled(
            format!("{} ", tool_glyph("question")),
            Style::default().fg(theme.tool_icon).bg(bg),
        ),
        Span::styled("question", name_style.bg(bg)),
    ];
    if is_error {
        header.push(Span::styled(
            "  dismissed",
            Style::default().fg(theme.error).bg(bg),
        ));
    } else {
        header.push(Span::styled(
            format!("  {}/{} answered", answered, questions.len()),
            Style::default().fg(theme.text_muted).bg(bg),
        ));
    }
    header.push(Span::styled(
        format!("  {}", if expanded { "▾" } else { "▸" }),
        Style::default().fg(theme.text_muted).bg(bg),
    ));

    let mut lines = vec![Line::from(header)];

    for (index, question) in questions.iter().enumerate() {
        let label = match question
            .header
            .as_deref()
            .map(str::trim)
            .filter(|header| !header.is_empty())
        {
            Some(header) => format!("{}: {}", header, question.question),
            None => question.question.clone(),
        };
        lines.push(block_content_line(
            label,
            Style::default().fg(theme.text),
            theme,
            bg,
        ));

        let question_answer = answers.get(index).cloned().unwrap_or_default();
        let (answer_text, answer_style) = if is_error {
            ("Dismissed".to_string(), Style::default().fg(theme.error))
        } else if question_answer.is_empty() {
            ("Unanswered".to_string(), Style::default().fg(theme.warning))
        } else {
            (
                question_answer.join(", "),
                Style::default().fg(theme.success),
            )
        };
        lines.push(block_content_line(
            format!("→ {}", answer_text),
            answer_style,
            theme,
            bg,
        ));

        if expanded {
            for option in &question.options {
                let selected = question_answer.iter().any(|answer| answer == &option.label);
                let marker = if selected { "✓" } else { "·" };
                let mut text = format!("{} {}", marker, option.label);
                if let Some(description) = option
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|description| !description.is_empty())
                {
                    text.push_str(&format!(" — {}", description));
                }
                let style = if selected {
                    Style::default().fg(theme.success)
                } else {
                    Style::default().fg(theme.text_muted)
                };
                lines.push(block_content_line(text, style, theme, bg));
            }

            // Custom/free-text answers are not option labels; surface them
            // explicitly so the expanded view distinguishes them from options.
            if !question.options.is_empty() {
                for answer in &question_answer {
                    if !question
                        .options
                        .iter()
                        .any(|option| &option.label == answer)
                    {
                        lines.push(block_content_line(
                            format!("✎ {}", answer),
                            Style::default().fg(theme.info),
                            theme,
                            bg,
                        ));
                    }
                }
            }
        }
    }

    lines.push(block_content_line(
        if expanded {
            "▾ Collapse questions"
        } else {
            "▸ Expand all questions"
        },
        Style::default().fg(theme.info).add_modifier(Modifier::BOLD),
        theme,
        bg,
    ));

    Some(ToolCallRender {
        lines,
        collapsible: true,
    })
}

/// Render a single tool call as lines (inline or block style).
///
/// `expanded` only affects block-style calls with output beyond the collapsed
/// preview. Collapsed output keeps the historical preview behavior; expanded
/// output shows every captured result line.
#[allow(clippy::too_many_arguments)]
pub fn render_tool_call(
    id: &str,
    name: &str,
    arguments: &str,
    state: ToolState,
    tool_results: &HashMap<String, (String, bool)>,
    show_tool_details: bool,
    show_terminal_output: bool,
    expanded: bool,
    width: usize,
    activity_frame: usize,
    animations_enabled: bool,
    theme: &Theme,
) -> ToolCallRender {
    let result = tool_results.get(id);
    let block_mode = is_block_tool(name, result);
    let normalized = normalize_tool_name(name);

    // A pending question is represented by the interactive question prompt, so
    // do not also render a transcript card that repeats the question text.
    if normalized == "question" && !matches!(state, ToolState::Completed | ToolState::Failed) {
        return ToolCallRender {
            lines: Vec::new(),
            collapsible: false,
        };
    }

    // FEAT-085: a completed/dismissed question gets a dedicated Q&A summary box
    // shown even when tool details are hidden, because it is the record of what
    // the user submitted. Fall through to the generic renderer if the arguments
    // are not a usable question payload.
    if normalized == "question" {
        if let Some(rendered) = render_question_block(
            arguments,
            state,
            result,
            expanded,
            activity_frame,
            animations_enabled,
            theme,
        ) {
            return rendered;
        }
    }

    if matches!(state, ToolState::Completed) && !show_tool_details {
        return ToolCallRender {
            lines: Vec::new(),
            collapsible: false,
        };
    }

    // FEAT-056: bash/shell renders as a terminal block with a `$` prompt and an
    // inset output region. The command is pre-wrapped to the content width so
    // every wrapped line keeps the `$` prompt.
    if block_mode && (normalized == "bash" || normalized == "shell") {
        return render_bash_block(
            arguments,
            state,
            result,
            show_tool_details,
            show_terminal_output,
            expanded,
            width,
            activity_frame,
            animations_enabled,
            theme,
        );
    }

    let glyph = tool_glyph(name);
    let is_denied =
        result.is_some_and(|(result_text, is_error)| *is_error && is_denied_result(result_text));

    let (fallback_icon, icon_style, name_style) = styles_for_state(state, is_denied, theme);
    let state_icon = state_icon(state, fallback_icon, activity_frame, animations_enabled);

    let mut lines = Vec::new();

    if block_mode {
        let bg = theme.background_panel;
        let parsed = serde_json::from_str::<Value>(arguments.trim()).ok();
        let preview_limit = if normalized == "bash" || normalized == "shell" {
            10usize
        } else {
            6usize
        };
        let is_error_result = result.is_some_and(|(_, is_error)| *is_error);
        let total_output_lines = result.map_or(0, |(result_text, _)| result_text.lines().count());
        let collapsed_limit = if is_error_result {
            if show_tool_details {
                3
            } else {
                1
            }
        } else {
            preview_limit
        };
        let collapsible = if is_error_result {
            total_output_lines > collapsed_limit
        } else {
            show_tool_details && total_output_lines > preview_limit
        };
        let hidden_lines = total_output_lines.saturating_sub(collapsed_limit);

        let mut main_spans = vec![
            block_prefix(theme, bg),
            Span::styled(format!("{} ", state_icon), icon_style.bg(bg)),
        ];

        if normalized == "bash" || normalized == "shell" {
            main_spans.push(Span::styled("$ ", icon_style.bg(bg)));
            match shell_command_text(arguments) {
                Some(command) => main_spans.push(Span::styled(command, name_style.bg(bg))),
                None => main_spans.push(Span::styled(name.to_string(), name_style.bg(bg))),
            }
        } else {
            main_spans.push(Span::styled(format!("{} ", glyph), icon_style.bg(bg)));
            main_spans.push(Span::styled(name.to_string(), name_style.bg(bg)));
            let parsed = serde_json::from_str::<Value>(arguments.trim()).ok();
            if let Some(argument_preview) =
                tool_argument_preview(&normalized, parsed.as_ref(), arguments)
            {
                main_spans.push(Span::styled(
                    format!("  {}", argument_preview),
                    Style::default().fg(theme.text_muted).bg(bg),
                ));
            }
            if matches!(
                normalized.as_str(),
                "glob" | "grep" | "search" | "ripgrep" | "list" | "ls"
            ) {
                if let Some((result_text, _)) = result {
                    let count = result_text
                        .lines()
                        .filter(|line| !line.trim().is_empty())
                        .count();
                    main_spans.push(Span::styled(
                        format!("  ({} matches)", count),
                        Style::default().fg(theme.text_muted).bg(bg),
                    ));
                }
            }
        }

        if matches!(state, ToolState::Running) && normalized != "bash" && normalized != "shell" {
            main_spans.push(Span::styled(
                "  running…",
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD)
                    .bg(bg),
            ));
        }

        if is_denied {
            main_spans.push(Span::styled(
                "  denied",
                Style::default()
                    .fg(theme.error)
                    .add_modifier(Modifier::BOLD)
                    .bg(bg),
            ));
        }

        if collapsible {
            main_spans.push(Span::styled(
                format!("  {}", if expanded { "▾" } else { "▸" }),
                Style::default().fg(theme.text_muted).bg(bg),
            ));
        }

        lines.push(Line::from(main_spans));

        // Purpose-built content derived from the call arguments, ported from the
        // previously-unused per-tool views.
        if show_tool_details {
            lines.extend(tool_detail_lines(&normalized, parsed.as_ref(), theme, bg));
        }

        if let Some((result_text, is_error)) = result {
            if *is_error {
                let mut iter = result_text.lines();
                if let Some(first_line) = iter.next() {
                    lines.push(block_content_line(
                        format!("Error: {}", first_line.trim()),
                        Style::default().fg(theme.error),
                        theme,
                        bg,
                    ));
                }

                if expanded {
                    for line in iter {
                        lines.push(block_content_line(
                            line.to_string(),
                            Style::default().fg(theme.error),
                            theme,
                            bg,
                        ));
                    }
                } else if show_tool_details {
                    for line in iter.take(2) {
                        lines.push(block_content_line(
                            line.to_string(),
                            Style::default().fg(theme.error),
                            theme,
                            bg,
                        ));
                    }
                }
            } else if show_tool_details {
                let output_lines = result_text.lines().collect::<Vec<_>>();
                let line_count = output_lines.len();

                lines.push(block_content_line(
                    format!("({} lines of output)", line_count),
                    Style::default().fg(theme.text_muted),
                    theme,
                    bg,
                ));

                let visible = if expanded {
                    line_count
                } else {
                    preview_limit.min(line_count)
                };
                for line in output_lines.iter().take(visible) {
                    lines.push(block_content_line(
                        line.to_string(),
                        Style::default().fg(theme.text),
                        theme,
                        bg,
                    ));
                }
            }
        }

        if collapsible {
            let affordance = if expanded {
                "▾ click to collapse".to_string()
            } else {
                format!("▸ {} more lines — click to expand", hidden_lines)
            };
            lines.push(block_content_line(
                affordance,
                Style::default().fg(theme.info).add_modifier(Modifier::BOLD),
                theme,
                bg,
            ));
        }

        return ToolCallRender { lines, collapsible };
    }

    // Inline mode
    let mut main_spans = vec![
        Span::styled(format!("{} ", state_icon), icon_style),
        Span::styled(format!("{} ", glyph), Style::default().fg(theme.tool_icon)),
        Span::styled(name.to_string(), name_style),
    ];

    // Inline result summary for completed non-block tools
    if let Some((result_text, is_error)) = result {
        if *is_error {
            let first_line = result_text.lines().next().unwrap_or(result_text).trim();
            main_spans.push(Span::styled(
                format!(" — {}", format_preview_line(first_line, 96)),
                Style::default().fg(theme.error),
            ));
            if is_denied {
                main_spans.push(Span::styled(
                    " (denied)",
                    Style::default()
                        .fg(theme.error)
                        .add_modifier(Modifier::BOLD),
                ));
            }
        } else {
            let line_count = result_text.lines().count();
            if line_count <= 1 {
                let summary = result_text.trim();
                if !summary.is_empty() && summary.len() <= 80 {
                    main_spans.push(Span::styled(
                        format!(" — {}", summary),
                        Style::default().fg(theme.text_muted),
                    ));
                }
            }
        }
    }

    if matches!(state, ToolState::Running) {
        main_spans.push(Span::styled(
            "  running…",
            Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD),
        ));
    }

    lines.push(Line::from(main_spans));

    if show_tool_details {
        let parsed = serde_json::from_str::<Value>(arguments.trim()).ok();
        if let Some(argument_preview) =
            tool_argument_preview(&normalized, parsed.as_ref(), arguments)
        {
            lines.push(Line::from(Span::styled(
                format!("    {}", argument_preview),
                Style::default().fg(theme.text_muted),
            )));
        }
    }

    ToolCallRender {
        lines,
        collapsible: false,
    }
}

/// Extract the raw shell command text from a bash/shell call's arguments,
/// without any display prefix.
fn shell_command_text(arguments: &str) -> Option<String> {
    let raw = arguments.trim();
    let parsed = serde_json::from_str::<Value>(raw).ok();
    parsed
        .as_ref()
        .and_then(extract_shell_command)
        .or_else(|| (!raw.is_empty()).then_some(raw.to_string()))
}

/// FEAT-056: render a bash/shell call as a terminal-style block.
///
/// Layout: every command line is `$ `-prefixed and wrapped to the content
/// width; output lines sit in an inset `│ ` region; a trailing status line
/// shows running/failed/exit state. The `Command exited with code:` line the
/// tool appends to failed output is lifted into that status line.
fn render_bash_block(
    arguments: &str,
    state: ToolState,
    result: Option<&(String, bool)>,
    show_tool_details: bool,
    show_terminal_output: bool,
    expanded: bool,
    width: usize,
    activity_frame: usize,
    animations_enabled: bool,
    theme: &Theme,
) -> ToolCallRender {
    let bg = theme.background_panel;
    let is_denied =
        result.is_some_and(|(result_text, is_error)| *is_error && is_denied_result(result_text));
    let (fallback_icon, icon_style, name_style) = styles_for_state(state, is_denied, theme);
    let state_icon = state_icon(state, fallback_icon, activity_frame, animations_enabled);
    let command = shell_command_text(arguments).unwrap_or_default();

    let mut lines = Vec::new();

    let show_icon = !matches!(state, ToolState::Completed);
    let icon_width = if show_icon { 2usize } else { 0usize };
    let command_width = width
        .saturating_sub(2 /* block prefix */ + icon_width + 2 /* "$ " */)
        .max(8);
    let segments = wrap_text(&command, command_width);
    let segments = if segments.is_empty() {
        vec![String::new()]
    } else {
        segments
    };
    for (idx, segment) in segments.iter().enumerate() {
        let mut spans = vec![block_prefix(theme, bg)];
        if show_icon {
            if idx == 0 {
                spans.push(Span::styled(format!("{} ", state_icon), icon_style.bg(bg)));
            } else {
                spans.push(Span::styled("  ".to_string(), icon_style.bg(bg)));
            }
        }
        spans.push(Span::styled(
            "$ ",
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD)
                .bg(bg),
        ));
        spans.push(Span::styled(segment.clone(), name_style.bg(bg)));
        lines.push(Line::from(spans));
    }

    let (output_text, is_error) = match result {
        Some((text, is_error)) => (strip_exit_line(text), *is_error),
        None => (String::new(), false),
    };
    let output_lines: Vec<&str> = if output_text.is_empty() {
        Vec::new()
    } else {
        output_text.lines().collect()
    };
    let total_output_lines = output_lines.len();
    let show_body = show_tool_details && show_terminal_output;
    let collapsed_limit = if is_error {
        if show_body {
            3
        } else {
            1
        }
    } else {
        10
    };
    let collapsible = if is_error {
        total_output_lines > collapsed_limit
    } else {
        show_body && total_output_lines > collapsed_limit
    };
    let hidden_lines = total_output_lines.saturating_sub(collapsed_limit);

    if show_body && !output_lines.is_empty() {
        if is_error {
            let mut iter = output_lines.iter();
            if let Some(first_line) = iter.next() {
                lines.push(bash_output_line(
                    format!("Error: {}", first_line.trim()),
                    Style::default().fg(theme.error),
                    theme,
                    bg,
                ));
            }
            if expanded {
                for line in iter {
                    lines.push(bash_output_line(
                        line.to_string(),
                        Style::default().fg(theme.error),
                        theme,
                        bg,
                    ));
                }
            } else {
                for line in iter.take(2) {
                    lines.push(bash_output_line(
                        line.to_string(),
                        Style::default().fg(theme.error),
                        theme,
                        bg,
                    ));
                }
            }
        } else {
            lines.push(block_content_line(
                format!("({} lines of output)", total_output_lines),
                Style::default().fg(theme.text_muted),
                theme,
                bg,
            ));
            let visible = if expanded {
                total_output_lines
            } else {
                collapsed_limit.min(total_output_lines)
            };
            for line in output_lines.iter().take(visible) {
                lines.push(bash_output_line(
                    line.to_string(),
                    Style::default().fg(theme.text),
                    theme,
                    bg,
                ));
            }
        }
    }

    if let Some((label, status_error)) = bash_status(state, result) {
        let color = if status_error {
            theme.error
        } else if matches!(state, ToolState::Running) {
            theme.warning
        } else {
            theme.text_muted
        };
        lines.push(block_content_line(
            label,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
            theme,
            bg,
        ));
    }

    if collapsible {
        let affordance = if expanded {
            "▾ click to collapse".to_string()
        } else {
            format!("▸ {} more lines — click to expand", hidden_lines)
        };
        lines.push(block_content_line(
            affordance,
            Style::default().fg(theme.info).add_modifier(Modifier::BOLD),
            theme,
            bg,
        ));
    }

    ToolCallRender { lines, collapsible }
}

fn bash_output_line(
    content: impl Into<String>,
    style: Style,
    theme: &Theme,
    background: ratatui::style::Color,
) -> Line<'static> {
    Line::from(vec![
        block_prefix(theme, background),
        Span::styled(format!("│ {}", content.into()), style.bg(background)),
    ])
}

fn strip_exit_line(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("Command exited with code:"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn bash_status(state: ToolState, result: Option<&(String, bool)>) -> Option<(String, bool)> {
    match state {
        ToolState::Pending => None,
        ToolState::Running => Some(("running…".to_string(), false)),
        ToolState::Completed => Some(("exit 0".to_string(), false)),
        ToolState::Failed => {
            let code = result.and_then(|(text, _)| parse_exit_code(text));
            Some((
                code.map(|code| format!("exit {}", code))
                    .unwrap_or_else(|| "failed".to_string()),
                true,
            ))
        }
    }
}

fn parse_exit_code(text: &str) -> Option<i32> {
    text.lines().rev().find_map(|line| {
        line.trim()
            .strip_prefix("Command exited with code:")
            .and_then(|rest| rest.trim().parse::<i32>().ok())
    })
}

/// Word-aware wrap of a plain string with a hard-break fallback.
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![text.to_string()];
    }
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_width = 0usize;

    for word in text.split(' ') {
        let word_width: usize = word
            .chars()
            .map(|ch| UnicodeWidthChar::width(ch).unwrap_or(0))
            .sum();
        if word_width > width {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
                current_width = 0;
            }
            for ch in word.chars() {
                let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
                if current_width + ch_width > width && !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    current_width = 0;
                }
                current.push(ch);
                current_width += ch_width;
            }
            continue;
        }
        if current_width + word_width > width && !current.is_empty() {
            out.push(std::mem::take(&mut current));
            current_width = 0;
        }
        if !current.is_empty() {
            current.push(' ');
            current_width += 1;
        }
        current.push_str(word);
        current_width += word_width;
    }

    if !current.is_empty() || out.is_empty() {
        out.push(current);
    }
    out
}

fn block_prefix(theme: &Theme, background: ratatui::style::Color) -> Span<'static> {
    Span::styled(
        "  ",
        Style::default().fg(theme.border_subtle).bg(background),
    )
}

fn block_content_line(
    content: impl Into<String>,
    style: Style,
    theme: &Theme,
    background: ratatui::style::Color,
) -> Line<'static> {
    Line::from(vec![
        block_prefix(theme, background),
        Span::styled(format!("  {}", content.into()), style.bg(background)),
    ])
}

fn styles_for_state(
    state: ToolState,
    is_denied: bool,
    theme: &Theme,
) -> (&'static str, Style, Style) {
    match state {
        ToolState::Pending => (
            "◯",
            Style::default().fg(theme.warning),
            Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD),
        ),
        ToolState::Running => (
            "◐",
            Style::default().fg(theme.warning),
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
        ),
        ToolState::Completed => (
            "●",
            Style::default().fg(theme.success),
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
        ),
        ToolState::Failed => {
            let mut name_style = Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD);
            if is_denied {
                name_style = name_style.add_modifier(Modifier::CROSSED_OUT);
            }
            ("✗", Style::default().fg(theme.error), name_style)
        }
    }
}

fn normalize_tool_name(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('-', "_")
}

fn tool_argument_preview(
    normalized_name: &str,
    parsed: Option<&Value>,
    arguments: &str,
) -> Option<String> {
    let raw = arguments.trim();

    if normalized_name == "bash" || normalized_name == "shell" {
        let command = parsed
            .and_then(extract_shell_command)
            .or_else(|| (!raw.is_empty()).then_some(raw.to_string()))?;
        return Some(format!("$ {}", command.trim()));
    }

    if matches!(normalized_name, "read" | "readfile" | "read_file") {
        if let Some(path) = parsed.and_then(extract_path) {
            return Some(match read_line_range(parsed) {
                Some((start, end)) => format!("→ {} (lines {}-{})", path, start, end),
                None => format!("→ {}", path),
            });
        }
    }

    if matches!(
        normalized_name,
        "write" | "writefile" | "write_file" | "edit" | "editfile" | "edit_file" | "multiedit"
    ) {
        if let Some(path) = parsed.and_then(extract_path) {
            return Some(format!("← {}", path));
        }
    }

    if matches!(normalized_name, "glob" | "grep" | "search" | "ripgrep") {
        if let Some(pattern) = parsed
            .and_then(|value| value.get("pattern"))
            .and_then(Value::as_str)
        {
            return Some(
                match parsed
                    .and_then(|value| value.get("path"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                {
                    Some(path) => format!("{} in {}", pattern, path),
                    None => pattern.to_string(),
                },
            );
        }
    }

    if matches!(normalized_name, "list" | "ls" | "listdir" | "list_dir") {
        if let Some(path) = parsed.and_then(extract_path) {
            return Some(path);
        }
    }

    if matches!(normalized_name, "webfetch" | "web_fetch" | "fetch") {
        if let Some(url) = parsed
            .and_then(|value| value.get("url"))
            .and_then(Value::as_str)
        {
            return Some(url.to_string());
        }
    }

    if matches!(normalized_name, "websearch" | "web_search") {
        if let Some(query) = parsed
            .and_then(|value| value.get("query"))
            .and_then(Value::as_str)
        {
            return Some(query.to_string());
        }
    }

    if normalized_name == "skill" {
        if let Some(skill) = parsed
            .and_then(|value| value.get("name"))
            .and_then(Value::as_str)
        {
            return Some(skill.to_string());
        }
    }

    if matches!(normalized_name, "task" | "subagent") {
        if let Some(description) = parsed
            .and_then(|value| value.get("description").or_else(|| value.get("prompt")))
            .and_then(Value::as_str)
        {
            return Some(collapse_whitespace(description));
        }
    }

    if raw.is_empty() {
        return None;
    }

    let first = raw.lines().next().unwrap_or(raw).trim();
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

/// Purpose-built content lines for tools whose dead views showed more than the
/// generic argument preview (FEAT-055).
fn tool_detail_lines(
    normalized: &str,
    parsed: Option<&Value>,
    theme: &Theme,
    bg: ratatui::style::Color,
) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    match normalized {
        "write" | "writefile" | "write_file" => {
            if let Some(content) = parsed
                .and_then(|value| value.get("content"))
                .and_then(Value::as_str)
            {
                for line in content.lines().take(6) {
                    out.push(block_content_line(
                        format!("+ {}", line),
                        Style::default().fg(theme.success),
                        theme,
                        bg,
                    ));
                }
            }
        }
        "edit" | "editfile" | "edit_file" | "multiedit" => {
            if let Some(old) = parsed
                .and_then(|value| value.get("old_string"))
                .and_then(Value::as_str)
            {
                for line in old.lines().take(4) {
                    out.push(block_content_line(
                        format!("- {}", line),
                        Style::default().fg(theme.error),
                        theme,
                        bg,
                    ));
                }
            }
            if let Some(new) = parsed
                .and_then(|value| value.get("new_string"))
                .and_then(Value::as_str)
            {
                for line in new.lines().take(4) {
                    out.push(block_content_line(
                        format!("+ {}", line),
                        Style::default().fg(theme.success),
                        theme,
                        bg,
                    ));
                }
            }
        }
        "apply_patch" | "applypatch" => {
            if let Some(patch) = parsed
                .and_then(|value| value.get("patchText").or_else(|| value.get("patch")))
                .and_then(Value::as_str)
            {
                let mut files: Vec<&str> = patch
                    .lines()
                    .filter_map(|line| {
                        line.strip_prefix("+++ b/")
                            .or_else(|| line.strip_prefix("+++ "))
                            .map(str::trim)
                    })
                    .filter(|file| !file.is_empty() && *file != "/dev/null")
                    .collect();
                files.dedup();
                if !files.is_empty() {
                    out.push(block_content_line(
                        format!("({} files)", files.len()),
                        Style::default().fg(theme.text_muted),
                        theme,
                        bg,
                    ));
                    for file in files.iter().take(8) {
                        out.push(block_content_line(
                            (*file).to_string(),
                            Style::default().fg(theme.info),
                            theme,
                            bg,
                        ));
                    }
                }
            }
        }
        "todowrite" | "todo_write" => {
            if let Some(todos) = parsed
                .and_then(|value| value.get("todos"))
                .and_then(Value::as_array)
            {
                for item in todos {
                    let content = item
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if content.is_empty() {
                        continue;
                    }
                    let status = item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("pending");
                    let (icon, color) = match status {
                        "completed" => ("●", theme.success),
                        "in_progress" => ("◐", theme.warning),
                        _ => ("○", theme.text_muted),
                    };
                    out.push(Line::from(vec![
                        block_prefix(theme, bg),
                        Span::styled(format!("  {} ", icon), Style::default().fg(color).bg(bg)),
                        Span::styled(content.to_string(), Style::default().fg(theme.text).bg(bg)),
                    ]));
                }
            }
        }
        _ => {}
    }
    out
}

fn read_line_range(parsed: Option<&Value>) -> Option<(usize, usize)> {
    let value = parsed?;
    let offset = value.get("offset").and_then(Value::as_u64);
    let limit = value.get("limit").and_then(Value::as_u64);
    match (offset, limit) {
        (None, None) => None,
        (Some(offset), Some(limit)) => {
            let start = offset.max(1);
            let end = start.saturating_add(limit.saturating_sub(1));
            Some((start as usize, end as usize))
        }
        (Some(offset), None) => {
            let start = offset.max(1);
            Some((start as usize, start as usize))
        }
        (None, Some(limit)) => Some((1, limit.max(1) as usize)),
    }
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_shell_command(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    for key in ["command", "cmd", "script", "input", "text"] {
        if let Some(command) = object.get(key).and_then(|v| v.as_str()) {
            let trimmed = command.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_path(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    for key in [
        "path",
        "file",
        "filename",
        "filepath",
        "target",
        "destination",
        "to",
        "from",
    ] {
        if let Some(path) = object.get(key).and_then(|v| v.as_str()) {
            let trimmed = path.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub(crate) fn is_denied_result(result_text: &str) -> bool {
    let lower = result_text.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("denied")
        || lower.contains("not permitted")
        || lower.contains("forbidden")
}

fn format_preview_line(line: &str, max_chars: usize) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let truncated: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn result_map(id: &str, text: &str, is_error: bool) -> HashMap<String, (String, bool)> {
        let mut map = HashMap::new();
        map.insert(id.to_string(), (text.to_string(), is_error));
        map
    }

    fn body(render: &ToolCallRender) -> String {
        render
            .lines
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

    fn rendered(
        id: &str,
        results: &HashMap<String, (String, bool)>,
        show_tool_details: bool,
        expanded: bool,
    ) -> ToolCallRender {
        render_tool_call(
            id,
            "bash",
            "{\"command\":\"ls\"}",
            ToolState::Completed,
            results,
            show_tool_details,
            true,
            expanded,
            120,
            0,
            true,
            &Theme::default(),
        )
    }

    #[test]
    fn long_output_is_collapsible_and_expands_to_every_line() {
        let id = "call-long";
        let output = (1..=25)
            .map(|i| format!("line {}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let results = result_map(id, &output, false);

        let collapsed = rendered(id, &results, true, false);
        assert!(collapsed.collapsible);
        let collapsed_body = body(&collapsed);
        assert!(collapsed_body.contains("(25 lines of output)"));
        assert!(collapsed_body.contains("▸ 15 more lines — click to expand"));
        assert!(!collapsed_body.contains("line 11"));

        let expanded = rendered(id, &results, true, true);
        assert!(expanded.collapsible);
        let expanded_body = body(&expanded);
        assert!(expanded_body.contains("line 25"));
        assert!(expanded_body.contains("▾ click to collapse"));
        assert!(!expanded_body.contains("more lines"));
    }

    #[test]
    fn output_within_preview_is_not_collapsible() {
        let id = "call-short";
        let output = (1..=4)
            .map(|i| format!("line {}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let results = result_map(id, &output, false);

        let render = rendered(id, &results, true, false);
        assert!(!render.collapsible);
        assert!(!body(&render).contains("click to expand"));
    }

    #[test]
    fn completed_call_renders_nothing_when_details_are_hidden() {
        let id = "call-hidden";
        let results = result_map(id, "one\ntwo\nthree\nfour", false);

        let render = rendered(id, &results, false, false);
        assert!(render.lines.is_empty());
        assert!(!render.collapsible);
    }

    #[test]
    fn terminal_output_off_shows_only_command_and_status() {
        let id = "call-terminal-off";
        let output = (1..=25)
            .map(|i| format!("line {}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let results = result_map(id, &output, false);

        let render = render_tool_call(
            id,
            "bash",
            "{\"command\":\"ls\"}",
            ToolState::Completed,
            &results,
            true,
            false,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains("$ ls"), "expected the command row: {body}");
        assert!(body.contains("exit 0"), "expected the status line: {body}");
        assert!(
            !body.contains("lines of output"),
            "output summary must be hidden: {body}"
        );
        assert!(
            !body.contains("line 1"),
            "output body must be hidden: {body}"
        );
        assert!(
            !body.contains("click to expand"),
            "affordance must be hidden: {body}"
        );
        assert!(!render.collapsible);
    }

    #[test]
    fn terminal_output_on_keeps_output_and_expand_affordance() {
        let id = "call-terminal-on";
        let output = (1..=25)
            .map(|i| format!("line {}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let results = result_map(id, &output, false);

        let render = render_tool_call(
            id,
            "bash",
            "{\"command\":\"ls\"}",
            ToolState::Completed,
            &results,
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains("(25 lines of output)"));
        assert!(body.contains("line 1"));
        assert!(body.contains("click to expand"));
        assert!(render.collapsible);
    }

    #[test]
    fn terminal_output_off_still_shows_running_and_failed_status() {
        let running = render_tool_call(
            "call-terminal-running",
            "bash",
            "{\"command\":\"sleep 1\"}",
            ToolState::Running,
            &HashMap::new(),
            true,
            false,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let running_body = body(&running);
        assert!(running_body.contains("$ sleep 1"));
        assert!(running_body.contains("running…"));
        assert!(!running.collapsible);

        let id = "call-terminal-failed";
        let results = result_map(id, "boom\nCommand exited with code: 3", true);
        let failed = render_tool_call(
            id,
            "bash",
            "{\"command\":\"false\"}",
            ToolState::Failed,
            &results,
            true,
            false,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let failed_body = body(&failed);
        assert!(failed_body.contains("$ false"));
        assert!(failed_body.contains("exit 3"));
        assert!(
            !failed_body.contains("boom"),
            "error body must be hidden: {failed_body}"
        );
        assert!(!failed.collapsible);
    }

    #[test]
    fn error_output_expands_beyond_collapsed_preview() {
        let id = "call-error";
        let output = (1..=6)
            .map(|i| format!("error {}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let results = result_map(id, &output, true);

        let collapsed = render_tool_call(
            id,
            "bash",
            "{\"command\":\"false\"}",
            ToolState::Failed,
            &results,
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        assert!(collapsed.collapsible);
        let collapsed_body = body(&collapsed);
        assert!(!collapsed_body.contains("error 6"));
        assert!(collapsed_body.contains("click to expand"));

        let expanded = render_tool_call(
            id,
            "bash",
            "{\"command\":\"false\"}",
            ToolState::Failed,
            &results,
            true,
            true,
            true,
            120,
            0,
            true,
            &Theme::default(),
        );
        assert!(body(&expanded).contains("error 6"));
    }

    #[test]
    fn todowrite_renders_status_icons_and_content() {
        let args = r#"{"todos":[{"content":"first thing","status":"completed"},{"content":"second thing","status":"in_progress"}]}"#;
        let render = render_tool_call(
            "call-todo",
            "todowrite",
            args,
            ToolState::Running,
            &HashMap::new(),
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains("first thing"));
        assert!(body.contains("second thing"));
        assert!(body.contains('●'));
        assert!(body.contains('◐'));
    }

    #[test]
    fn edit_renders_old_and_new_lines() {
        let args =
            r#"{"file_path":"/tmp/a.rs","old_string":"let x = 1;","new_string":"let x = 2;"}"#;
        let render = render_tool_call(
            "call-edit",
            "edit",
            args,
            ToolState::Completed,
            &HashMap::new(),
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains("- let x = 1;"));
        assert!(body.contains("+ let x = 2;"));
    }

    #[test]
    fn glob_reports_match_count_and_pattern() {
        let args = r#"{"pattern":"*.rs"}"#;
        let results = result_map("call-glob", "a.rs\nb.rs\nc.rs", false);
        let render = render_tool_call(
            "call-glob",
            "glob",
            args,
            ToolState::Completed,
            &results,
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains("*.rs"));
        assert!(body.contains("(3 matches)"));
    }

    #[test]
    fn long_output_lines_are_not_truncated_at_96_columns() {
        let id = "call-wide";
        let long = "x".repeat(140);
        let results = result_map(id, &format!("{long}\n{long}\n{long}\n{long}"), false);
        let render = render_tool_call(
            id,
            "bash",
            "{\"command\":\"echo\"}",
            ToolState::Completed,
            &results,
            true,
            true,
            true,
            120,
            0,
            true,
            &Theme::default(),
        );
        assert!(body(&render).contains(&long));
    }

    #[test]
    fn long_bash_command_wraps_onto_multiple_prompt_lines() {
        let args = r#"{"command":"echo aaaaaaaaaa bbbbbbbbbb cccccccccc dddddddddd"}"#;
        let render = render_tool_call(
            "call-wrap",
            "bash",
            args,
            ToolState::Completed,
            &HashMap::new(),
            true,
            true,
            false,
            20,
            0,
            true,
            &Theme::default(),
        );
        let prompt_lines = render
            .lines
            .iter()
            .filter(|line| line.spans.iter().any(|span| span.content.contains("$ ")))
            .count();
        assert!(
            prompt_lines >= 2,
            "expected wrapped prompt lines: {prompt_lines}"
        );
    }

    #[test]
    fn failed_bash_lifts_exit_code_into_a_status_line() {
        let id = "call-fail";
        let results = result_map(id, "boom\nCommand exited with code: 3", true);
        let render = render_tool_call(
            id,
            "bash",
            "{\"command\":\"false\"}",
            ToolState::Failed,
            &results,
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains("exit 3"));
        assert!(!body.contains("Command exited with code:"));
    }

    #[test]
    fn running_grep_row_animates_and_labels_running() {
        let render = render_tool_call(
            "call-running-grep",
            "grep",
            r#"{"pattern":"TODO","path":"src"}"#,
            ToolState::Running,
            &HashMap::new(),
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(
            body.contains("⠋"),
            "expected an animated loading glyph: {body}"
        );
        assert!(
            body.contains("running…"),
            "expected a running label: {body}"
        );
        assert!(
            body.contains("TODO in src"),
            "expected the argument preview: {body}"
        );
    }

    #[test]
    fn running_tool_row_uses_static_glyph_when_animations_disabled() {
        let render = render_tool_call(
            "call-static-grep",
            "grep",
            r#"{"pattern":"TODO"}"#,
            ToolState::Running,
            &HashMap::new(),
            true,
            true,
            false,
            120,
            0,
            false,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(body.contains('◐'), "expected static running glyph: {body}");
        assert!(!body.contains("⠋"), "must not animate: {body}");
        assert!(body.contains("running…"));
    }

    #[test]
    fn completed_tool_row_is_not_labelled_running() {
        let results = result_map("call-done-grep", "a.rs\nb.rs", false);
        let render = render_tool_call(
            "call-done-grep",
            "grep",
            r#"{"pattern":"TODO"}"#,
            ToolState::Completed,
            &results,
            true,
            true,
            false,
            120,
            0,
            true,
            &Theme::default(),
        );
        let body = body(&render);
        assert!(!body.contains("running…"));
        assert!(body.contains("(2 matches)"));
    }

    #[test]
    fn running_tool_run_summary_animates_and_labels_running() {
        let line = render_tool_run_summary(
            3,
            ToolState::Running,
            false,
            false,
            1,
            true,
            &Theme::default(),
        );
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            text.contains('⠙'),
            "expected the second animated frame: {text}"
        );
        assert!(text.contains("running…"));
        assert!(text.contains("3 tool calls"));
    }

    const QUESTION_ARGS: &str = r#"{
        "questions": [
            {
                "question": "Which database?",
                "header": "Database",
                "options": [
                    {"label": "PostgreSQL", "description": "Relational database"},
                    {"label": "SQLite", "description": "Embedded database"}
                ],
                "multiple": false,
                "custom": true
            },
            {
                "question": "Which features?",
                "header": "Features",
                "options": [
                    {"label": "Auth", "description": "Sign-in"},
                    {"label": "Billing", "description": "Payments"},
                    {"label": "Search", "description": "Lookup"}
                ],
                "multiple": true,
                "custom": false
            }
        ]
    }"#;

    const QUESTION_RESULT: &str = "User has answered your questions: \"Which database?\"=\"SQLite\", \"Which features?\"=\"Auth, Search\". You can now continue with the user's answers in mind.";

    fn render_question(
        result: &str,
        is_error: bool,
        show_tool_details: bool,
        expanded: bool,
    ) -> ToolCallRender {
        let results = result_map("call-question", result, is_error);
        render_tool_call(
            "call-question",
            "question",
            QUESTION_ARGS,
            if is_error {
                ToolState::Failed
            } else {
                ToolState::Completed
            },
            &results,
            show_tool_details,
            true,
            expanded,
            120,
            0,
            true,
            &Theme::default(),
        )
    }

    #[test]
    fn question_block_summarizes_answers_and_hides_options_when_collapsed() {
        let render = render_question(QUESTION_RESULT, false, true, false);
        assert!(render.collapsible);
        let body = body(&render);
        assert!(body.contains("Which database?"));
        assert!(body.contains("→ SQLite"));
        assert!(body.contains("Which features?"));
        assert!(body.contains("→ Auth, Search"));
        assert!(body.contains("2/2 answered"));
        assert!(body.contains("Expand all questions"));
        // Unselected options stay out of the compact view.
        assert!(!body.contains("PostgreSQL"));
        assert!(!body.contains("Billing"));
    }

    #[test]
    fn question_block_expand_lists_every_option_and_marks_selected() {
        let render = render_question(QUESTION_RESULT, false, true, true);
        let body = body(&render);
        assert!(body.contains("✓ SQLite"));
        assert!(body.contains("· PostgreSQL"));
        assert!(body.contains("✓ Auth"));
        assert!(body.contains("· Billing"));
        assert!(body.contains("✓ Search"));
        assert!(body.contains("Collapse questions"));
    }

    #[test]
    fn question_block_marks_unanswered_questions() {
        let result = "User has answered your questions: \"Which database?\"=\"SQLite\", \"Which features?\"=\"Unanswered\". You can now continue with the user's answers in mind.";
        let render = render_question(result, false, true, false);
        let body = body(&render);
        assert!(body.contains("1/2 answered"));
        assert!(body.contains("Unanswered"));
    }

    #[test]
    fn question_block_shows_even_when_tool_details_are_hidden() {
        let render = render_question(QUESTION_RESULT, false, false, false);
        assert!(!render.lines.is_empty());
        assert!(body(&render).contains("→ SQLite"));
    }

    #[test]
    fn dismissed_question_block_reports_dismissal_and_keeps_options() {
        let render = render_question("The user dismissed this question", true, true, true);
        let body = body(&render);
        assert!(body.contains("dismissed"));
        assert!(body.contains("Dismissed"));
        assert!(body.contains("· PostgreSQL"));
    }

    #[test]
    fn question_answer_parser_splits_multi_select_and_treats_unanswered_as_empty() {
        let questions = vec![
            QuestionRenderPrompt {
                question: "Which database?".to_string(),
                header: None,
                options: Vec::new(),
            },
            QuestionRenderPrompt {
                question: "Which features?".to_string(),
                header: None,
                options: Vec::new(),
            },
        ];
        let answers = parse_question_answers(&questions, QUESTION_RESULT);
        assert_eq!(answers[0], vec!["SQLite".to_string()]);
        assert_eq!(answers[1], vec!["Auth".to_string(), "Search".to_string()]);

        let unanswered = parse_question_answers(
            &questions,
            "User has answered your questions: \"Which database?\"=\"Unanswered\", \"Which features?\"=\"Unanswered\". You can now continue with the user's answers in mind.",
        );
        assert!(unanswered[0].is_empty());
        assert!(unanswered[1].is_empty());
    }
}
