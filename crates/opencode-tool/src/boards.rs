use async_trait::async_trait;
use serde::Deserialize;
use std::path::Path;
use std::process::Stdio;

use crate::{PermissionRequest, Tool, ToolContext, ToolError, ToolResult};

const MAX_OUTPUT_BYTES: usize = 50 * 1024;

/// Read-mostly boards surface that wraps the `bd` CLI.
///
/// This tool makes board state cheap to read from inside the product without
/// shelling out to `bash`. Writes are explicit only: every mutating action
/// requires a card id or a new-card payload, and unknown lanes are rejected
/// against the workspace `board.toml`. The tool never auto-moves, auto-closes,
/// or changes a disposition, and it never re-implements board semantics — the
/// `bd`/boards-plugin CLI remains the single source of truth (FEAT-082).
pub struct BoardsTool;

#[derive(Debug, Deserialize)]
struct BoardsInput {
    action: String,
    #[serde(default)]
    lane: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    board: Option<String>,
}

#[async_trait]
impl Tool for BoardsTool {
    fn id(&self) -> &str {
        "boards"
    }

    fn description(&self) -> &str {
        "Read and (explicitly) update the project board via the `bd` CLI. Read actions: \
         \"list\" (by lane), \"show\" (card contents), \"status\", \"attention\" (surface \
         attention/needs_human items verbatim without clearing them), \"duplicates\", \
         \"claims\" (live agent work-claims), and \"check_claims\" (who owns a card). Write \
         actions are explicit only and require a card id or payload: \"new\", \"promote\", \
         \"demote\", \"remove\". Cards are never auto-moved or auto-closed."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "list", "show", "status", "attention", "duplicates",
                        "claims", "check_claims", "new", "promote", "demote", "remove"
                    ],
                    "description": "Which board operation to perform"
                },
                "lane": {
                    "type": "string",
                    "description": "Lane name(s) for action \"list\"; comma-separated, or \"all\". Unknown lanes are rejected."
                },
                "id": {
                    "type": "string",
                    "description": "Card id or unique name (required for show/status/check_claims/promote/demote/remove)"
                },
                "name": {
                    "type": "string",
                    "description": "New card title (required for action \"new\")"
                },
                "area": {
                    "type": "string",
                    "description": "Optional area/id prefix for action \"new\""
                },
                "board": {
                    "type": "string",
                    "description": "Optional board name (defaults to the configured board)"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(
        &self,
        args: serde_json::Value,
        ctx: ToolContext,
    ) -> Result<ToolResult, ToolError> {
        let input: BoardsInput =
            serde_json::from_value(args).map_err(|e| ToolError::InvalidArguments(e.to_string()))?;

        let lanes = read_board_lanes(&ctx.directory)?;
        let (bd_args, is_write) = build_command(&input, &lanes)?;

        if is_write {
            ctx.ask_permission(
                PermissionRequest::new("boards")
                    .with_metadata("action", serde_json::json!(&input.action))
                    .with_metadata("id", serde_json::json!(&input.id))
                    .with_metadata("name", serde_json::json!(&input.name)),
            )
            .await?;
        }

        let mut command = tokio::process::Command::new("bd");
        command
            .args(&bd_args)
            .current_dir(&ctx.directory)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let output = command.output().await.map_err(|e| {
            ToolError::ExecutionError(format!(
                "failed to run `bd` (is the boards-plugin installed?): {e}"
            ))
        })?;

        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(stderr.trim_end());
            text.push('\n');
        }

        // `bd --check-attention` and `--check-duplicates` exit non-zero to signal
        // "issues found"; that is still a successful read, not a tool failure.
        let signal_exit = matches!(input.action.as_str(), "attention" | "duplicates");
        if !output.status.success() && !signal_exit {
            return Err(ToolError::ExecutionError(format!(
                "`bd {}` exited with status {}: {}",
                bd_args.join(" "),
                output
                    .status
                    .code()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "signal".to_string()),
                if text.trim().is_empty() {
                    "(no output)"
                } else {
                    text.trim()
                }
            )));
        }

        let (text, truncated) = truncate_output(text);

        let mut metadata = std::collections::HashMap::new();
        metadata.insert("action".to_string(), serde_json::json!(&input.action));
        metadata.insert("write".to_string(), serde_json::json!(is_write));
        metadata.insert("command".to_string(), serde_json::json!(&bd_args));

        Ok(ToolResult {
            title: format!("boards: {}", input.action),
            output: text,
            metadata,
            truncated,
        })
    }
}

