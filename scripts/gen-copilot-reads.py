#!/usr/bin/env python3
"""Generate apps/core/src/copilot/read_registry_generated.rs.

Every REST read under /api/v2/finance/reads/<domain>/<name> is an axum handler
in apps/core/src/api/v2/domains/*.rs whose real work is a closure passed to
`wire::read` or `wire::read_tx`. This script lifts each closure BODY verbatim
into a plain async fn that takes the same `ReadCtx` (and transaction), so the
Copilot agent and MCP can call every read the UI uses without HTTP, plus a
table of the parameters each read accepts and a name -> fn dispatcher.

Usage:
    python3 scripts/gen-copilot-reads.py            # (re)write the generated file
    python3 scripts/gen-copilot-reads.py --check    # exit 1 when the file is stale
    python3 scripts/gen-copilot-reads.py --list     # print every read name

Stdlib only. The output is passed through `rustfmt --edition 2021` (stdin) when
rustfmt is on PATH; --check formats the same way before comparing, so a missing
rustfmt makes --check compare unformatted text and report stale.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DOMAINS = REPO / "apps/core/src/api/v2/domains"
# Hand-written "suite" lane: same closure shape, but its bodies lean on private
# helpers/consts of the file, which are copied alongside (module name, path).
SUITE = ("suite_reads", REPO / "apps/core/src/api/v2/suite/reads.rs")
# Other hand-written files that mount reads (same closure shapes; `tax.rs` uses
# `wire::read_tx_prepared` with a named `prepare` fn, which is carried over).
V2 = REPO / "apps/core/src/api/v2"
EXTRA_SOURCES = [
    (name, V2 / f"{name}.rs")
    for name in (
        "activity",
        "autonomy",
        "extraction",
        "inbox",
        "needs_you",
        "readmodels",
        "tax",
    )
]
# Hand-written reads kept in their own file under `suite/`.
EXTRA_SOURCES.append(("suite_onboarding", V2 / "suite" / "onboarding.rs"))
OUT = REPO / "apps/core/src/copilot/read_registry_generated.rs"

READ_ROUTE = re.compile(
    r'"/api/v2/finance/reads/([a-z0-9_]+)/([a-z0-9_-]+)"\s*,\s*get\(\s*([A-Za-z0-9_]+)\s*\)'
)
HANDLER_START = re.compile(r"(?m)^async fn (r_[A-Za-z0-9_]+)\s*\(")
# `wire::read(state, headers, query, |r| { Box::pin(async move { .. }) })`, the
# same with `read_tx` (`|r, tx|`), and `read_tx_prepared` (a named `prepare` fn
# before the closure). The closure's braces are optional (`|r,tx|Box::pin(..)`)
# and its parameters may be named anything.
CLOSURE_HEAD = re.compile(
    r"wire::(read|read_tx|read_tx_prepared)\(\s*state,\s*headers,\s*query,\s*"
    r"(?:(?P<prep>[A-Za-z_][A-Za-z0-9_]*)\s*,\s*)?"
    r"\|\s*(?P<r>[a-z_][a-z0-9_]*)\s*(?:,\s*(?P<tx>[a-z_][a-z0-9_]*)\s*)?\|\s*\{?\s*"
    r"Box::pin\(\s*async\s+move\s*\{"
)
CLOSURE_TAIL = re.compile(r"^\s*\)\s*\}?\s*\)\s*\.await\s*\}\s*$")

# accessor -> kind (the `_req` suffix is stripped first and marks required)
ACCESSOR_KIND = {
    "q_uuid": "uuid",
    "q_uuid_or_ctx_entity": "uuid",
    "q_string": "string",
    "q_i64": "int",
    "q_bool": "bool",
    "q_date": "date",
    "q_naive_date": "date",
    "q_datetime": "datetime",
    "q_enum": "enum",
    "q_spec": "spec",
    "q_json": "json",
    "q_uuid_list": "list",
    "q_string_list": "list",
}
KINDS = sorted(set(ACCESSOR_KIND.values()))
# the receiver is the closure's `r` (or `read`, or a helper's `r` parameter)
ACCESSOR_CALL = re.compile(
    r'\b(?:r|read)\s*\.\s*(q_[a-z0-9_]+)\s*(?:::\s*<[^()]*?>\s*)?\(\s*"([^"]+)"'
)
# a name passed through a variable, inside a helper: `r.q_i64(field)`
DYNAMIC_ACCESSOR_CALL = re.compile(
    r"\b(?:r|read)\s*\.\s*(q_[a-z0-9_]+)\s*(?:::\s*<[^()]*?>\s*)?\(\s*([a-z_][a-z0-9_]*)\s*[,)]"
)
LIMIT_CALL = re.compile(r"\b(?:r|read)\s*\.\s*limit\s*\(")
CURSOR_CALL = re.compile(r"\b(?:r|read)\s*\.\s*cursor\s*\(")

# Names here are free-form: unsupported accessor names abort generation so a
# new accessor never silently loses its parameter.


# ---------------------------------------------------------------------------
# minimal Rust lexer helpers
# ---------------------------------------------------------------------------


def _skip_noncode(text: str, i: int) -> int:
    """If a comment/string/char literal starts at i, return the index after it,
    else return -1."""
    n = len(text)
    c = text[i]
    if c == "/" and i + 1 < n:
        if text[i + 1] == "/":
            j = text.find("\n", i)
            return n if j < 0 else j + 1
        if text[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            return j
        return -1
    if c == "r" or (c == "b" and i + 1 < n and text[i + 1] == "r"):
        k = i + (2 if c == "b" else 1)
        j = k
        while j < n and text[j] == "#":
            j += 1
        if j < n and text[j] == '"' and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            hashes = j - k
            end = '"' + "#" * hashes
            e = text.find(end, j + 1)
            if e < 0:
                raise ValueError("unterminated raw string")
            return e + len(end)
        return -1
    if c == '"':
        j = i + 1
        while j < n:
            if text[j] == "\\":
                j += 2
            elif text[j] == '"':
                return j + 1
            else:
                j += 1
        raise ValueError("unterminated string")
    if c == "'":
        if i + 1 < n and text[i + 1] == "\\":
            j = text.find("'", i + 3)
            if j < 0:
                raise ValueError("unterminated char literal")
            return j + 1
        if i + 2 < n and text[i + 2] == "'":
            return i + 3
        return -1  # lifetime
    return -1


def match_close(text: str, open_idx: int) -> int:
    """Index of the bracket closing the one at open_idx ({ ( [)."""
    pairs = {"{": "}", "(": ")", "[": "]"}
    stack = [pairs[text[open_idx]]]
    i = open_idx + 1
    n = len(text)
    while i < n:
        skipped = _skip_noncode(text, i)
        if skipped >= 0:
            i = skipped
            continue
        c = text[i]
        if c in pairs:
            stack.append(pairs[c])
        elif c in ")}]":
            if c != stack[-1]:
                raise ValueError(f"mismatched bracket at {i}")
            stack.pop()
            if not stack:
                return i
        i += 1
    raise ValueError("unbalanced brackets")


def top_level_items(text: str):
    """Split a Rust file into top-level items: (start, end, kind, name).
    `use` items get kind 'use' and name None."""
    items = []
    i = 0
    n = len(text)
    start = 0
    depth = 0
    item_kw = None
    while i < n:
        skipped = _skip_noncode(text, i)
        if skipped >= 0:
            i = skipped
            continue
        c = text[i]
        if depth == 0 and item_kw is None and not c.isspace():
            # first significant token of a new item (attributes/doc comments
            # are comments or `#[...]`, which the depth tracker handles)
            if c == "#":
                # attribute (outer or inner): skip it whole
                am = re.match(r"#!?\s*\[", text[i:])
                if am:
                    i = match_close(text, i + am.end() - 1) + 1
                    continue
            m = re.match(
                r"(?:pub\s*(?:\([^)]*\)\s*)?)?"
                r"(async\s+fn|unsafe\s+fn|fn|const|static|struct|enum|type|use|impl|mod|trait|macro_rules!)\b",
                text[i:],
            )
            item_kw = m.group(1).split()[-1] if m else "other"
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0 and c == "}" and item_kw in ("fn", "struct", "enum", "impl", "mod", "trait", "other", "macro_rules!"):
                items.append((start, i + 1, item_kw))
                start = i + 1
                item_kw = None
        elif c == ";" and depth == 0 and item_kw is not None:
            items.append((start, i + 1, item_kw))
            start = i + 1
            item_kw = None
        i += 1
    out = []
    for s, e, kw in items:
        chunk = text[s:e]
        name = None
        if kw != "use":
            m = re.search(
                r"(?m)^\s*(?:pub\s*(?:\([^)]*\)\s*)?)?(?:async\s+)?(?:unsafe\s+)?"
                r"(?:fn|const|static|struct|enum|type)\s+([A-Za-z0-9_]+)",
                chunk,
            )
            name = m.group(1) if m else None
        out.append((s, e, kw, name))
    return out


# ---------------------------------------------------------------------------
# domain file model
# ---------------------------------------------------------------------------


class Read:
    def __init__(self, module, domain, name, fn_name, tx, body, rname="r", txname="tx", prep=None):
        self.module = module  # source file stem -> generated inner module
        self.domain = domain  # route-path domain
        self.name = name  # route-path name
        self.fn_name = fn_name  # r_* handler name (for messages)
        self.tx = tx
        self.body = body
        self.rname = rname  # the closure's ReadCtx parameter name
        self.txname = txname  # ... and its transaction parameter name
        self.prep = prep  # named `prepare` fn of a read_tx_prepared read
        self.helpers = []  # helper item names the body needs (transitive)
        self.params = []  # [(name, kind, required)]

    @property
    def key(self):
        return f"{self.domain}.{self.name}"

    @property
    def gen_fn(self):
        return f"read_{self.domain}_{self.name}".replace("-", "_")


def is_axum_use(chunk: str) -> bool:
    return re.match(r"\s*use\s+axum\b", chunk) is not None


def parse_domain_file(path: Path, module: str | None = None):
    text = path.read_text()
    module = module or path.stem
    routes = {m.group(3): (m.group(1), m.group(2)) for m in READ_ROUTE.finditer(text)}
    items = top_level_items(text)
    uses = []
    helpers = {}  # name -> text
    handlers = {}  # r_ name -> text
    for s, e, kw, name in items:
        chunk = text[s:e].strip("\n")
        if kw == "use":
            um = list(re.finditer(r"(?m)^(?:pub(?:\([^)]*\))?\s+)?use\s", chunk))
            chunk = chunk[um[-1].start() :] if um else chunk
            if not is_axum_use(chunk):
                uses.append(chunk.strip())
        elif kw == "fn" and name in routes:
            handlers[name] = chunk
        elif kw == "fn" and name and (name.startswith("r_") or name.startswith("c_")):
            pass  # a write handler or an unrouted read: never a helper
        elif kw in ("other", "macro_rules!") and re.search(r"macro_rules!\s*[A-Za-z0-9_]+", chunk):
            # a macro a body expands (`plain_decimal!(..)`): copied like any helper
            helpers[re.search(r"macro_rules!\s*([A-Za-z0-9_]+)", chunk).group(1)] = chunk
        elif kw == "fn" and re.search(r"\(\s*State\s*\(", chunk):
            pass  # an axum handler (a write route): never a helper
        elif name and name != "router" and kw in ("fn", "const", "static", "struct", "enum", "type"):
            helpers[name] = chunk
    reads = []
    problems = []
    for fn_name, (dom, nm) in routes.items():
        chunk = handlers.get(fn_name)
        if chunk is None:
            problems.append(f"{path.name}: route {dom}/{nm} -> {fn_name}: handler not found")
            continue
        head = CLOSURE_HEAD.search(chunk)
        if not head:
            problems.append(f"{path.name}: {fn_name}: not a wire::read/read_tx closure")
            continue
        open_idx = head.end() - 1
        close_idx = match_close(chunk, open_idx)
        tail = chunk[close_idx + 1 :]
        if not CLOSURE_TAIL.match(tail):
            problems.append(f"{path.name}: {fn_name}: unexpected tail after closure: {tail.strip()[:60]!r}")
            continue
        body = chunk[open_idx + 1 : close_idx]
        kind = head.group(1)
        prep = head.group("prep")
        if (kind == "read_tx_prepared") != (prep is not None):
            problems.append(f"{path.name}: {fn_name}: unsupported prepare step (needs a named fn)")
            continue
        if kind != "read" and not head.group("tx"):
            problems.append(f"{path.name}: {fn_name}: transaction read without a tx parameter")
            continue
        reads.append(
            Read(
                module, dom, nm, fn_name, kind != "read", body,
                head.group("r"), head.group("tx") or "tx", prep,
            )
        )
    # every read route must be accounted for
    return module, uses, helpers, reads, problems


def helper_closure(body: str, helpers: dict) -> list:
    """Names of file-level helpers the body needs, transitively."""
    needed = []
    queue = [body]
    seen = set()
    while queue:
        cur = queue.pop()
        for hname, htext in helpers.items():
            if hname in seen:
                continue
            if re.search(r"(?<![A-Za-z0-9_])" + re.escape(hname) + r"(?![A-Za-z0-9_])", cur):
                seen.add(hname)
                needed.append(hname)
                queue.append(htext)
    return needed


def split_args(text: str) -> list:
    """Top-level comma-separated pieces of `text` (a call's argument list)."""
    parts = []
    depth = 0
    start = 0
    i = 0
    while i < len(text):
        skipped = _skip_noncode(text, i)
        if skipped >= 0:
            i = skipped
            continue
        c = text[i]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(text[start:i])
            start = i + 1
        i += 1
    tail = text[start:]
    if tail.strip():
        parts.append(tail)
    return parts


def _required_after(text: str, close_idx: int) -> bool:
    """`.ok_or_else(..)` / `.ok_or(..)` straight after the call at close_idx."""
    return re.match(r"\s*\??\s*\.\s*ok_or(?:_else)?\s*\(", text[close_idx + 1 :]) is not None


def extract_params(body: str, helper_texts: dict):
    """Ordered [(name, kind, required)] for every query parameter the body (and
    the helpers it uses) reads."""
    blob = body + "\n" + "\n".join(helper_texts.values())
    found = {}
    order = []

    def add(name, kind, required):
        if name not in found:
            found[name] = [kind, required]
            order.append(name)
        else:
            found[name][1] = found[name][1] or required

    def split_accessor(acc, who):
        base = acc[: -len("_req")] if acc.endswith("_req") else acc
        if base not in ACCESSOR_KIND:
            raise SystemExit(f"unsupported ReadCtx accessor {acc} in {who}; teach ACCESSOR_KIND")
        return ACCESSOR_KIND[base], acc.endswith("_req")

    for m in ACCESSOR_CALL.finditer(blob):
        kind, req = split_accessor(m.group(1), repr(m.group(2)))
        if not req:
            open_paren = blob.index("(", m.start(1))
            req = _required_after(blob, match_close(blob, open_paren))
        add(m.group(2), kind, req)

    # helpers that read a parameter whose name arrives as an argument
    # (`fn version(r, field: &str)`): the names are the call sites' literals
    for hname, htext in helper_texts.items():
        for dm in DYNAMIC_ACCESSOR_CALL.finditer(htext):
            ident = dm.group(2)
            kind, req_acc = split_accessor(dm.group(1), f"helper {hname}")
            sig = re.search(r"\bfn\s+" + re.escape(hname) + r"\s*(?:<[^>]*>)?\s*\(", htext)
            if not sig:
                raise SystemExit(f"helper {hname}: accessor with a variable name outside a fn")
            args = split_args(htext[sig.end() : match_close(htext, sig.end() - 1)])
            idx = next((k for k, a in enumerate(args) if re.match(r"\s*" + re.escape(ident) + r"\s*:", a)), None)
            if idx is None:
                raise SystemExit(f"helper {hname}: variable {ident!r} is not one of its parameters")
            for cm in re.finditer(r"(?<![A-Za-z0-9_])" + re.escape(hname) + r"\s*\(", blob):
                if re.search(r"\bfn\s*$", blob[: cm.start()]):
                    continue  # the definition itself
                close = match_close(blob, cm.end() - 1)
                call_args = split_args(blob[cm.end() : close])
                lit = re.fullmatch(r'\s*"([^"]+)"\s*', call_args[idx]) if idx < len(call_args) else None
                if not lit:
                    raise SystemExit(f"call to {hname} with a non-literal parameter name: {blob[cm.start():close+1]!r}")
                add(lit.group(1), kind, req_acc or _required_after(blob, close))

    if LIMIT_CALL.search(blob):
        add("limit", "int", False)
    if CURSOR_CALL.search(blob):
        add("cursor", "string", False)
    return [(n, found[n][0], found[n][1]) for n in order]


def collect():
    reads = []
    modules = []  # (module, uses, helpers_text_by_name, reads)
    problems = []
    sources = [(None, p) for p in sorted(DOMAINS.glob("*.rs")) if p.name != "mod.rs"]
    sources.append(SUITE)
    sources.extend(EXTRA_SOURCES)
    for module_name, path in sources:
        module, uses, helpers, rs, probs = parse_domain_file(path, module_name)
        problems.extend(probs)
        for r in rs:
            r.helpers = helper_closure(r.body + "\n" + (r.prep or ""), helpers)
            r.params = extract_params(r.body, {h: helpers[h] for h in r.helpers})
        if rs:
            modules.append((module, uses, helpers, rs))
        reads.extend(rs)
    return modules, reads, problems


# ---------------------------------------------------------------------------
# emission
# ---------------------------------------------------------------------------

HEADER = """\
// AUTO-GENERATED by scripts/gen-copilot-reads.py; do not edit.
//
// Every read below is the closure body of the matching handler in
// apps/core/src/api/v2/domains/*.rs, lifted verbatim into an async fn over the
// same `ReadCtx` (plus the open transaction for `read_tx` reads), so the
// Copilot agent and MCP can call it without HTTP. Regenerate with
// `python3 scripts/gen-copilot-reads.py`; CI-style check: `--check`.
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(unused_variables)]
#![allow(dead_code)]

use std::future::Future;
use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use serde_json::Value;

use super::{ReadField, ReadParam, ReadSpec};
use crate::api::v2::wire::{ApiErr, ReadCtx};

/// What every lifted body may name; each source file's own `use` lines follow
/// in its module. (Not `use super::*`: that would also import the sibling
/// modules and could shadow a path a body writes.)
mod prelude {
    pub use crate::api::v2::rows::RowJson;
    pub use crate::api::v2::wire::{ApiErr, ReadCtx};
    pub use crate::api::v2::{specs, wire};
    pub use sea_orm::DatabaseTransaction;
    pub use serde_json::{Map, Value};
    pub use uuid::Uuid;
}

pub type BoxFut<'c> = Pin<Box<dyn Future<Output = Result<Value, ApiErr>> + Send + 'c>>;

/// The `prepare` step of a `wire::read_tx_prepared` read (runs before the
/// read-only transaction opens).
pub type PrepFut<'c> = Pin<Box<dyn Future<Output = Result<(), ApiErr>> + Send + 'c>>;

fn boxed<'c, F>(f: F) -> BoxFut<'c>
where
    F: Future<Output = Result<Value, ApiErr>> + Send + 'c,
{
    Box::pin(f)
}

fn into_value<T: Into<Value>>(v: T) -> Value {
    v.into()
}
"""


# ---------------------------------------------------------------------------
# what is inside a `spec` parameter, and which words an enum accepts
#
# Without this a model is told only that a read takes `spec`, and has to guess
# the fields. They are read from the same decoders the server runs.

SPECS_RS = REPO / "apps/core/src/api/v2/specs.rs"
SRC = REPO / "apps/core/src"
SPEC_CALL = re.compile(r'\bq_spec\s*(?:::\s*<[^()]*?>\s*)?\(\s*"([^"]+)"\s*,\s*specs::(decode_\w+_v)')
# the enum's type is written either on the binding or as a turbofish
ENUM_BOUND = re.compile(
    r':\s*(?:Option\s*<\s*)?(crate::[\w:]+)\s*>?\s*=\s*(?:r|read)\s*\.\s*q_enum(?:_req)?\s*\(\s*"([^"]+)"'
)
ENUM_TURBOFISH = re.compile(r'\bq_enum(?:_req)?\s*::\s*<\s*([\w:]+)\s*>\s*\(\s*"([^"]+)"')
# a text input checked against a word list: `one_of(r.q_string("p")?, "p", WORDS)`
ONE_OF_CALL = re.compile(
    r'\bone_of\(\s*(?:r|read)\s*\.\s*q_string\(\s*"(\w+)"\s*\)\?\s*,\s*"\w+"\s*,\s*([A-Z_]+)\s*,?\s*\)'
)
FIELD_CALL = re.compile(
    r'\b(opt_|dec_opt|)(?:_)?'
    r'(uuid_map|string_map|naive_date|uuid|string|date|datetime|i64|i32|bool|money|decimal|enum|list|value|dec)?'
    r'_?field\s*(?:::\s*<\s*([\w:]+)\s*>\s*)?\(\s*v\s*,\s*"([^"]+)"'
)
FIELD_KIND = {
    "uuid": "uuid", "string": "string", "date": "date", "naive_date": "date",
    "datetime": "datetime", "i64": "int", "i32": "int", "bool": "bool",
    "money": "decimal", "decimal": "decimal", "enum": "enum", "list": "list",
    "value": "json", "uuid_map": "json", "string_map": "json", "dec": "json", "": "json",
}


def enum_values(path: str) -> list:
    """The wire words of the enum at `crate::...::Name`, from its `parse`
    (else `as_str`) match arms. Empty when they cannot be read."""
    parts = path.split("::")
    if parts[0] != "crate":
        return []
    name = parts[-1]
    base = SRC.joinpath(*parts[1:-1])
    files = [base.with_suffix(".rs"), base / "mod.rs"]
    files += sorted(base.rglob("*.rs")) if base.is_dir() else []
    for f in files:
        if not f.is_file():
            continue
        text = f.read_text()
        for start in re.finditer(r"^impl %s \{" % name, text, re.M):
            body = text[start.end():text.find("\n}\n", start.end())]
            found = re.findall(r'"([A-Za-z0-9_.\-]+)"\s*=>', body) or re.findall(
                r'Self::\w+\s*=>\s*"([A-Za-z0-9_.\-]+)"', body
            )
            if found:
                return list(dict.fromkeys(found))
    return []


def spec_fields(decoder: str) -> list:
    """[(name, kind, required, values)] that `specs::<decoder>` reads."""
    text = SPECS_RS.read_text()
    start = re.search(r"^pub fn %s\(" % decoder, text, re.M)
    if not start:
        sys.exit(f"no decoder {decoder} in {SPECS_RS}")
    body = text[start.start():text.find("\n}\n", start.start())]
    out = []
    for m in FIELD_CALL.finditer(body):
        opt, kind, enum, name = m.groups()
        values = enum_values(enum) if (kind == "enum" and enum) else []
        out.append((name, FIELD_KIND[kind or ""], not opt, values))
    return out


def input_tables(modules, reads) -> list:
    helpers_of = {module: helpers for module, _uses, helpers, _rs in modules}
    specs, enums = [], []
    for r in sorted(reads, key=lambda x: x.key):
        blob = "\n".join([r.body] + [helpers_of[r.module][h] for h in r.helpers])
        names = {n: k for n, k, _q in r.params}
        for param, decoder in dict(SPEC_CALL.findall(blob)).items():
            if names.get(param) == "spec":
                specs.append((r.key, param, spec_fields(decoder)))
        for path, param in set(ENUM_BOUND.findall(blob) + ENUM_TURBOFISH.findall(blob)):
            if names.get(param) == "enum" and enum_values(path):
                enums.append((r.key, param, enum_values(path)))
        for param, const in set(ONE_OF_CALL.findall(blob)):
            words_ = re.search(r"const %s: &\[&str\] = &\[(.*?)\];" % const, blob, re.S)
            if names.get(param) == "string" and words_:
                enums.append((r.key, param, re.findall(r'"([^"]+)"', words_.group(1))))
        undescribed = [p for p, k, _q in r.params if k == "spec" and (r.key, p) not in {(a, b) for a, b, _ in specs}]
        if undescribed:
            sys.exit(f"{r.key}: cannot find the decoder for {undescribed}")

    def words(values):
        return "&[%s]" % ", ".join(rs_str(v) for v in values)

    out = ["/// `(read, param, fields)` of every `spec` parameter."]
    out.append("pub static SPEC_FIELDS: &[(&str, &str, &[ReadField])] = &[")
    for read, param, fields in specs:
        inner = ", ".join(
            f"ReadField {{ name: {rs_str(n)}, kind: {rs_str(k)}, required: {'true' if q else 'false'}, values: {words(v)} }}"
            for n, k, q, v in fields
        )
        out.append(f"    ({rs_str(read)}, {rs_str(param)}, &[{inner}]),")
    out.append("];\n")
    out.append("/// `(read, param, accepted words)` of the `enum` parameters.")
    out.append("pub static ENUM_VALUES: &[(&str, &str, &[&str])] = &[")
    for read, param, values in sorted(enums):
        out.append(f"    ({rs_str(read)}, {rs_str(param)}, {words(values)}),")
    out.append("];\n")
    return out


def rs_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def emit(modules, reads) -> str:
    out = [HEADER]
    for module, uses, helpers, rs in modules:
        out.append(f"mod {module} {{")
        out.append("    use super::prelude::*;")
        for u in uses:
            out.append(u)
        needed = []
        for r in rs:
            for h in r.helpers:
                if h not in needed:
                    needed.append(h)
        # A macro must be defined before anything that expands it.
        needed.sort(key=lambda h: 0 if "macro_rules!" in helpers[h] else 1)
        for h in needed:
            out.append(helpers[h])
        for r in rs:
            if r.tx:
                sig = (
                    f"pub(super) async fn {r.gen_fn}<'c>({r.rname}: &'c ReadCtx<'c>, "
                    f"{r.txname}: &'c DatabaseTransaction) -> Result<impl Into<Value>, ApiErr>"
                )
            else:
                sig = (
                    f"pub(super) async fn {r.gen_fn}<'c>({r.rname}: &'c ReadCtx<'c>) "
                    f"-> Result<impl Into<Value>, ApiErr>"
                )
            out.append(f"    // {r.key}")
            out.append(sig + " {")
            out.append(r.body.strip("\n"))
            out.append("}")
            if r.prep:
                out.append(
                    f"pub(super) fn prep_{r.gen_fn}<'c>("
                    f"registry: &'c crate::db::DbRegistry, "
                    f"ctx: &'c crate::finance::authorization::ResolvedExecutionContext"
                    f") -> super::PrepFut<'c> {{ {r.prep}(registry, ctx) }}"
                )
        out.append("}\n")
    # parameter table
    out.append("pub static READS: &[ReadSpec] = &[")
    for r in sorted(reads, key=lambda x: x.key):
        ps = ", ".join(
            f"ReadParam {{ name: {rs_str(n)}, kind: {rs_str(k)}, required: {'true' if q else 'false'} }}"
            for n, k, q in r.params
        )
        out.append(f"    ReadSpec {{ name: {rs_str(r.key)}, params: &[{ps}] }},")
    out.append("];\n")
    out.extend(input_tables(modules, reads))
    # kinds
    out.append("/// Reads that need the pinned read-only transaction (`wire::read_tx`).")
    out.append("pub static TX_READS: &[&str] = &[")
    for r in sorted(reads, key=lambda x: x.key):
        if r.tx:
            out.append(f"    {rs_str(r.key)},")
    out.append("];\n")
    out.append("pub fn is_tx(name: &str) -> bool {")
    out.append("    TX_READS.contains(&name)")
    out.append("}\n")
    # dispatchers
    out.append("/// Dispatch a `wire::read` (no transaction) read by name.")
    out.append("pub fn plain<'c>(name: &str, r: &'c ReadCtx<'c>) -> Option<BoxFut<'c>> {")
    out.append("    Some(match name {")
    for r in sorted(reads, key=lambda x: x.key):
        if not r.tx:
            out.append(
                f"        {rs_str(r.key)} => boxed(async move {{ {r.module}::{r.gen_fn}(r).await.map(into_value) }}),"
            )
    out.append("        _ => return None,")
    out.append("    })")
    out.append("}\n")
    out.append("/// Dispatch a `wire::read_tx` read by name inside the caller's transaction.")
    out.append("pub fn in_tx<'c>(")
    out.append("    name: &str,")
    out.append("    r: &'c ReadCtx<'c>,")
    out.append("    tx: &'c DatabaseTransaction,")
    out.append(") -> Option<BoxFut<'c>> {")
    out.append("    Some(match name {")
    for r in sorted(reads, key=lambda x: x.key):
        if r.tx:
            out.append(
                f"        {rs_str(r.key)} => boxed(async move {{ {r.module}::{r.gen_fn}(r, tx).await.map(into_value) }}),"
            )
    out.append("        _ => return None,")
    out.append("    })")
    out.append("}\n")
    out.append("/// Dispatch the `prepare` step of a `wire::read_tx_prepared` read, if it has one.")
    out.append("pub fn prepare<'c>(")
    out.append("    name: &str,")
    out.append("    registry: &'c crate::db::DbRegistry,")
    out.append("    ctx: &'c crate::finance::authorization::ResolvedExecutionContext,")
    out.append(") -> Option<PrepFut<'c>> {")
    out.append("    Some(match name {")
    for r in sorted(reads, key=lambda x: x.key):
        if r.prep:
            out.append(f"        {rs_str(r.key)} => {r.module}::prep_{r.gen_fn}(registry, ctx),")
    out.append("        _ => return None,")
    out.append("    })")
    out.append("}")
    return "\n".join(out) + "\n"


def rustfmt(text: str) -> str:
    try:
        p = subprocess.run(
            ["rustfmt", "--edition", "2021"],
            input=text,
            capture_output=True,
            text=True,
            cwd=REPO,
        )
    except FileNotFoundError:
        sys.stderr.write("warning: rustfmt not found; output left unformatted\n")
        return text
    if p.returncode != 0:
        sys.stderr.write(p.stderr)
        raise SystemExit("rustfmt failed on the generated output")
    return p.stdout


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true", help="fail when the generated file is stale")
    ap.add_argument("--list", action="store_true", help="print every read name and exit")
    args = ap.parse_args()

    modules, reads, problems = collect()
    if problems:
        sys.stderr.write("cannot generate these reads:\n  " + "\n  ".join(problems) + "\n")
        return 2
    keys = [r.key for r in reads]
    dupes = sorted({k for k in keys if keys.count(k) > 1})
    if dupes:
        sys.stderr.write(f"duplicate read names: {dupes}\n")
        return 2
    gens = [r.gen_fn for r in reads]
    gdupes = sorted({k for k in gens if gens.count(k) > 1})
    if gdupes:
        sys.stderr.write(f"duplicate generated fn names: {gdupes}\n")
        return 2
    if args.list:
        for r in sorted(reads, key=lambda x: x.key):
            ps = ",".join(f"{n}:{k}{'!' if q else ''}" for n, k, q in r.params)
            print(f"{r.key}\t{'tx' if r.tx else 'plain'}\t{ps}")
        return 0

    text = rustfmt(emit(modules, reads))
    if args.check:
        current = OUT.read_text() if OUT.exists() else ""
        if current != text:
            sys.stderr.write(
                f"{OUT.relative_to(REPO)} is stale; run: python3 scripts/gen-copilot-reads.py\n"
            )
            return 1
        print(f"{OUT.relative_to(REPO)} is up to date ({len(reads)} reads)")
        return 0
    OUT.write_text(text)
    print(f"wrote {OUT.relative_to(REPO)} ({len(reads)} reads)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
