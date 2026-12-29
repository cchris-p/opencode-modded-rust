use std::env;
use std::path::PathBuf;
use std::process::Command;

fn git_output(args: &[&str]) -> Option<String> {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").ok()?;
    let output = Command::new("git")
        .args(args)
        .current_dir(&manifest_dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn env_nonempty(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn short_commit(commit: &str) -> String {
    if commit == "unknown" {
        return commit.to_string();
    }
    commit.chars().take(7).collect()
}

fn detect_channel() -> String {
    if let Some(channel) = env_nonempty("ORT_BUILD_CHANNEL") {
        return channel;
    }
    if git_output(&["describe", "--tags", "--exact-match", "--match", "v*"]).is_some() {
        return "stable".to_string();
    }
    match git_output(&["rev-parse", "--abbrev-ref", "HEAD"]).as_deref() {
        Some("development") => "development".to_string(),
        Some(_) => "checkout".to_string(),
        None => "unknown".to_string(),
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=ORT_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=ORT_BUILD_CHANNEL");

    if let Some(git_dir) = git_output(&["rev-parse", "--absolute-git-dir"]) {
        let git_dir = PathBuf::from(git_dir);
        println!("cargo:rerun-if-changed={}", git_dir.join("HEAD").display());
        println!(
            "cargo:rerun-if-changed={}",
            git_dir.join("packed-refs").display()
        );
        if let Some(branch) = git_output(&["symbolic-ref", "--short", "HEAD"]) {
            println!(
                "cargo:rerun-if-changed={}",
                git_dir.join("refs/heads").join(branch).display()
            );
        }
    }

    let commit = env_nonempty("ORT_BUILD_COMMIT")
        .or_else(|| git_output(&["rev-parse", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_string());
    let short = short_commit(&commit);
    let channel = detect_channel();

    println!("cargo:rustc-env=ORT_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=ORT_BUILD_COMMIT_SHORT={short}");
    println!("cargo:rustc-env=ORT_BUILD_CHANNEL={channel}");
}