fn read_board_lanes(directory: &str) -> Result<Vec<String>, ToolError> {
    let path = Path::new(directory).join("board.toml");
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(_) => {
            return Err(ToolError::ExecutionError(format!(
                "not a boards workspace: {} not found",
                path.display()
            )))
        }
    };
    Ok(parse_lanes(&content))
}

/// Extract the lane list from a `board.toml` `lanes = [ ... ]` line.
fn parse_lanes(content: &str) -> Vec<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("lanes") {
            continue;
        }
        let Some(start) = trimmed.find('[') else {
            continue;
        };
        let Some(end) = trimmed.rfind(']') else {
            continue;
        };
        let inner = &trimmed[start + 1..end];
        return inner
            .split(',')
            .filter_map(|raw| {
                let value = raw.trim().trim_matches(|c| c == '"' || c == '\'');
                if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                }
            })
            .collect();
    }
    Vec::new()
}

/// Translate a validated action into `bd` arguments and whether it mutates state.
///
/// Kept as a pure function so tests can assert read actions never produce a
/// write flag and that writes require an explicit id/payload.
fn build_command(input: &BoardsInput, lanes: &[String]) -> Result<(Vec<String>, bool), ToolError> {
    let require_id = |action: &str| -> Result<String, ToolError> {
        input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                ToolError::InvalidArguments(format!("`id` is required for action \"{action}\""))
            })
    };

    let require_name = || -> Result<String, ToolError> {
        input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                ToolError::InvalidArguments("`name` is required for action \"new\"".to_string())
            })
    };

    let mut args: Vec<String> = Vec::new();
    let is_write = match input.action.as_str() {
        "list" => {
            if lanes.is_empty() {
                return Err(ToolError::ExecutionError(
                    "board.toml declares no lanes".to_string(),
                ));
            }
            let requested = input.lane.as_deref().unwrap_or("all");
            let selected = if requested == "all" {
                lanes.join(",")
            } else {
                let mut chosen = Vec::new();
                for lane in requested
                    .split(',')
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                {
                    if !lanes.iter().any(|known| known == lane) {
                        return Err(ToolError::InvalidArguments(format!(
                            "unknown lane `{lane}`; available lanes: {}",
                            lanes.join(", ")
                        )));
                    }
                    chosen.push(lane.to_string());
                }
                if chosen.is_empty() {
                    return Err(ToolError::InvalidArguments(
                        "`lane` is empty; pass a lane name or \"all\"".to_string(),
                    ));
                }
                chosen.join(",")
            };
            args.push("--list-columns".to_string());
            args.push(selected);
            false
        }
        "show" => {
            args.push("--view".to_string());
            args.push(require_id("show")?);
            false
        }
        "status" => {
            args.push("--status".to_string());
            args.push(require_id("status")?);
            false
        }
        "attention" => {
            args.push("--check-attention".to_string());
            false
        }
        "duplicates" => {
            args.push("--check-duplicates".to_string());
            false
        }
        "claims" => {
            args.push("--claims".to_string());
            false
        }
        "check_claims" => {
            args.push("--check-claims".to_string());
            args.push(require_id("check_claims")?);
            false
        }
        "new" => {
            args.push("--new".to_string());
            args.push(require_name()?);
            if let Some(area) = input
                .area
                .as_deref()
                .map(str::trim)
                .filter(|a| !a.is_empty())
            {
                args.push("--area".to_string());
                args.push(area.to_string());
            }
            true
        }
        "promote" => {
            args.push("--promote".to_string());
            args.push(require_id("promote")?);
            true
        }
        "demote" => {
            args.push("--demote".to_string());
            args.push(require_id("demote")?);
            true
        }
        "remove" => {
            args.push("--remove".to_string());
            args.push(require_id("remove")?);
            true
        }
        other => {
            return Err(ToolError::InvalidArguments(format!(
                "unknown action `{other}`; expected one of list, show, status, attention, \
                 duplicates, claims, check_claims, new, promote, demote, remove"
            )))
        }
    };

    if let Some(board) = input
        .board
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        args.push(board.to_string());
    }

    Ok((args, is_write))
}

