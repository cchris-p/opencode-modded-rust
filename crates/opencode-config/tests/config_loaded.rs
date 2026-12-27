//! Port of upstream packages/opencode/test/config/config.test.ts behaviour.
//! Tests config loading: JSON/JSONC, merge precedence, env substitution.

use opencode_config::ConfigLoader;
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

fn write_config(dir: &PathBuf, content: &str, name: &str) {
    let path = dir.join(name);
    fs::write(path, content).unwrap();
}

#[test]
fn loads_json_config_file() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().to_path_buf();
    write_config(
        &dir,
        r#"{"$schema":"https://opencode.ai/config.json","model":"test/model","username":"testuser"}"#,
        "opencode.json",
    );

    let mut loader = ConfigLoader::new();
    let config = loader.load_all(&dir).unwrap();

    assert_eq!(config.model.as_deref(), Some("test/model"));
    assert_eq!(config.username.as_deref(), Some("testuser"));
}

#[test]
fn loads_jsonc_config_file() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().to_path_buf();
    write_config(
        &dir,
        r#"{
        // This is a comment
        "$schema": "https://opencode.ai/config.json",
        "model": "test/model",
        "username": "testuser"
    }"#,
        "opencode.jsonc",
    );

    let mut loader = ConfigLoader::new();
    loader.load_from_file(dir.join("opencode.jsonc")).unwrap();
    let config = loader.load_all(&dir).unwrap();

    assert_eq!(config.model.as_deref(), Some("test/model"));
    assert_eq!(config.username.as_deref(), Some("testuser"));
}

#[test]
fn merges_multiple_config_files_with_correct_precedence() {
    // Later-loaded keys override earlier ones, with one intentional deviation:
    // when a tracked `opencode.jsonc` and a sibling `opencode.json` both exist,
    // the `.json` is this product's machine-local runtime overlay (FEAT-015) and
    // its `model` must not control the chat model (centralized-default policy,
    // BUG-081). Everything else in the `.json` still wins normally.
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().to_path_buf();
    write_config(
        &dir,
        r#"{"$schema":"https://opencode.ai/config.json","model":"base","username":"base"}"#,
        "opencode.jsonc",
    );
    write_config(
        &dir,
        r#"{"$schema":"https://opencode.ai/config.json","model":"override","username":"override"}"#,
        "opencode.json",
    );

    let mut loader = ConfigLoader::new();
    let config = loader.load_all(&dir).unwrap();

    // The runtime overlay's model is ignored; the tracked jsonc model stays.
    assert_eq!(config.model.as_deref(), Some("base"));
    // Non-model keys from the runtime overlay still merge with normal precedence.
    assert_eq!(config.username.as_deref(), Some("override"));
}

#[test]
fn load_from_str_parses_and_merges() {
    let mut loader = ConfigLoader::new();
    loader
        .load_from_str(r#"{"model":"anthropic/claude-sonnet-4-20250514"}"#)
        .unwrap();
    let config = loader.get_config();
    assert_eq!(
        config.model.as_deref(),
        Some("anthropic/claude-sonnet-4-20250514")
    );
}

#[test]
fn flat_skills_config_splits_local_paths_and_urls_like_vanilla() {
    let mut loader = ConfigLoader::new();
    loader
        .load_from_str(
            r#"{"skills":["./skills","~/shared-skills","https://example.test/skills/"]}"#,
        )
        .unwrap();

    let config = loader.get_config();
    let skills = config.skills.expect("skills config should parse");

    assert_eq!(skills.paths, vec!["./skills", "~/shared-skills"]);
    assert_eq!(skills.urls, vec!["https://example.test/skills/"]);
}

#[test]
fn disabled_providers_accumulate_across_config_sources() {
    // Simulates the global (fleet) config followed by a project config: a
    // fleet-wide exclusion must survive a project that excludes a different
    // provider (FEAT-109).
    let mut loader = ConfigLoader::new();
    loader
        .load_from_str(r#"{"disabled_providers":["deepseek","novita-ai"]}"#)
        .unwrap();
    loader
        .load_from_str(r#"{"disabled_providers":["anthropic"]}"#)
        .unwrap();

    let config = loader.get_config();
    assert_eq!(
        config.disabled_providers,
        vec![
            "deepseek".to_string(),
            "novita-ai".to_string(),
            "anthropic".to_string()
        ]
    );
}
