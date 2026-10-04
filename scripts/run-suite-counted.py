#!/usr/bin/env python3
"""Run a `cargo test` command and fail on counts, not just exit code (HC01).

`cargo test` exits 0 when every test passed — but it also exits 0 when the
required suites silently SKIPPED (SKIP_DOCKER_TESTS presence, a missing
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
import re
import subprocess
import sys
import time

RESULT_LINE = re.compile(
    r"test result:\s*(?P<status>ok|FAILED)\.\s*"
    r"(?P<passed>\d+) passed;\s*"
    r"(?P<failed>\d+) failed;\s*"
    r"(?P<ignored>\d+) ignored;"
)


def main() -> int:
    min_executed = 1
    max_ignored = 0
    timeout = 3600.0
    argv = sys.argv[1:]
    child = None
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--":
            child = argv[i + 1 :]
            break
        if arg == "--min-executed":
            min_executed = int(argv[i + 1]); i += 2; continue
        if arg == "--max-ignored":
            max_ignored = int(argv[i + 1]); i += 2; continue
        if arg == "--timeout-seconds":
            timeout = float(argv[i + 1]); i += 2; continue
        print(f"run-suite-counted: unknown flag {arg!r}", file=sys.stderr)
        return 2
    if not child:
        print("run-suite-counted: missing `-- <command...>`", file=sys.stderr)
        return 2

    proc = subprocess.Popen(
        child,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )

    passed = failed = ignored = 0
    suites = 0
    start = time.monotonic()
    timed_out = False
    assert proc.stdout is not None
    for line in proc.stdout:
        sys.stdout.write(line)
        sys.stdout.flush()
        m = RESULT_LINE.search(line)
        if m:
            suites += 1
            passed += int(m.group("passed"))
            failed += int(m.group("failed"))
            ignored += int(m.group("ignored"))
        if time.monotonic() - start > timeout:
            timed_out = True
            proc.kill()
            break
    rc = proc.wait()

    executed = passed + failed
    print(
        f"run-suite-counted: suites={suites} executed={executed} "
        f"(passed={passed} failed={failed}) ignored={ignored} "
        f"rc={rc} elapsed={time.monotonic() - start:.0f}s"
    )

    if timed_out:
        print(f"FINANCE-GATE-BLOCKED suite timed out after {timeout:.0f}s")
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
