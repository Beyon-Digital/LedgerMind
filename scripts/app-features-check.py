#!/usr/bin/env python3
"""Check docs/finance-os/app-features.md against the code.

Fails (exit 1) when the feature map names something that no longer exists:

  * a command op (`POST `op``, `none: `op` DECISION`, or a row of Appendix A)
    that is not mounted (apps/core/src/api/v2/ops.rs `OPS` plus the commands
    mounted outside it, found as `finance/commands/<op>` route strings);
  * a read (`GET `reads/<domain>/<name>``, or a row of Appendix B) that has no
    route under apps/core/src/api/v2;
  * an Appendix A decision that disagrees with
    apps/core/src/finance/copilot/reach/catalog.txt;
  * an `app_read` name whose read does not exist.

Warnings (exit 0, or exit 1 with --strict): a mounted op or read the document
does not list, and an Appendix B marker that disagrees with the app_read registry
(dagger = not generated, double dagger = on the denylist, no marker = callable).

Usage:
    python3 scripts/app-features-check.py [--strict]

Stdlib only.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DOC = REPO / "docs/finance-os/app-features.md"
CORE = REPO / "apps/core/src"
V2 = CORE / "api/v2"
OPS_RS = V2 / "ops.rs"
CATALOG = CORE / "finance/copilot/reach/catalog.txt"
REGISTRY = CORE / "copilot/read_registry_generated.rs"
REGISTRY_GLUE = CORE / "copilot/read_registry.rs"
REGISTRY_EXTRA = CORE / "copilot/read_registry_extra.rs"

OP_RE = r"[a-z_]+(?:\.[a-z_]+)+"
DECISIONS = ("ALWAYS", "PLANNED", "EXCLUDE", "OFFER", "FLOOR", "NOT_FOR_MODEL", "GATE_NATIVE")


def mounted_ops() -> set[str]:
    text = OPS_RS.read_text()
    body = text.split("pub static OPS", 1)[1].split("];", 1)[0]
    ops = set(re.findall(r'"(' + OP_RE + r')"', body))
    for path in CORE.rglob("*.rs"):
        for op in re.findall(r'finance/commands/(' + OP_RE + r')"', path.read_text()):
            ops.add(op)
    return ops


def mounted_reads() -> set[str]:
    reads: set[str] = set()
    for path in V2.rglob("*.rs"):
        for domain, name in re.findall(
            r'finance/reads/([a-z0-9_]+)/([a-z0-9_-]+)(?=["?])', path.read_text()
        ):
            reads.add(f"{domain}/{name}")
    return reads


def catalog() -> dict[str, str]:
    rows = {}
    for line in CATALOG.read_text().splitlines():
        if "\t" in line:
            op, decision = line.split("\t")
            rows[op] = decision
    return rows


def section(text: str, start: str, end: str | None) -> str:
    i = text.index(start)
    j = text.index(end, i + 1) if end and end in text[i + 1 :] else len(text)
    return text[i:j]


def main() -> int:
    strict = "--strict" in sys.argv[1:]
    text = DOC.read_text()
    ops = mounted_ops()
    reads = mounted_reads()
    cat = catalog()
    errors: list[str] = []
    warnings: list[str] = []

    appx_a = section(text, "## Appendix A", "## Appendix B")
    appx_b = section(text, "## Appendix B", "## Appendix C")
    body = text.split("## Appendix A", 1)[0]

    # ---- ops named in the feature tables and the next-tools list
    named_ops: set[str] = set()
    for m in re.finditer(r"POST `(" + OP_RE + r")`", body):
        named_ops.add(m.group(1))
    for m in re.finditer(r"`(" + OP_RE + r")` (?:" + "|".join(DECISIONS) + r")\b", body):
        named_ops.add(m.group(1))
    # the next-tools table: "| n | `op` (DECISION) |"
    for m in re.finditer(r"^\| \d+ \| `(" + OP_RE + r")` \(([A-Z_]+)\)", body, re.M):
        named_ops.add(m.group(1))
        if cat.get(m.group(1)) != m.group(2):
            errors.append(f"next-tools row {m.group(1)}: doc says {m.group(2)}, catalog says {cat.get(m.group(1))}")

    # ---- Appendix A rows
    appx_ops: dict[str, str] = {}
    for m in re.finditer(r"^\| `(" + OP_RE + r")` \| ([A-Z_]+)", appx_a, re.M):
        appx_ops[m.group(1)] = m.group(2)
        named_ops.add(m.group(1))
        if cat.get(m.group(1)) != m.group(2):
            errors.append(f"Appendix A {m.group(1)}: doc says {m.group(2)}, catalog says {cat.get(m.group(1))}")

    for op in sorted(named_ops):
        if op not in ops:
            errors.append(f"op `{op}` is documented but not mounted (ops.rs / commands routes)")
    for op in sorted(ops - set(appx_ops)):
        warnings.append(f"op `{op}` is mounted but missing from Appendix A")

    # ---- reads
    named_reads: set[str] = set()
    for m in re.finditer(r"GET `reads/([a-z0-9_]+/[a-z0-9_-]+)`", body):
        named_reads.add(m.group(1))
    appx_reads: set[str] = set()
    for m in re.finditer(r"^\| `([a-z0-9_]+/[a-z0-9_-]+)` \|", appx_b, re.M):
        appx_reads.add(m.group(1))
        named_reads.add(m.group(1))
    # app_read names in the feature tables: `domain.name` right after `app_read`
    for m in re.finditer(r"`app_read` ((?:`[a-z0-9_.-]+`†?(?:, )?)+)", body):
        for name in re.findall(r"`([a-z0-9_]+\.[a-z0-9_-]+)`", m.group(1)):
            named_reads.add(name.replace(".", "/", 1))
    for r in sorted(named_reads):
        if r not in reads:
            errors.append(f"read `{r}` is documented but has no route under apps/core/src/api/v2")
    for r in sorted(reads - appx_reads):
        warnings.append(f"read `{r}` is mounted but missing from Appendix B")

    # ---- Appendix B markers vs the generated registry and the denylist
    if REGISTRY.exists():
        read_name = r'name:\s*"([a-z0-9_]+\.[a-z0-9_-]+)"'
        served = set(re.findall(read_name, REGISTRY.read_text()))
        if REGISTRY_EXTRA.exists():  # hand-wired reads the generator cannot lift
            served |= set(re.findall(read_name, REGISTRY_EXTRA.read_text()))
        denied: set[str] = set()
        if REGISTRY_GLUE.exists():
            glue = REGISTRY_GLUE.read_text()
            block = glue.split("const DENIED: &[(&str, &str)] = &[", 1)[-1].split("];", 1)[0]
            denied = set(re.findall(r'\(\s*"([a-z0-9_]+\.[a-z0-9_-]+)",\s*"', block))
        for m in re.finditer(r"^\| `([a-z0-9_]+/[a-z0-9_-]+)` \| `([^`]+)`( \u2020| \u2021)?", appx_b, re.M):
            name = m.group(1).replace("/", ".", 1)
            mark = (m.group(3) or "").strip()
            if mark == "\u2020" and name in served:
                warnings.append(f"read `{m.group(1)}` is marked missing from app_read but the registry serves it now")
            elif mark == "\u2021" and name not in denied:
                warnings.append(f"read `{m.group(1)}` is marked denied but is not on the denylist now")
            elif not mark and (name not in served or name in denied):
                warnings.append(f"read `{m.group(1)}` is listed as callable through app_read but the registry does not serve it")

    for w in warnings:
        print("WARN:", w)
    for e in errors:
        print("FAIL:", e)
    print(
        f"app-features: {len(named_ops)} ops and {len(named_reads)} reads checked; "
        f"{len(errors)} failure(s), {len(warnings)} warning(s)"
    )
    return 1 if errors or (strict and warnings) else 0


if __name__ == "__main__":
    sys.exit(main())
