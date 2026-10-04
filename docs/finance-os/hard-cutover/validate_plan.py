#!/usr/bin/env python3
"""Validate the hard-cutover task ledger; never certify financial execution.

Evidence checks validate references/shape only. Reviewers must inspect the
referenced logs and rerun acceptance on the recorded source themselves.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any

STATES = {"planned", "in_progress", "review", "merged_verified", "blocked"}
ACTIVE = {"in_progress", "review", "merged_verified"}
SHA = re.compile(r"[0-9a-f]{40}\Z")
CASE = re.compile(r"HC-T(?:0[1-9]|1[0-9]|2[0-7])\Z")


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def validate(plan: dict[str, Any], root: Path) -> list[str]:
    require(plan.get("schema_version") == 1, "unsupported schema_version")
    require(bool(SHA.fullmatch(str(plan.get("reviewed_sha", "")))), "invalid reviewed_sha")
    cap = plan.get("max_parallel_workers")
    require(type(cap) is int and 1 <= cap <= 4, "worker cap must be 1..4")
    tasks = plan.get("tasks")
    require(isinstance(tasks, dict) and bool(tasks), "tasks must be a nonempty object")
    for task_id, task in tasks.items():
        require(bool(re.fullmatch(r"HC\d{2}", task_id)), f"invalid task ID: {task_id}")
        require(isinstance(task, dict), f"{task_id}: task must be an object")
        require(task.get("state") in STATES, f"{task_id}: invalid state")
        require(task.get("kind") in {"implementation", "gate"}, f"{task_id}: invalid kind")
        deps = task.get("depends_on")
        require(isinstance(deps, list) and all(isinstance(d, str) for d in deps), f"{task_id}: invalid dependencies")
        require(len(deps) == len(set(deps)), f"{task_id}: duplicate dependency")
        require(all(d in tasks and d != task_id for d in deps), f"{task_id}: missing/self dependency")
        cases = task.get("acceptance_ids")
        require(isinstance(cases, list) and bool(cases), f"{task_id}: acceptance IDs required")
        require(all(isinstance(c, str) and CASE.fullmatch(c) for c in cases), f"{task_id}: invalid acceptance ID")
        require(len(cases) == len(set(cases)), f"{task_id}: duplicate acceptance ID")
        checks = task.get("required_checks")
        require(isinstance(checks, list) and bool(checks), f"{task_id}: stage checks required")
        require(all(isinstance(c, str) and bool(c.strip()) for c in checks), f"{task_id}: invalid stage check")
        require(len(checks) == len(set(checks)), f"{task_id}: duplicate stage check")

    visiting: set[str] = set()
    visited: set[str] = set()

    def visit(task_id: str) -> None:
        require(task_id not in visiting, f"dependency cycle at {task_id}")
        if task_id in visited:
            return
        visiting.add(task_id)
        for dep in tasks[task_id]["depends_on"]:
            visit(dep)
        visiting.remove(task_id)
        visited.add(task_id)

    for task_id in tasks:
        visit(task_id)
    require(sum(t["state"] == "in_progress" for t in tasks.values()) <= cap, "too many in-progress lanes")
    all_cases = {c for t in tasks.values() for c in t["acceptance_ids"]}
    require(all_cases == {f"HC-T{i:02d}" for i in range(1, 28)}, "plan must cover HC-T01..HC-T27")

    final = tasks.get("HC12", {})
    require(final.get("kind") == "gate" and set(final.get("required_checks", [])) == all_cases, "HC12 must gate every final acceptance case")
    for task_id, task in tasks.items():
        deps_done = all(tasks[d]["state"] == "merged_verified" for d in task["depends_on"])
        if task["state"] in ACTIVE:
            require(deps_done, f"{task_id}: prerequisites are not merged_verified")
        if task["state"] != "merged_verified":
            continue
        evidence = task.get("evidence")
        require(isinstance(evidence, dict), f"{task_id}: evidence required")
        require(bool(SHA.fullmatch(str(evidence.get("integrated_sha", "")))), f"{task_id}: full integrated SHA required")
        artifacts = evidence.get("artifacts")
        require(isinstance(artifacts, list) and bool(artifacts), f"{task_id}: evidence artifact paths required")
        for artifact in artifacts:
            require(isinstance(artifact, str) and bool(artifact), f"{task_id}: invalid artifact path")
            relative = Path(artifact)
            require(not relative.is_absolute() and ".." not in relative.parts, f"{task_id}: artifact must be repository-relative")
            target = (root / relative).resolve()
            require(target.is_relative_to(root.resolve()) and target.is_file(), f"{task_id}: artifact missing/outside checkout: {artifact}")
        results = evidence.get("results")
        require(isinstance(results, dict), f"{task_id}: per-case results required")
        for case in task["required_checks"]:
            result = results.get(case)
            require(isinstance(result, dict) and result.get("result") == "PASS", f"{task_id}/{case}: PASS evidence required")
            require(type(result.get("executed")) is int and result["executed"] > 0, f"{task_id}/{case}: positive execution count required")
            require(type(result.get("failed")) is int and result["failed"] == 0 and type(result.get("skipped")) is int and result["skipped"] == 0, f"{task_id}/{case}: failure/skip blocks completion")
            require(isinstance(result.get("command"), str) and bool(result["command"].strip()), f"{task_id}/{case}: command required")
        if task["kind"] == "gate":
            review = evidence.get("independent_review")
            require(isinstance(review, dict) and review.get("result") == "PASS", f"{task_id}: independent PASS required")
            require(isinstance(review.get("reviewer"), str) and bool(review["reviewer"].strip()), f"{task_id}: reviewer required")
            require(review.get("integrated_sha") == evidence["integrated_sha"], f"{task_id}: reviewer SHA mismatch")
    return [task_id for task_id, task in tasks.items() if task["state"] == "planned" and all(tasks[d]["state"] == "merged_verified" for d in task["depends_on"])]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plan", type=Path, default=Path(__file__).with_name("tasks.json"))
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--ready", action="store_true")
    parser.add_argument("--check-ready", metavar="TASK")
    args = parser.parse_args()
    try:
        plan = json.loads(args.plan.read_text(encoding="utf-8"))
        require(isinstance(plan, dict), "plan must be an object")
        ready = validate(plan, args.repo_root)
        if args.check_ready:
            require(args.check_ready in ready, f"{args.check_ready} is not ready to start")
        print("Planning ledger valid. This does not certify implementation or test results.")
        if args.ready:
            print("Ready: " + (", ".join(ready) or "none"))
        return 0
    except (OSError, ValueError, TypeError, KeyError, RecursionError) as error:
        print(f"Plan validation failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
