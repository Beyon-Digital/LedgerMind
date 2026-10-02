#!/usr/bin/env python3
"""Standard-library coordination validator for the Finance OS program.

Validates the task DAG in execution-plan.json and, optionally, a progress
state file. Checks graph/evidence structure only — it does NOT replace real
tests, review, or grant production authority (handoff.md §22.4).

Usage:
    python docs/finance-os/verify_execution_plan.py
    python docs/finance-os/verify_execution_plan.py --state progress.json --ready
    python docs/finance-os/verify_execution_plan.py --state progress.json --check-ready P05
"""
import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
PLAN = HERE / "execution-plan.json"
ACCEPTED = "merged_verified"
TERMINAL_OK = {ACCEPTED}
ACTIVE = {"in_progress", "review"}


def fail(msg: str) -> None:
    print(f"FAIL: {msg}")
    sys.exit(1)


def load_plan() -> dict:
    try:
        return json.loads(PLAN.read_text())
    except Exception as e:  # noqa: BLE001
        fail(f"cannot parse {PLAN}: {e}")


def check_graph(plan: dict) -> None:
    tasks = plan["tasks"]
    lanes = set(plan["lanes"])
    states = set(plan["task_states"])
    if ACCEPTED not in states:
        fail(f"task_states missing accepted state {ACCEPTED!r}")
    for tid, t in tasks.items():
        for dep in t["depends_on"]:
            if dep not in tasks:
                fail(f"{tid}: unknown dependency {dep}")
            if dep == tid:
                fail(f"{tid}: self-dependency")
        if t["lane"] not in lanes:
            fail(f"{tid}: unknown lane {t['lane']!r}")
        if not t["allowed_paths"]:
            fail(f"{tid}: no allowed_paths")
        if not t["exclusive_resources"]:
            fail(f"{tid}: no exclusive_resources")
    # acyclicity via DFS
    color = {}
    def visit(n, stack):
        color[n] = 1
        for d in tasks[n]["depends_on"]:
            if color.get(d) == 1:
                fail(f"dependency cycle: {' -> '.join(stack + [d])}")
            if color.get(d) is None:
                visit(d, stack + [d])
        color[n] = 2
    for tid in tasks:
        if color.get(tid) is None:
            visit(tid, [tid])
    # exclusive-resource concurrency hazard: two tasks sharing a resource must
    # be ordered (one an ancestor of the other) unless they can never overlap.
    users = {}
    for tid, t in tasks.items():
        for r in t["exclusive_resources"]:
            users.setdefault(r, []).append(tid)
    def is_ancestor(a, b):  # a must complete before b can start
        seen, stack = set(), [b]
        while stack:
            cur = stack.pop()
            if cur == a:
                return True
            if cur in seen:
                continue
            seen.add(cur)
            stack.extend(tasks[cur]["depends_on"])
        return False
    for r, holders in users.items():
        for i, a in enumerate(holders):
            for b in holders[i + 1:]:
                if not (is_ancestor(a, b) or is_ancestor(b, a)):
                    fail(f"exclusive resource {r!r} shared by unordered tasks {a}, {b}")


def load_state(path: str) -> dict:
    try:
        return json.loads(Path(path).read_text())
    except Exception as e:  # noqa: BLE001
        fail(f"cannot parse state file {path}: {e}")


def check_state(plan: dict, state: dict) -> None:
    tasks = plan["tasks"]
    known_states = set(plan["task_states"])
    for tid, s in state.get("tasks", {}).items():
        if tid not in tasks:
            fail(f"state file: unknown task {tid}")
        st = s.get("state")
        if st not in known_states:
            fail(f"{tid}: invalid state {st!r}")
        if st in ACTIVE or st == ACCEPTED:
            unmet = [d for d in tasks[tid]["depends_on"]
                     if state["tasks"].get(d, {}).get("state") not in TERMINAL_OK]
            if unmet:
                fail(f"{tid}: state={st} but prerequisites not {ACCEPTED}: {unmet}")
        if st == ACCEPTED:
            ev = s.get("evidence", {})
            for field in ("integrated_sha", "commands"):
                if not ev.get(field):
                    fail(f"{tid}: {ACCEPTED} without evidence.{field}")
            if tasks[tid].get("gate") and not ev.get("gate_approval"):
                fail(f"{tid}: gate task {ACCEPTED} without evidence.gate_approval")


def ready_tasks(plan: dict, state: dict) -> list:
    out = []
    for tid, t in plan["tasks"].items():
        s = state.get("tasks", {}).get(tid, {})
        if s.get("state", "planned") != "planned":
            continue
        if all(state["tasks"].get(d, {}).get("state") in TERMINAL_OK
               for d in t["depends_on"]):
            out.append(tid)
    return sorted(out)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--state", help="progress.json to validate")
    ap.add_argument("--ready", action="store_true", help="list newly-eligible tasks")
    ap.add_argument("--check-ready", metavar="TASK", help="exit 0 iff TASK may start")
    args = ap.parse_args()

    plan = load_plan()
    check_graph(plan)
    print(f"plan OK: {len(plan['tasks'])} tasks, graph acyclic")

    if args.state:
        state = load_state(args.state)
        check_state(plan, state)
        print("state OK")
        if args.ready:
            ready = ready_tasks(plan, state)
            print("ready:", ", ".join(ready) if ready else "(none)")
        if args.check_ready:
            tid = args.check_ready
            if tid not in plan["tasks"]:
                fail(f"unknown task {tid}")
            ok = tid in ready_tasks(plan, state)
            print(f"{tid}: {'READY' if ok else 'NOT READY'}")
            sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
