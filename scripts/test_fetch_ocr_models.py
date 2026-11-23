#!/usr/bin/env python3
"""Exercise model fetch integrity/atomicity without relying on network availability."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("fetch-ocr-models.sh").resolve()
CORE = SCRIPT.parent.parent / "apps" / "core"
GOOD = b"pinned model fixture\x00\xff"
EXPECTED = hashlib.sha256(GOOD).hexdigest()


class ModelFetchTests(unittest.TestCase):
    def setUp(self):
        self.workspace = tempfile.TemporaryDirectory(prefix="ocr-fetch-test-")
        self.addCleanup(self.workspace.cleanup)
        self.root = Path(self.workspace.name)
        self.out = self.root / "models with spaces"
        self.out.mkdir()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.calls = self.root / "calls"
        self.fixture = self.root / "good"
        self.fixture.write_bytes(GOOD)
        curl = self.bin / "curl"
        curl.write_text("""#!/usr/bin/env bash
set -eu
out=''
while [[ $# -gt 1 ]]; do
  if [[ "$1" == '-o' ]]; then out="$2"; shift 2; else shift; fi
done
printf '%s\\n' "$1" >> "$CALLS"
case "$1" in
  https://missing/*) printf 'partial transfer' > "$out"; exit 22 ;;
  https://corrupt/*) printf 'wrong weights' > "$out" ;;
  https://valid/*) cp "$FIXTURE" "$out" ;;
  *) exit 1 ;;
esac
""")
        curl.chmod(0o755)
        self.env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", CALLS=str(self.calls), FIXTURE=str(self.fixture))

    def fetch(self, *sources):
        command = 'source "$1"; OUT="$2"; shift 2; expected="$1"; shift; SOURCES=("$@"); fetch_model fixture "$expected"'
        return subprocess.run(["bash", "-c", command, "test-fetch", str(SCRIPT), str(self.out), EXPECTED, *sources], env=self.env, text=True, capture_output=True, timeout=10)

    def assert_no_temporary_files(self):
        self.assertEqual(list(self.out.glob(".fixture.*")), [])

    def test_http_failure_and_bad_checksum_fall_back_to_exact_bytes(self):
        result = self.fetch("https://missing", "https://corrupt", "https://valid")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.out / "fixture.rten").read_bytes(), GOOD)
        self.assertEqual(len(self.calls.read_text().splitlines()), 3)
        self.assert_no_temporary_files()

    def test_all_sources_fail_closed_and_preserve_existing_destination(self):
        destination = self.out / "fixture.rten"
        destination.write_bytes(b"old invalid model")
        result = self.fetch("https://missing", "https://corrupt")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(destination.read_bytes(), b"old invalid model")
        self.assert_no_temporary_files()

    def test_verified_existing_model_does_not_use_network(self):
        (self.out / "fixture.rten").write_bytes(GOOD)
        result = self.fetch("https://missing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.calls.exists())
        self.assert_no_temporary_files()


class HostedImagePinTests(unittest.TestCase):
    """The hosted image verifies models against models/SHA256SUMS, while the
    fetch script holds the pins it downloads against. They must never drift."""

    @staticmethod
    def script_pins():
        text = SCRIPT.read_text()
        return dict(re.findall(r"^\s*fetch_model (text-[a-z]+) ([0-9a-f]{64})$", text, re.MULTILINE))

    @staticmethod
    def sums_pins():
        pins = {}
        for line in (CORE / "models" / "SHA256SUMS").read_text().splitlines():
            digest, name = re.fullmatch(r"([0-9a-f]{64})  (text-[a-z]+)\.rten", line).groups()
            pins[name] = digest
        return pins

    def test_sha256sums_pins_equal_the_fetch_script_pins(self):
        script = self.script_pins()
        self.assertEqual(set(script), {"text-detection", "text-recognition"})
        self.assertEqual(self.sums_pins(), script)

    def test_hosted_image_builds_both_binaries_with_ocr_behind_the_model_guard(self):
        dockerfile = (CORE / "Dockerfile").read_text()
        build = re.search(r"cargo build [^\n]*", dockerfile).group(0)
        self.assertIn("--bin core --bin core-worker", build)
        self.assertIn("--features ocr", build)
        self.assertIn("sha256sum -c SHA256SUMS", dockerfile)
        self.assertIn("scripts/fetch-ocr-models.sh", dockerfile)
        self.assertIn("COPY --from=ocr-models", dockerfile)


if __name__ == "__main__":
    unittest.main()
