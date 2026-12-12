use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::{PermissionRequest, Tool, ToolContext, ToolError, ToolResult};
use opencode_config::load_config;

pub struct SkillTool;

const SKILL_TOOL_DESCRIPTION: &str = "Load a specialized skill when the task at hand matches one of the skills listed in the system prompt.\n\nUse this tool to inject the skill's instructions and resources into current conversation. The output may contain detailed workflow guidance as well as references to scripts, files, etc in the same directory as the skill.\n\nThe skill name must match one of the skills listed in your system prompt.";

/// Emitted inside `<skill_content>` so a loaded skill is treated as a workflow to
/// execute with tools, not as an answer to summarize. Without this, models with
/// weak instruction-following (for example the fallback prompt path) reply with a
/// fabricated answer and never run the workflow (`BUG-065`).
const SKILL_EXECUTION_DIRECTIVE: &str = "IMPORTANT: This skill defines a workflow, not an answer. Execute its steps with the available tools now. Do not answer from memory and do not summarize this text back to the user; a skill whose workflow was not executed with tools is not complete.";

#[derive(Debug, Serialize, Deserialize)]
struct SkillInput {
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "skill_name")]
    #[serde(default)]
    skill_name: Option<String>,
    #[serde(default)]
    arguments: Option<serde_json::Value>,
    #[serde(default)]
    prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AvailableSkill {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SkillMetadata {
    pub name: String,
    pub description: Option<String>,
    pub location: PathBuf,
}

#[derive(Debug, Clone)]
struct SkillInfo {
    name: String,
    description: Option<String>,
    content: String,
    location: PathBuf,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).or_else(|| {
        #[cfg(windows)]
        {
            std::env::var_os("USERPROFILE").map(PathBuf::from)
        }
        #[cfg(not(windows))]
        {
            None
        }
    })
}

fn normalize_existing_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn detect_worktree_root(start: &Path) -> PathBuf {
    let mut current = normalize_existing_path(start);
    loop {
        if current.join(".git").exists() {
            return current;
        }
        let Some(parent) = current.parent() else {
            return current;
        };
        if parent == current {
            return current;
        }
        current = parent.to_path_buf();
    }
}

fn walk_up_directories(start: &Path, stop: &Path) -> Vec<PathBuf> {
    let mut current = normalize_existing_path(start);
    let stop = normalize_existing_path(stop);
    let mut result = Vec::new();

    loop {
        result.push(current.clone());
        if current == stop {
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        if parent == current {
            break;
        }
        current = parent.to_path_buf();
    }

    result
}

fn resolve_skill_path(base: &Path, raw: &str) -> PathBuf {
    if let Some(stripped) = raw.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(stripped);
        }
    }

    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn collect_project_skill_roots(base: &Path) -> Vec<PathBuf> {
    let worktree = detect_worktree_root(base);
    let mut roots = Vec::new();

    for dir in walk_up_directories(base, &worktree).into_iter().rev() {
        roots.push(dir.join(".agents/skills"));
        roots.push(dir.join(".claude/skills"));
        roots.push(dir.join(".opencode/skill"));
        roots.push(dir.join(".opencode/skills"));
    }

    roots
}

fn collect_skill_roots(base: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = home_dir() {
        roots.push(home.join(".agents/skills"));
        roots.push(home.join(".claude/skills"));
        roots.push(home.join(".config/opencode/skill"));
        roots.push(home.join(".config/opencode/skills"));
    }

    // Platform config directory (e.g. ~/Library/Application Support/opencode/skills on macOS)
    if let Some(config_dir) = dirs::config_dir() {
        roots.push(config_dir.join("opencode/skill"));
        roots.push(config_dir.join("opencode/skills"));
    }

    // Home .opencode directory
    if let Some(home) = home_dir() {
        roots.push(home.join(".opencode/skill"));
        roots.push(home.join(".opencode/skills"));
    }

    roots.extend(collect_project_skill_roots(base));

    if let Ok(config) = load_config(base) {
        if let Some(skills) = config.skills {
            for raw in skills.paths {
                roots.push(resolve_skill_path(base, &raw));
            }
        }
    }

    let mut deduped = Vec::new();
    for root in roots {
        if !deduped.contains(&root) {
            deduped.push(root);
        }
    }
    deduped
}

