#!/usr/bin/env python3
"""Exercise the actual gate process, including hung-child cleanup."""
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time
import unittest

WRAPPER = Path(__file__).with_name("run-suite-counted.py")
PASS = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"


def kill_tree(pid):
    if os.name == "nt":
        subprocess.run(
            ["taskkill", "/PID", str(pid), "/T", "/F"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5,
        )
    else:
        try:
            os.killpg(pid, signal.SIGKILL)
        except ProcessLookupError:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass


def is_running(pid):
    if os.name == "nt":
        result = subprocess.run(
            ["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"],
            capture_output=True, text=True, check=True, timeout=5,
        )
        return f'"{pid}"' in result.stdout
    # A killed orphan can briefly remain a zombie until the runner's init
    # reaps it. It cannot execute or keep the stdout pipe open.
    stat = Path(f"/proc/{pid}/stat")
    try:
        if stat.exists() and stat.read_text().rsplit(")", 1)[1].strip().startswith("Z"):
            return False
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


class CountedSuiteGateTests(unittest.TestCase):
    def run_gate(self, program, *flags, timeout="3"):
        command = [
            sys.executable, str(WRAPPER), "--timeout-seconds", timeout,
            *flags, "--", sys.executable, "-u", "-c",
            "import os\nprint(f'fixture-pid: {os.getpid()}', flush=True)\n" + program,
        ]
        started = time.monotonic()
        # A file prevents an intentionally broken gate/descendant from holding
        # the regression harness's own capture pipe open forever.
        with tempfile.TemporaryFile(mode="w+", encoding="utf-8") as output:
            process = subprocess.Popen(
                command, stdout=output, stderr=subprocess.STDOUT,
                start_new_session=os.name != "nt",
            )
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                output.seek(0)
                log = output.read()
                kill_tree(process.pid)
                for pid in re.findall(r"fixture-pid: (\d+)", log):
                    kill_tree(int(pid))
                process.wait(timeout=3)
                self.fail(f"Gate failed to enforce its own timeout:\n{log}")
            output.seek(0)
            return process.returncode, output.read(), time.monotonic() - started

    def test_pass_requires_executed_suites(self):
        rc, output, _ = self.run_gate(f"print({PASS!r})", "--min-executed", "3")
        self.assertEqual(rc, 0, output)
        self.assertIn("suites=1 executed=3", output)
        self.assertIn("FINANCE-GATE-PASS", output)

    def test_silent_child_times_out(self):
        rc, output, elapsed = self.run_gate("import time; time.sleep(30)", timeout="0.5")
        self.assertEqual(rc, 3, output)
        self.assertIn("timed out after 0.5s", output)
        self.assertLess(elapsed, 3)

    def test_closed_stdout_does_not_disable_timeout(self):
        rc, output, elapsed = self.run_gate(
            "import time; os.close(1); os.close(2); time.sleep(30)", timeout="0.5",
        )
        self.assertEqual(rc, 3, output)
        self.assertLess(elapsed, 3)

    def test_timeout_kills_descendants_even_after_parent_exits(self):
        with tempfile.TemporaryDirectory(prefix="ledgermind-gate-test-") as directory:
            pid_file = Path(directory) / "descendant.pid"
            descendant = (
                "import os, pathlib, time; "
                f"pathlib.Path({str(pid_file)!r}).write_text(str(os.getpid())); "
                "time.sleep(30)"
            )
            parent = (
                "import pathlib, subprocess, sys, time\n"
                f"subprocess.Popen([sys.executable, '-c', {descendant!r}])\n"
                f"while not pathlib.Path({str(pid_file)!r}).exists(): time.sleep(0.01)\n"
                f"print({PASS!r}, flush=True)\n"
            )
            try:
                rc, output, elapsed = self.run_gate(parent, timeout="0.75")
                self.assertEqual(rc, 3, output)
                self.assertIn(PASS, output, "Descendant must start before the timeout.")
                self.assertLess(elapsed, 3)
                pid = int(pid_file.read_text())
                for _ in range(20):
                    if not is_running(pid):
                        break
                    time.sleep(0.05)
                self.assertFalse(is_running(pid), "Timed-out suite left its descendant alive.")
            finally:
                if pid_file.exists():
                    kill_tree(int(pid_file.read_text()))

    def test_nonzero_exit_cannot_pass_using_passing_counts(self):
        rc, output, _ = self.run_gate(f"import sys; print({PASS!r}); sys.exit(19)")
        self.assertEqual(rc, 6, output)
        self.assertIn("FINANCE-GATE-FAILED failed=0 rc=19", output)
        self.assertNotIn("FINANCE-GATE-PASS", output)

    def test_ignored_tests_block_evidence_run(self):
        rc, output, _ = self.run_gate(f"print({PASS.replace('0 ignored', '1 ignored')!r})")
        self.assertEqual(rc, 7, output)
        self.assertIn("ignored=1 > allowed max_ignored=0", output)

    def test_too_few_executed_tests_block_evidence_run(self):
        rc, output, _ = self.run_gate(f"print({PASS!r})", "--min-executed", "4")
        self.assertEqual(rc, 5, output)
        self.assertIn("executed=3 < required min_executed=4", output)

    def test_no_test_summary_cannot_pass(self):
        rc, output, _ = self.run_gate("print('No tests were run')")
        self.assertEqual(rc, 4, output)

    def test_timeout_must_be_finite_and_positive(self):
        for timeout in ["0", "-1", "nan", "inf"]:
            with self.subTest(timeout=timeout):
                rc, output, _ = self.run_gate("raise AssertionError('must not spawn')", timeout=timeout)
                self.assertEqual(rc, 2, output)
                self.assertIn("finite and positive", output)
                self.assertNotIn("fixture-pid:", output)


if __name__ == "__main__":
    unittest.main()
