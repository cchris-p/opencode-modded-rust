#!/usr/bin/env python3
"""Release/version provenance helpers (INFRA-020).

Subcommands:
  preflight  Validate a development -> main release PR before merge.
  bump-dev   Advance the workspace patch version after a release.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path


class ReleaseToolError(Exception):
    pass


def parse_version(raw: str) -> tuple[int, int, int]:
    value = raw.strip()
    if value.startswith(("v", "V")):
        value = value[1:]
    match = re.match(r"^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$", value)
    if not match:
        raise ReleaseToolError(f"invalid semantic version: {raw!r}")
    return tuple(int(part) for part in match.groups())  # type: ignore[return-value]


def bump_patch(raw: str) -> str:
    major, minor, patch = parse_version(raw)
    return f"{major}.{minor}.{patch + 1}"


def read_workspace_version(repo: Path) -> str:
    cargo = (repo / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(
        r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
        cargo,
        flags=re.MULTILINE | re.DOTALL,
    )
    if not match:
        raise ReleaseToolError("Cargo.toml has no [workspace.package] version")
    return match.group(1)


def write_workspace_version(repo: Path, new_version: str) -> None:
    path = repo / "Cargo.toml"
    text = path.read_text(encoding="utf-8")
    pattern = re.compile(
        r"(^\[workspace\.package\][^\[]*?^version\s*=\s*\")([^\"]+)(\")",
        flags=re.MULTILINE | re.DOTALL,
    )
    updated, count = pattern.subn(rf"\g<1>{new_version}\g<3>", text, count=1)
    if count != 1:
        raise ReleaseToolError("could not locate [workspace.package] version in Cargo.toml")
    path.write_text(updated, encoding="utf-8")


def workspace_member_names(repo: Path) -> set[str]:
    root = (repo / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r"^members\s*=\s*\[(.*?)\]", root, flags=re.MULTILINE | re.DOTALL)
    if not match:
        return set()
    members = re.findall(r"\"([^\"]+)\"", match.group(1))
    names: set[str] = set()
    for member in members:
        manifest = repo / member / "Cargo.toml"
        if not manifest.is_file():
            continue
        text = manifest.read_text(encoding="utf-8")
        name = re.search(r"^name\s*=\s*\"([^\"]+)\"", text, flags=re.MULTILINE)
        if name:
            names.add(name.group(1))
    return names


def update_lockfile_versions(repo: Path, old_version: str, new_version: str) -> bool:
    lock = repo / "Cargo.lock"
    if not lock.is_file():
        return False
    names = workspace_member_names(repo)
    lines = lock.read_text(encoding="utf-8").splitlines(keepends=True)
    changed = False
    in_workspace_package = False
    for index, line in enumerate(lines):
        if line.strip() == "[[package]]":
            in_workspace_package = False
            continue
        name_match = re.match(r'^name = "([^"]+)"\s*$', line)
        if name_match:
            in_workspace_package = name_match.group(1) in names
            continue
        version_match = re.match(r'^(version = ")([^"]+)("\s*)$', line)
        if (
            version_match
            and in_workspace_package
            and version_match.group(2) == old_version
        ):
            lines[index] = (
                f"{version_match.group(1)}{new_version}{version_match.group(3)}"
            )
            changed = True
            in_workspace_package = False
    if changed:
        lock.write_text("".join(lines), encoding="utf-8")
    return changed


def run_git(repo: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        ["git", *args],
        cwd=repo,
        text=True,
        capture_output=True,
    )
    if check and result.returncode != 0:
        raise ReleaseToolError(
            f"git {' '.join(args)} failed: {(result.stderr or result.stdout).strip()}"
        )
    return result


def latest_release_tag(repo: Path, base_ref: str) -> str | None:
    result = run_git(
        repo,
        "tag",
        "--merged",
        base_ref,
        "--list",
        "v*",
        check=False,
    )
    if result.returncode != 0:
        raise ReleaseToolError(f"cannot list tags reachable from {base_ref}")
    versions: list[tuple[tuple[int, int, int], str]] = []
    for tag in result.stdout.splitlines():
        tag = tag.strip()
        if not tag:
            continue
        try:
            versions.append((parse_version(tag), tag))
        except ReleaseToolError:
            continue
    if not versions:
        return None
    versions.sort(key=lambda item: item[0])
    return versions[-1][1]


def validate_pr_body(pr_body_file: Path) -> None:
    if not pr_body_file.is_file():
        raise ReleaseToolError(f"PR body file not found: {pr_body_file}")
    body = pr_body_file.read_text(encoding="utf-8")
    if not body.strip():
        raise ReleaseToolError("release PR body is empty")
    lowered = body.lower()
    required = [
        ("## summary", "summary"),
        ("## verification", "verification"),
        ("## risks", "risks / deploy notes"),
    ]
    missing = [label for marker, label in required if marker not in lowered]
    if missing:
        raise ReleaseToolError(
            "release PR body is missing required sections: " + ", ".join(missing)
        )


def preflight(repo: Path, base_ref: str, pr_body_file: Path | None) -> int:
    if not (repo / ".git").exists():
        raise ReleaseToolError(f"not a git repository: {repo}")
    version = read_workspace_version(repo)
    version_tuple = parse_version(version)
    run_git(repo, "rev-parse", "--verify", f"{base_ref}^{{commit}}")
    head = run_git(repo, "rev-parse", "HEAD").stdout.strip()
    base = run_git(repo, "rev-parse", base_ref).stdout.strip()
    if head == base:
        raise ReleaseToolError(f"release range is empty: {base_ref}..HEAD")
    range_count = int(run_git(repo, "rev-list", "--count", f"{base_ref}..HEAD").stdout.strip())
    if range_count == 0:
        raise ReleaseToolError(f"release range is empty: {base_ref}..HEAD")

    latest_tag = latest_release_tag(repo, base_ref)
    if latest_tag is not None:
        latest_tuple = parse_version(latest_tag)
        if version_tuple <= latest_tuple:
            raise ReleaseToolError(
                f"version {version} is not ahead of latest release {latest_tag}; "
                "bump [workspace.package] version before the release PR"
            )

    target_tag = f"v{version}"
    tag_exists = run_git(
        repo, "rev-parse", "-q", "--verify", f"refs/tags/{target_tag}", check=False
    )
    if tag_exists.returncode == 0:
        raise ReleaseToolError(
            f"release tag {target_tag} already exists; bump the version before the release PR"
        )

    if pr_body_file is not None:
        validate_pr_body(pr_body_file)

    summary = run_git(repo, "log", "--oneline", "--no-decorate", f"{base_ref}..HEAD").stdout
    lines = [line for line in summary.splitlines() if line.strip()]
    print(f"release preflight ok: v{version} (latest release: {latest_tag or 'none'})")
    print(f"included commits: {range_count}")
    for line in lines[:20]:
        print(f"  {line}")
    if len(lines) > 20:
        print(f"  ... and {len(lines) - 20} more")
    return 0


def bump_dev(repo: Path, after_release: str | None, dry_run: bool) -> int:
    current = read_workspace_version(repo)
    if after_release is not None:
        released = after_release.strip()
        if parse_version(current) > parse_version(released):
            print(f"development version already ahead: {current} (released {released})")
            return 0
        target = bump_patch(released)
    else:
        target = bump_patch(current)
    if dry_run:
        print(f"would bump development version {current} -> {target}")
        return 0
    if target == current:
        print(f"development version already {current}")
        return 0
    write_workspace_version(repo, target)
    update_lockfile_versions(repo, current, target)
    print(f"bumped development version {current} -> {target}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    sub = parser.add_subparsers(dest="command", required=True)

    pre = sub.add_parser("preflight", help="validate a release PR before merge")
    pre.add_argument("--base-ref", default="origin/main")
    pre.add_argument("--pr-body-file", type=Path)

    bump = sub.add_parser("bump-dev", help="advance development to the next patch version")
    bump.add_argument(
        "--after-release",
        help="released version; no-op if development is already ahead of it",
    )
    bump.add_argument("--dry-run", action="store_true")

    args = parser.parse_args(argv)
    repo = args.repo.resolve()
    try:
        if args.command == "preflight":
            return preflight(repo, args.base_ref, args.pr_body_file)
        if args.command == "bump-dev":
            return bump_dev(repo, args.after_release, args.dry_run)
    except ReleaseToolError as error:
        print(f"release_tools: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