fn resolve_skill_name(input: SkillInput) -> Result<ResolvedSkillInput, ToolError> {
    let skill_name = input
        .skill_name
        .or(input.name)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            ToolError::InvalidArguments(
                "Missing required field: provide either 'skill_name' or 'name'".to_string(),
            )
        })?;

    Ok(ResolvedSkillInput {
        skill_name,
        arguments: input.arguments,
        prompt: input.prompt,
    })
}

struct ResolvedSkillInput {
    skill_name: String,
    arguments: Option<serde_json::Value>,
    prompt: Option<String>,
}

/// Shared list-and-example text for the empty/missing-name case.
fn available_skills_list(skills: &[SkillInfo]) -> (String, String) {
    let mut names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
    names.sort_unstable();

    let available = if names.is_empty() {
        "(none discovered in this workspace)".to_string()
    } else {
        names.join(", ")
    };
    let example = names.first().copied().unwrap_or("<skill>").to_string();
    (available, example)
}

/// Actionable response for an empty or missing skill name.
///
/// A bare `skill {}` call must not dead-end on a static error: the model needs
/// the discovered skill names and the exact call shape so it can self-correct
/// (BUG-095). The discovery list is the same source used for the error on an
/// unknown name.
fn available_skills_response(skills: &[SkillInfo]) -> ToolResult {
    let (available, example) = available_skills_list(skills);
    let output = format!(
        "No skill name was provided.\n\nAvailable skills: {available}\n\nCall the skill tool with a name, for example:\n{{\"name\":\"{example}\"}}\n"
    );

    ToolResult {
        title: "Available skills".to_string(),
        output,
        metadata: HashMap::new(),
        truncated: false,
    }
}

/// Actionable error used when the repair shim is inactive for a non-Qwen model.
fn available_skills_error(skills: &[SkillInfo]) -> ToolError {
    let (available, example) = available_skills_list(skills);
    ToolError::InvalidArguments(format!(
        "Missing required field: provide a skill `name`. Available skills: {available}. Call the skill tool for example: {{\"name\":\"{example}\"}}"
    ))
}

fn parse_frontmatter_value(frontmatter: &str, key: &str) -> Option<String> {
    for line in frontmatter.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(value) = trimmed.strip_prefix(&format!("{key}:")) {
            let value = value.trim();
            if value.len() >= 2 {
                if (value.starts_with('"') && value.ends_with('"'))
                    || (value.starts_with('\'') && value.ends_with('\''))
                {
                    return Some(value[1..value.len() - 1].to_string());
                }
            }
            return Some(value.to_string());
        }
    }
    None
}

fn parse_skill_file(path: &Path) -> Option<SkillInfo> {
    let raw = fs::read_to_string(path).ok()?;
    let normalized = raw.replace("\r\n", "\n");
    let mut lines = normalized.lines();

    if lines.next()?.trim() != "---" {
        return None;
    }

    let mut frontmatter_lines = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        frontmatter_lines.push(line);
    }
    if !closed {
        return None;
    }

    let frontmatter = frontmatter_lines.join("\n");
    let content = lines.collect::<Vec<_>>().join("\n");
    let name = parse_frontmatter_value(&frontmatter, "name")?;
    let description = parse_frontmatter_value(&frontmatter, "description");

    Some(SkillInfo {
        name,
        description,
        content: content.trim().to_string(),
        location: path.to_path_buf(),
    })
}

fn scan_skill_root(root: &Path) -> Vec<SkillInfo> {
    if !root.exists() || !root.is_dir() {
        return Vec::new();
    }

    let mut skill_files: Vec<PathBuf> = WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.path().to_path_buf())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| name == "SKILL.md")
                .unwrap_or(false)
        })
        .collect();
    skill_files.sort();

    skill_files
        .into_iter()
        .filter_map(|path| parse_skill_file(&path))
        .collect()
}

