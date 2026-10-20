#!/usr/bin/env python3
"""Run a `cargo test` command and fail on counts, not just exit code (HC01).

`cargo test` exits 0 when every test passed — but it also exits 0 when the
required suites silently SKIPPED (SKIP_DOCKER_TESTS opt-out, a missing
Docker engine, a suite that compiled to zero tests). The hard-cutover gate
needs evidence: real DB proofs must have actually EXECUTED.

This wrapper:
  * streams the child output through to our stdout (CI keeps a real log),
  * parses every `test result:` summary line (one per test binary),
  * asserts total executed >= --min-executed (default 1),
  * asserts total failed == 0,
  * asserts total ignored (skipped) <= --max-ignored (default 0),
  * enforces a finite --timeout-seconds kill (default 3600s),
  * exits nonzero with a precise reason when any assertion fails.

Usage:
  python3 scripts/run-suite-counted.py --min-executed 500 --max-ignored 0 \
      -- cargo test --manifest-path tests-container/Cargo.toml --locked

Everything after `--` is the child command. Any unrecognized arg before `--`
is treated as a flag to this script, not the child.
"""
import argparse
import math
import os
import queue
import re
import signal
import subprocess
import sys
import threading
import time

RESULT_LINE = re.compile(
    r"test result:\s*(?P<status>ok|FAILED)\.\s*"
    r"(?P<passed>\d+) passed;\s*"
    r"(?P<failed>\d+) failed;\s*"
    r"(?P<ignored>\d+) ignored;"
)


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--min-executed", type=int, default=1)
    parser.add_argument("--max-ignored", type=int, default=0)
    parser.add_argument("--timeout-seconds", type=float, default=3600.0)
    argv = sys.argv[1:]
    if "--" not in argv:
        parser.error("missing `-- <command...>`")
    separator = argv.index("--")
    options = parser.parse_args(argv[:separator])
    child = argv[separator + 1 :]
    if not child:
        parser.error("missing `-- <command...>`")
    if options.min_executed < 1:
        parser.error("--min-executed must be at least 1")
    if options.max_ignored < 0:
        parser.error("--max-ignored must be nonnegative")
    if not math.isfinite(options.timeout_seconds) or options.timeout_seconds <= 0:
        parser.error("--timeout-seconds must be finite and positive")
    return options, child


def read_lines(stream, messages):
    """Keep pipe reads off the thread responsible for the deadline."""
    try:
        for line in stream:
            messages.put(line)
    except OSError as error:
        messages.put(error)
    finally:
        messages.put(None)


def kill_process_tree(proc):
    """Kill the suite and its test binaries, even if Cargo already exited."""
    if os.name == "nt":
        # Windows does not support POSIX process-group signals. taskkill /T
        # includes test binaries rather than terminating only cargo.exe.
        try:
            subprocess.run(
                ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
                timeout=5,
            )
        except (OSError, subprocess.TimeoutExpired):
            if proc.poll() is None:
                proc.kill()
    else:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    try:
        return proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        # The gate still exits finitely if the OS cannot reap a killed child.
        return -1


def main() -> int:
    options, child = arguments()
    min_executed = options.min_executed
    max_ignored = options.max_ignored
    timeout = options.timeout_seconds

    start = time.monotonic()
    deadline = start + timeout
    proc = subprocess.Popen(
        child,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
        start_new_session=os.name != "nt",
        creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if os.name == "nt" else 0,
    )

    passed = failed = ignored = 0
    suites = 0
    timed_out = False
    assert proc.stdout is not None
    messages = queue.Queue()
    reader = threading.Thread(target=read_lines, args=(proc.stdout, messages), daemon=True)
    reader.start()
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                timed_out = True
                break
            try:
                line = messages.get(timeout=remaining)
            except queue.Empty:
                timed_out = True
                break
            if line is None:
                break
            if isinstance(line, OSError):
                raise line
            sys.stdout.write(line)
            sys.stdout.flush()
            m = RESULT_LINE.search(line)
            if m:
                suites += 1
                passed += int(m.group("passed"))
                failed += int(m.group("failed"))
                ignored += int(m.group("ignored"))

        if not timed_out:
            try:
                # A child can close stdout and continue running silently.
                rc = proc.wait(timeout=max(0, deadline - time.monotonic()))
            except subprocess.TimeoutExpired:
                timed_out = True
        if timed_out:
            rc = kill_process_tree(proc)
    except BaseException:
        kill_process_tree(proc)
        raise
    finally:
        reader.join(timeout=1)
        if not reader.is_alive():
            proc.stdout.close()

    executed = passed + failed
    print(
        f"run-suite-counted: suites={suites} executed={executed} "
        f"(passed={passed} failed={failed}) ignored={ignored} "
        f"rc={rc} elapsed={time.monotonic() - start:.0f}s"
    )

    if timed_out:
        print(f"FINANCE-GATE-BLOCKED suite timed out after {timeout:g}s")
        return 3
    if suites == 0:
        print("FINANCE-GATE-BLOCKED no `test result:` lines — suite produced "
              "no test binaries (compilation failure or wrong manifest)")
        return 4
    if executed < min_executed:
        print(f"FINANCE-GATE-BLOCKED executed={executed} < required "
              f"min_executed={min_executed} — required DB proofs did not run")
        return 5
    if failed > 0 or rc != 0:
        print(f"FINANCE-GATE-FAILED failed={failed} rc={rc}")
        return 6
    if ignored > max_ignored:
        print(f"FINANCE-GATE-BLOCKED ignored={ignored} > allowed "
              f"max_ignored={max_ignored} — tests skipped on an evidence run")
        return 7
    print("FINANCE-GATE-PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
