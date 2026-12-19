#!/usr/bin/env python3
"""Tests for scripts/public-hygiene-check.sh: the guard that keeps payments code,
secrets and internal addresses out of this public repository."""
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("public-hygiene-check.sh")


def git(repo: Path, *args: str) -> None:
    subprocess.run(
        ["git", "-c", "user.email=t@example.test", "-c", "user.name=t", *args],
        cwd=repo,
        check=True,
        capture_output=True,
    )


def run_guard(
    files: dict[str, str],
    base: str = "main",
    base_files: dict[str, str] | None = None,
    rename: tuple[str, str] | None = None,
) -> subprocess.CompletedProcess:
    with tempfile.TemporaryDirectory() as raw:
        repo = Path(raw)
        git(repo, "init", "-q", "-b", "main")
        (repo / "README.md").write_text("base\n")
        for name, text in (base_files or {}).items():
            path = repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        git(repo, "add", ".")
        git(repo, "commit", "-q", "-m", "base")
        git(repo, "switch", "-q", "-c", "feature")
        if rename:
            (repo / rename[1]).parent.mkdir(parents=True, exist_ok=True)
            git(repo, "mv", rename[0], rename[1])
        for name, text in files.items():
            path = repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        git(repo, "add", ".")
        git(repo, "commit", "-q", "-m", "change")
        return subprocess.run(
            ["bash", str(SCRIPT), base], cwd=repo, capture_output=True, text=True
        )


class PublicHygieneCheck(unittest.TestCase):
    def test_blocks_payments_path(self):
        result = run_guard({"apps/core/src/payments/checkout.rs": "fn main() {}\n"})
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("PUBLIC-REPO-BLOCKED", result.stdout)
        self.assertIn("payments/checkout.rs", result.stdout)

    def test_blocks_key_assignment(self):
        result = run_guard({"config.txt": "API_" + "KEY = " + '"abcd1234efgh5678ijkl"\n'})
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("PUBLIC-REPO-BLOCKED", result.stdout)

    def test_blocks_private_key_block(self):
        result = run_guard({"k.txt": "-----BEGIN RSA " + "PRIVATE KEY-----\nabc\n"})
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("PUBLIC-REPO-BLOCKED", result.stdout)

    def test_blocks_tracked_env_file(self):
        result = run_guard({".env": "FOO=bar\n"})
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn(".env", result.stdout)

    def test_fails_closed_when_the_base_does_not_exist(self):
        result = run_guard({"docs/note.md": "plain\n"}, base="no-such-ref")
        self.assertEqual(result.returncode, 2, result.stdout)
        self.assertIn("PUBLIC-REPO-BLOCKED", result.stdout)

    def test_blocks_json_quoted_key(self):
        result = run_guard({"c.json": '{"api_' + 'key": "abcd1234efgh5678ijkl"}\n'})
        self.assertEqual(result.returncode, 1, result.stdout)

    def test_blocks_environment_style_key_name(self):
        result = run_guard({"c.env.txt": "AZURE_STORAGE_ACCOUNT_" + "KEY=abcd1234efgh5678ijkl\n"})
        self.assertEqual(result.returncode, 1, result.stdout)

    def test_blocks_key_files_by_name(self):
        result = run_guard({"deploy/server.pem": "x\n"})
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("server.pem", result.stdout)

    def test_blocks_a_rename_into_a_payments_path(self):
        result = run_guard(
            {}, base_files={"lib/checkout.rs": "fn main() {}\n"}, rename=("lib/checkout.rs", "payments/checkout.rs")
        )
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("payments/checkout.rs", result.stdout)

    def test_allows_a_line_marked_as_a_test_fixture(self):
        result = run_guard({"t.ts": 'const t = { token: "test-token-0123456789" }; // public-hygiene: allow\n'})
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_allows_clean_diff(self):
        result = run_guard({"docs/note.md": "A plain note about workspaces.\n"})
        self.assertEqual(result.returncode, 0, result.stdout)


if __name__ == "__main__":
    unittest.main()