fn truncate_output(mut text: String) -> (String, bool) {
    if text.len() <= MAX_OUTPUT_BYTES {
        return (text, false);
    }
    let mut cut = MAX_OUTPUT_BYTES;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    text.push_str("\n... (output truncated)");
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> BoardsInput {
        BoardsInput {
            action: "list".to_string(),
            lane: None,
            id: None,
            name: None,
            area: None,
            board: None,
        }
    }

    const LANES: &[&str] = &["todo", "hold", "doing", "qa", "done"];

    fn lanes() -> Vec<String> {
        LANES.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn parses_lanes_from_board_toml() {
        let content = "lanes = [\"todo\", \"hold\", \"doing\"]\nboard_dir = \"boards\"\n";
        assert_eq!(parse_lanes(content), vec!["todo", "hold", "doing"]);
    }

    #[test]
    fn read_actions_never_use_write_flags() {
        let write_flags = ["--promote", "--demote", "--new", "--edit", "--remove"];
        let cases = [
            ("list", None),
            ("show", Some("FEAT-082")),
            ("status", Some("FEAT-082")),
            ("attention", None),
            ("duplicates", None),
            ("claims", None),
            ("check_claims", Some("FEAT-082")),
        ];
        for (action, id) in cases {
            let input = BoardsInput {
                action: action.to_string(),
                id: id.map(str::to_string),
                ..sample()
            };
            let (args, is_write) = build_command(&input, &lanes()).unwrap();
            assert!(!is_write, "{action} must be read-only");
            for flag in write_flags {
                assert!(
                    !args.iter().any(|a| a == flag),
                    "{action} must not emit write flag {flag}"
                );
            }
        }
    }

    #[test]
    fn list_defaults_to_all_lanes() {
        let (args, is_write) = build_command(&sample(), &lanes()).unwrap();
        assert!(!is_write);
        assert_eq!(args, vec!["--list-columns", "todo,hold,doing,qa,done"]);
    }

    #[test]
    fn list_rejects_unknown_lane() {
        let input = BoardsInput {
            lane: Some("completed".to_string()),
            ..sample()
        };
        let err = build_command(&input, &lanes()).unwrap_err();
        match err {
            ToolError::InvalidArguments(msg) => assert!(msg.contains("unknown lane")),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn writes_require_explicit_target() {
        for action in ["promote", "demote", "remove"] {
            let input = BoardsInput {
                action: action.to_string(),
                ..sample()
            };
            assert!(
                build_command(&input, &lanes()).is_err(),
                "{action} needs id"
            );
        }
        let input = BoardsInput {
            action: "new".to_string(),
            ..sample()
        };
        assert!(build_command(&input, &lanes()).is_err(), "new needs name");
    }

    #[test]
    fn write_actions_are_flagged() {
        let cases = [
            ("promote", Some("FEAT-082"), None),
            ("demote", Some("FEAT-082"), None),
            ("remove", Some("FEAT-082"), None),
            ("new", None, Some("A new card")),
        ];
        for (action, id, name) in cases {
            let input = BoardsInput {
                action: action.to_string(),
                id: id.map(str::to_string),
                name: name.map(str::to_string),
                ..sample()
            };
            let (_, is_write) = build_command(&input, &lanes()).unwrap();
            assert!(is_write, "{action} must be marked as a write");
        }
    }

    #[test]
    fn unknown_action_is_rejected() {
        let input = BoardsInput {
            action: "frobnicate".to_string(),
            ..sample()
        };
        assert!(build_command(&input, &lanes()).is_err());
    }
}
