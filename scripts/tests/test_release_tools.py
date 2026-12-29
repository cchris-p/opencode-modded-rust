import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("release_tools", SCRIPTS / "release_tools.py")
release_tools = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(release_tools)


def write_workspace(repo: Path, version: str) -> None:
    (repo / "crates/a").mkdir(parents=True, exist_ok=True)
    (repo / "crates/b").mkdir(parents=True, exist_ok=True)
    (repo / "Cargo.toml").write_text(
        f"""[workspace]
resolver = "2"
members = ["crates/a", "crates/b"]

[workspace.package]
version = "{version}"
edition = "2021"
""",
        encoding="utf-8",
    )
    (repo / "crates/a/Cargo.toml").write_text(
        f'[package]\nname = "crate-a"\nversion = "{version}"\n', encoding="utf-8"
    )
    (repo / "crates/b/Cargo.toml").write_text(
        f'[package]\nname = "crate-b"\nversion = "{version}"\n', encoding="utf-8"
    )
    (repo / "Cargo.lock").write_text(
        f"""version = 3

[[package]]
name = "crate-a"
version = "{version}"

[[package]]
name = "crate-b"
version = "{version}"

[[package]]
name = "external"
version = "{version}"
""",
        encoding="utf-8",
    )


def git(repo: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", *args], cwd=repo, text=True, capture_output=True, check=True
    )
    return result.stdout.strip()


def init_git_repo(repo: Path, version: str) -> None:
    write_workspace(repo, version)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "test@example.com")
    git(repo, "config", "user.name", "Test")
    git(repo, "add", ".")
    git(repo, "commit", "-q", "-m", f"release {version}")


class BumpDevTests(unittest.TestCase):
    def test_bump_dev_updates_workspace_and_lock_only(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            write_workspace(repo, "0.1.32")
            release_tools.bump_dev(repo, None, False)
            self.assertEqual(release_tools.read_workspace_version(repo), "0.1.33")
            lock = (repo / "Cargo.lock").read_text()
            self.assertIn('name = "crate-a"\nversion = "0.1.33"', lock)
            self.assertIn('name = "crate-b"\nversion = "0.1.33"', lock)
            self.assertIn('name = "external"\nversion = "0.1.32"', lock)

    def test_bump_dev_is_idempotent_after_release(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            write_workspace(repo, "0.1.33")
            release_tools.bump_dev(repo, "0.1.33", False)
            self.assertEqual(release_tools.read_workspace_version(repo), "0.1.34")
            release_tools.bump_dev(repo, "0.1.33", False)
            self.assertEqual(
                release_tools.read_workspace_version(repo), "0.1.34"
            )


class PreflightTests(unittest.TestCase):
    def _release_repo(self, repo: Path, version: str = "0.1.33") -> None:
        init_git_repo(repo, "0.1.32")
        git(repo, "tag", "v0.1.32")
        git(repo, "checkout", "-q", "-b", "development")
        write_workspace(repo, version)
        git(repo, "add", ".")
        git(repo, "commit", "-q", "--allow-empty", "-m", f"release {version}")

    def _body(self, repo: Path, text: str | None = None) -> Path:
        path = repo / "pr-body.md"
        path.write_text(
            text
            if text is not None
            else "## Summary\nRelease\n\n## Verification\nTests pass\n\n## Risks And Deploy Notes\nNone\n",
            encoding="utf-8",
        )
        return path

    def test_preflight_passes_for_bumped_release_with_valid_body(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            self._release_repo(repo)
            body = self._body(repo)
            self.assertEqual(release_tools.preflight(repo, "main", body), 0)

    def test_preflight_rejects_unbumped_version(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            self._release_repo(repo, version="0.1.32")
            body = self._body(repo)
            with self.assertRaisesRegex(ReleaseToolErrorStr, "not ahead of latest release"):
                release_tools.preflight(repo, "main", body)

    def test_preflight_rejects_existing_release_tag(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            self._release_repo(repo)
            git(repo, "tag", "v0.1.33")
            body = self._body(repo)
            with self.assertRaisesRegex(ReleaseToolErrorStr, "already exists"):
                release_tools.preflight(repo, "main", body)

    def test_preflight_rejects_incomplete_pr_body(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            self._release_repo(repo)
            body = self._body(repo, "## Summary\nOnly a summary\n")
            with self.assertRaisesRegex(ReleaseToolErrorStr, "missing required sections"):
                release_tools.preflight(repo, "main", body)


ReleaseToolErrorStr = release_tools.ReleaseToolError


if __name__ == "__main__":
    unittest.main()