fn discover_skills(base: &Path) -> Vec<SkillInfo> {
    let mut by_name: HashMap<String, SkillInfo> = HashMap::new();
    for root in collect_skill_roots(base) {
        for skill in scan_skill_root(&root) {
            by_name.insert(skill.name.clone(), skill);
        }
    }

    let mut skills: Vec<SkillInfo> = by_name.into_values().collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

fn sample_skill_files(skill: &SkillInfo, limit: usize) -> Vec<PathBuf> {
    let Some(base_dir) = skill.location.parent() else {
        return Vec::new();
    };

    let mut files: Vec<PathBuf> = WalkDir::new(base_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.path().to_path_buf())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| name != "SKILL.md")
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    files.truncate(limit);
    files
}

#[async_trait]
impl Tool for SkillTool {
    fn id(&self) -> &str {
        "skill"
    }

    fn description(&self) -> &str {
        SKILL_TOOL_DESCRIPTION
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "The name of the skill from available_skills"
                },
                "skill_name": {
                    "type": "string",
                    "description": "Alias of 'name': the name of the skill from available_skills"
                },
                "arguments": {
                    "type": "object",
                    "description": "Arguments to pass to the skill"
                },
                "prompt": {
                    "type": "string",
                    "description": "Additional prompt/instructions for the skill"
                }
            },
            "required": ["name"]
        })
    }

    async fn execute(
        &self,
        args: serde_json::Value,
        ctx: ToolContext,
    ) -> Result<ToolResult, ToolError> {
        let raw_input: SkillInput =
            serde_json::from_value(args).map_err(|e| ToolError::InvalidArguments(e.to_string()))?;

        let skills = discover_skills(Path::new(&ctx.directory));

        // An empty/missing name used to produce a static error that a weak model
        // could not recover from, so it repeated the same empty call. List the
        // available skills and the expected call shape instead.
        if raw_input
            .name
            .as_deref()
            .or(raw_input.skill_name.as_deref())
            .map(|value| value.trim().is_empty())
            .unwrap_or(true)
        {
            let repair_enabled = ctx
                .extra
                .get(crate::shims::TOOL_CALL_REPAIR_CONTEXT_KEY)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            if repair_enabled {
                crate::shims::record_firing(crate::shims::Shim::ToolCallRepair);
                return Ok(available_skills_response(&skills));
            }
            return Err(available_skills_error(&skills));
        }

        let input = resolve_skill_name(raw_input)?;

        let skill = skills
            .iter()
            .find(|s| s.name == input.skill_name)
            .ok_or_else(|| {
                ToolError::InvalidArguments(format!(
                    "Unknown skill: {}. Available skills: {}",
                    input.skill_name,
                    skills
                        .iter()
                        .map(|s| &s.name)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;

        ctx.ask_permission(
            PermissionRequest::new("skill")
                .with_pattern(&skill.name)
                .with_always(&skill.name)
                .with_metadata("description", serde_json::json!(&skill.description)),
        )
        .await?;

        let mut output = format!("<skill_content name=\"{}\">\n\n", skill.name);
        output.push_str(SKILL_EXECUTION_DIRECTIVE);
        output.push_str("\n\n");
        output.push_str(&format!("# Skill: {}\n\n", skill.name));
        output.push_str(&skill.content);
        output.push_str("\n\n");
        output.push_str(&format!(
            "Base directory for this skill: {}\n",
            skill
                .location
                .parent()
                .unwrap_or(Path::new(&ctx.directory))
                .display()
        ));
        output.push_str(
            "Relative paths in this skill (e.g., scripts/, references/) are relative to this base directory.\n",
        );
        output.push_str("Note: file list is sampled.\n\n");

        let sampled_files = sample_skill_files(skill, 10);
        output.push_str("<skill_files>\n");
        for file in sampled_files {
            output.push_str(&format!("<file>{}</file>\n", file.display()));
        }
        output.push_str("</skill_files>\n");

        if let Some(ref args) = input.arguments {
            output.push_str(&format!(
                "**Arguments:**\n```json\n{}\n```\n\n",
                serde_json::to_string_pretty(args).unwrap_or_default()
            ));
        }

        if let Some(ref prompt) = input.prompt {
            output.push_str(&format!("**Additional Instructions:**\n{}\n\n", prompt));
        }

        output.push_str("\n</skill_content>");

        let mut metadata = std::collections::HashMap::new();
        metadata.insert("name".to_string(), serde_json::json!(&skill.name));
        metadata.insert(
            "dir".to_string(),
            serde_json::json!(skill
                .location
                .parent()
                .unwrap_or(Path::new(&ctx.directory))
                .to_string_lossy()
                .to_string()),
        );
        metadata.insert(
            "location".to_string(),
            serde_json::json!(skill.location.to_string_lossy().to_string()),
        );

        Ok(ToolResult {
            title: format!("Loaded skill: {}", skill.name),
            output,
            metadata,
            truncated: false,
        })
    }
}

impl Default for SkillTool {
    fn default() -> Self {
        Self
    }
}

pub fn list_available_skills() -> Vec<AvailableSkill> {
    let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    list_available_skills_for_base(&base)
}

pub fn list_available_skills_for_base(base: &Path) -> Vec<AvailableSkill> {
    discover_skills(base)
        .into_iter()
        .map(|s| AvailableSkill {
            name: s.name,
            description: s.description,
        })
        .collect()
}

/// Full discovered-skill metadata, including the source `SKILL.md` location.
///
/// This backs the runtime's available-skills system-prompt block, which needs the
/// skill location in addition to the name and description surfaced by
/// [`list_available_skills_for_base`].
pub fn list_skill_metadata() -> Vec<SkillMetadata> {
    let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    list_skill_metadata_for_base(&base)
}

pub fn list_skill_metadata_for_base(base: &Path) -> Vec<SkillMetadata> {
    discover_skills(base)
        .into_iter()
        .map(|s| SkillMetadata {
            name: s.name,
            description: s.description,
            location: s.location,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parse_skill_file_reads_frontmatter_and_body() {
        let dir = tempdir().unwrap();
        let skill_path = dir.path().join("SKILL.md");
        fs::write(
            &skill_path,
            r#"---
name: reviewer
description: "Review code changes"
---

# Reviewer

Do a thorough review.
"#,
        )
        .unwrap();

        let parsed = parse_skill_file(&skill_path).unwrap();
        assert_eq!(parsed.name, "reviewer");
        assert_eq!(parsed.description.as_deref(), Some("Review code changes"));
        assert!(parsed.content.contains("Do a thorough review."));
    }

    #[test]
    fn parse_skill_file_accepts_missing_description_like_vanilla() {
        let dir = tempdir().unwrap();
        let skill_path = dir.path().join("SKILL.md");
        fs::write(
            &skill_path,
            r#"---
name: reviewer
---

# Reviewer

Do a thorough review.
"#,
        )
        .unwrap();

        let parsed = parse_skill_file(&skill_path).unwrap();
        assert_eq!(parsed.name, "reviewer");
        assert_eq!(parsed.description, None);
    }

    #[test]
    fn discover_skills_loads_project_and_config_paths() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        let project_skill = root.join(".opencode/skills/local/SKILL.md");
        fs::create_dir_all(project_skill.parent().unwrap()).unwrap();
        fs::write(
            &project_skill,
            r#"---
name: local-skill
description: local
---
project content
"#,
        )
        .unwrap();

        let extra_root = root.join("custom-skills");
        let extra_skill = extra_root.join("remote/SKILL.md");
        fs::create_dir_all(extra_skill.parent().unwrap()).unwrap();
        fs::write(
            &extra_skill,
            r#"---
name: custom-skill
description: custom
---
custom content
"#,
        )
        .unwrap();

        fs::write(
            root.join("opencode.json"),
            r#"{
  "skills": {
    "paths": ["custom-skills"]
  }
}"#,
        )
        .unwrap();

        let discovered = discover_skills(root);
        let names: Vec<String> = discovered.into_iter().map(|s| s.name).collect();

        assert!(names.contains(&"local-skill".to_string()));
        assert!(names.contains(&"custom-skill".to_string()));
    }

    #[test]
    fn discover_skills_walks_up_to_worktree_root() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(".git"), "gitdir").unwrap();

        let root_skill = root.join(".opencode/skills/root/SKILL.md");
        fs::create_dir_all(root_skill.parent().unwrap()).unwrap();
        fs::write(
            &root_skill,
            r#"---
name: shared-skill
description: root copy
---
root content
"#,
        )
        .unwrap();

        let nested = root.join("apps/cli");
        fs::create_dir_all(&nested).unwrap();

        let discovered = discover_skills(&nested);
        let skill = discovered
            .into_iter()
            .find(|skill| skill.name == "shared-skill")
            .unwrap();

        assert_eq!(skill.description.as_deref(), Some("root copy"));
    }

    #[test]
    fn nearer_project_roots_override_ancestor_duplicates() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(".git"), "gitdir").unwrap();

        let root_skill = root.join(".opencode/skills/reviewer/SKILL.md");
        fs::create_dir_all(root_skill.parent().unwrap()).unwrap();
        fs::write(
            &root_skill,
            r#"---
name: reviewer
description: root reviewer
---
root
"#,
        )
        .unwrap();

        let nested = root.join("apps/cli");
        let nested_skill = nested.join(".opencode/skills/reviewer/SKILL.md");
        fs::create_dir_all(nested_skill.parent().unwrap()).unwrap();
        fs::write(
            &nested_skill,
            r#"---
name: reviewer
description: nested reviewer
---
nested
"#,
        )
        .unwrap();

        let discovered = discover_skills(&nested);
        let skill = discovered
            .into_iter()
            .find(|skill| skill.name == "reviewer")
            .unwrap();

        assert_eq!(skill.description.as_deref(), Some("nested reviewer"));
    }

    #[test]
    fn discover_skills_includes_descriptionless_skill_names_like_vanilla() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        let skill_path = root.join(".opencode/skill/manual/SKILL.md");
        fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        fs::write(
            &skill_path,
            r#"---
name: manual-skill
---
manual content
"#,
        )
        .unwrap();

        let discovered = discover_skills(root);
        let skill = discovered
            .into_iter()
            .find(|skill| skill.name == "manual-skill")
            .unwrap();

        assert_eq!(skill.description, None);
    }

    #[test]
    fn discover_skills_loads_flat_config_paths_like_current_vanilla() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        let extra_root = root.join("custom-skills");
        let extra_skill = extra_root.join("flat/SKILL.md");
        fs::create_dir_all(extra_skill.parent().unwrap()).unwrap();
        fs::write(
            &extra_skill,
            r#"---
name: flat-config-skill
description: flat config
---
flat content
"#,
        )
        .unwrap();

        fs::write(
            root.join("opencode.json"),
            r#"{
  "skills": ["custom-skills", "https://example.test/skills/"]
}"#,
        )
        .unwrap();

        let discovered = discover_skills(root);
        let names: Vec<String> = discovered.into_iter().map(|s| s.name).collect();

        assert!(names.contains(&"flat-config-skill".to_string()));
    }

    #[test]
    fn resolve_skill_name_accepts_reference_name_alias() {
        let resolved = resolve_skill_name(SkillInput {
            name: Some("reviewer".to_string()),
            skill_name: None,
            arguments: None,
            prompt: None,
        })
        .unwrap();

        assert_eq!(resolved.skill_name, "reviewer");
    }

    #[test]
    fn parameters_use_free_form_name_without_discovered_enum() {
        let params = SkillTool.parameters();

        let name = &params["properties"]["name"];
        assert_eq!(
            name["description"].as_str(),
            Some("The name of the skill from available_skills")
        );
        assert!(
            name.get("enum").is_none(),
            "skill name must be free-form rather than an enumerated list"
        );
        assert!(
            params["properties"]["skill_name"].get("enum").is_none(),
            "skill_name alias must also be free-form"
        );
    }

    #[test]
    fn parameters_are_a_plain_object_with_required_name() {
        let params = SkillTool.parameters();

        assert_eq!(params["type"], "object");
        assert_eq!(params["required"], serde_json::json!(["name"]));
        assert_eq!(params["properties"]["name"]["type"], "string");
        assert_eq!(params["properties"]["skill_name"]["type"], "string");
        assert_eq!(params["properties"]["arguments"]["type"], "object");
        assert_eq!(params["properties"]["prompt"]["type"], "string");
        for union in ["anyOf", "oneOf", "allOf"] {
            assert!(
                params.get(union).is_none(),
                "skill parameters must not emit a top-level `{union}` union"
            );
        }
    }

    #[tokio::test]
    async fn empty_arguments_list_available_skills_and_example_call() {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let skill_path = root.join(".opencode/skills/board-review/SKILL.md");
        fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        fs::write(
            &skill_path,
            r#"---
name: board-review
description: review a board
---
# Board review
"#,
        )
        .unwrap();

        let ctx = ToolContext::new(
            "session".to_string(),
            "message".to_string(),
            root.to_string_lossy().to_string(),
        );
        let result = SkillTool.execute(serde_json::json!({}), ctx).await.unwrap();

        assert!(
            result.output.contains("board-review"),
            "the response must list discovered skills: {}",
            result.output
        );
        assert!(
            result.output.contains("{\"name\":\""),
            "the response must show an example call: {}",
            result.output
        );
    }

    #[tokio::test]
    async fn empty_arguments_error_is_actionable_when_repair_shim_is_inactive() {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let skill_path = root.join(".opencode/skills/board-review/SKILL.md");
        fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        fs::write(
            &skill_path,
            r#"---
name: board-review
description: review a board
---
# Board review
"#,
        )
        .unwrap();

        let mut ctx = ToolContext::new(
            "session".to_string(),
            "message".to_string(),
            root.to_string_lossy().to_string(),
        );
        ctx.extra.insert(
            crate::shims::TOOL_CALL_REPAIR_CONTEXT_KEY.to_string(),
            serde_json::json!(false),
        );

        let error = SkillTool
            .execute(serde_json::json!({}), ctx)
            .await
            .expect_err("repair-disabled path must still be actionable");

        let message = error.to_string();
        assert!(message.contains("board-review"));
        assert!(message.contains("{\"name\":\""));
    }

    #[tokio::test]
    async fn skill_name_alias_still_executes() {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let skill_path = root.join(".opencode/skills/board-review/SKILL.md");
        fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        fs::write(
            &skill_path,
            r#"---
name: board-review
description: review a board
---
# Board review
"#,
        )
        .unwrap();

        let ctx = ToolContext::new(
            "session".to_string(),
            "message".to_string(),
            root.to_string_lossy().to_string(),
        );
        let result = SkillTool
            .execute(serde_json::json!({"skill_name": "board-review"}), ctx)
            .await
            .unwrap();

        assert!(result.output.contains("# Skill: board-review"));
    }

    #[test]
    fn description_points_at_skills_listed_in_system_prompt() {
        assert!(SkillTool
            .description()
            .contains("listed in the system prompt"));
    }

    #[tokio::test]
    async fn skill_output_instructs_executing_the_workflow_with_tools() {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let skill_path = root.join(".opencode/skills/board-review/SKILL.md");
        fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        fs::write(
            &skill_path,
            r#"---
name: board-review
description: review a board
---
# Board review

Read the board, then answer.
"#,
        )
        .unwrap();

        let ctx = ToolContext::new(
            "session".to_string(),
            "message".to_string(),
            root.to_string_lossy().to_string(),
        );
        let result = SkillTool
            .execute(serde_json::json!({"name": "board-review"}), ctx)
            .await
            .unwrap();

        assert!(result.output.contains(SKILL_EXECUTION_DIRECTIVE));
        let directive_at = result.output.find(SKILL_EXECUTION_DIRECTIVE).unwrap();
        let body_at = result.output.find("# Skill: board-review").unwrap();
        assert!(
            directive_at < body_at,
            "execution directive must precede the skill body"
        );
    }

    #[test]
    fn list_skill_metadata_includes_source_location() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let skill_path = root.join(".opencode/skills/located/SKILL.md");
        fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        fs::write(
            &skill_path,
            r#"---
name: located
description: has location
---
body
"#,
        )
        .unwrap();

        let metadata = list_skill_metadata_for_base(root);
        let skill = metadata
            .iter()
            .find(|skill| skill.name == "located")
            .unwrap();

        assert_eq!(skill.description.as_deref(), Some("has location"));
        assert_eq!(skill.location, fs::canonicalize(&skill_path).unwrap());
    }
}
