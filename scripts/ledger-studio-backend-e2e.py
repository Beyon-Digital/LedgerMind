#!/usr/bin/env python3
"""Synthetic-data E2E over a running real LedgerMind HTTP backend.

Does not start services, read credentials, seed SQL, or intercept application
responses. Bearers remain in memory. Optional Copilot cases require a separately
started deterministic loopback provider; they do not establish live inference.
"""

import argparse
import base64
import datetime as dt
import hashlib
import json
import pathlib
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from decimal import Decimal


class Failure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def safe(value):
    if isinstance(value, dict):
        return {
            key: ("[redacted]" if any(part in key.lower() for part in
                                    ("token", "authorization", "password", "secret"))
                  else safe(item))
            for key, item in value.items()
        }
    if isinstance(value, list):
        return [safe(item) for item in value]
    return value


class Client:
    def __init__(self, base, token=None, tenant=None, entity=None, book=None):
        self.base = base
        self.token = token
        self.tenant = tenant
        self.entity = entity
        self.book = book

    def headers(self, extra=None):
        headers = {}
        for name, value in (("Authorization", "Bearer " + self.token if self.token else None),
                            ("x-tenant-id", self.tenant), ("x-entity-id", self.entity),
                            ("x-book-id", self.book)):
            if value:
                headers[name] = value
        headers.update(extra or {})
        return headers

    def request(self, method, path, body=None, status=200, headers=None, raw=False):
        head = self.headers(headers)
        data = body
        if body is not None and not isinstance(body, bytes):
            head["Content-Type"] = "application/json"
            data = json.dumps(body).encode()
        req = urllib.request.Request(self.base + path, data=data, method=method, headers=head)
        try:
            response = urllib.request.urlopen(req, timeout=30)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            actual = response.status
            content = response.read()
            response_headers = {name.lower(): value for name, value in response.headers.items()}
        try:
            parsed = json.loads(content)
        except (ValueError, UnicodeDecodeError):
            parsed = None
        if actual != status:
            detail = json.dumps(safe(parsed), ensure_ascii=False)[:1000]
            raise Failure(f"{method} {path}: expected HTTP {status}, got {actual}; {detail}")
        if raw:
            return content, response_headers
        require(parsed is not None, f"{method} {path}: expected JSON response")
        return parsed

    def get(self, path, **kwargs):
        return self.request("GET", path, **kwargs)

    def post(self, path, body=None, **kwargs):
        return self.request("POST", path, body, **kwargs)

    def command(self, operation, key, payload, **kwargs):
        return self.post("/api/v2/finance/commands/" + operation,
                         {"idempotency_key": key, "payload": payload}, **kwargs)

    def read(self, domain, name, **params):
        suffix = "?" + urllib.parse.urlencode(params) if params else ""
        result = self.get(f"/api/v2/finance/reads/{domain}/{name}{suffix}")
        require(result.get("ok") is True, f"{domain}/{name}: missing ok:true")
        return result["data"]


class Suite:
    def __init__(self, args):
        self.args = args
        self.public = Client(args.base)
        self.provider = Client(args.provider_base)
        self.key = "studio-e2e-" + uuid.uuid4().hex[:16]
        self.report = {
            "mode": "real HTTP core/PostgreSQL; synthetic data; simulated Copilot inference",
            "started_at": dt.datetime.now(dt.timezone.utc).isoformat(),
            "run_key": self.key, "base": args.base, "checks": [],
            "limitations": ["No live AI/provider inference", "No production OAuth/OTP delivery",
                            "No native macOS/Tauri or physical mobile verification",
                            "No process restart proof; persistence uses independent HTTP clients",
                            "Money-in lane covers invoice/receipt/allocation/excess and bank matching; correction/reversal and live collection are separate gates",
                            "Money-out, inventory, procurement, projects and period-close UX are not covered by this harness"],
        }
        self.client = None
        self.other = None

    def check(self, name, function):
        started = time.monotonic()
        try:
            details = function()
            item = {"name": name, "status": "PASS", "details": safe(details or {})}
        except Exception as error:
            item = {"name": name, "status": "FAIL", "error": str(error)}
        item["seconds"] = round(time.monotonic() - started, 3)
        self.report["checks"].append(item)
        print(item["status"] + " " + name, flush=True)
        if item["status"] == "FAIL":
            print("FAILURE_DETAIL " + json.dumps({"name": name, "error": item["error"]}), flush=True)
        return item["status"] == "PASS"

    def blocked(self, name, reason):
        self.report["checks"].append({"name": name, "status": "BLOCKED", "reason": reason})
        print("BLOCKED " + name, flush=True)

    def token(self, tenant=None, scopes=None):
        body = {}
        if tenant:
            body["tenantId"] = tenant
        if scopes is not None:
            body["scopes"] = scopes
        result = self.public.post("/dev/token", body)
        require(isinstance(result.get("token"), str), "dev issuer did not return a bearer")
        require(not tenant or result["claims"]["active_tenant_context"] == tenant,
                "dev issuer selected a different tenant")
        return result["token"]

    def provision(self, suffix):
        initial = Client(self.args.base, token=self.token())
        name = "Synthetic Ledger Studio " + self.key + " " + suffix
        body = {"idempotency_key": self.key + "-provision-" + suffix, "payload": {
            "organization": {"kind": "new", "name": name}, "entity_display_name": name,
            "preferences": {"base_currency": "USD", "country": "US",
                            "fiscal_year_start_month": 1, "business_type": "service"},
            "accounting_timezone": "UTC"}}
        path = "/api/v2/finance/identity/provision-company"
        operation = initial.post(path, body)
        require(operation["state"] == "ACTIVE", "provisioning did not activate the company")
        tenant = operation["result_tenant_id"]
        replay = initial.post(path, body)
        require(replay["result_tenant_id"] == tenant, "provision replay created another tenant")
        client = Client(self.args.base, token=self.token(tenant), tenant=tenant)
        entity = client.get("/api/v2/finance/identity/entity")
        require(entity["display_name"] == name, "provisioned company readback name differs")
        client.entity = entity["entity_id"]
        return client

    def setup(self):
        require(self.public.get("/health") == {"status": "ok"}, "health differs")
        self.client = self.provision("primary")
        self.other = self.provision("isolation")
        self.report["synthetic_tenant_id"] = self.client.tenant
        print("SYNTHETIC_SCOPE " + json.dumps({"tenant_id": self.client.tenant,
              "entity_id": self.client.entity}), flush=True)
        return {"tenant_id": self.client.tenant, "other_tenant_id": self.other.tenant}

    def auth(self):
        path = "/api/v2/finance/capabilities"
        result = self.public.get(path, status=401)
        require(result["error"]["code"] == "UNAUTHENTICATED", "missing bearer error code differs")
        Client(self.args.base, token="synthetic-invalid-bearer").get(path, status=401)
        self.client.get(path, headers={"x-tenant-id": self.other.tenant}, status=403)
        denied = Client(self.args.base, token=self.token(self.client.tenant, []),
                        tenant=self.client.tenant)
        denied.get("/api/v1/preferences", status=403)
        readonly = Client(self.args.base, token=self.token(self.client.tenant, ["workspace:read"]),
                          tenant=self.client.tenant)
        preferences = readonly.get("/api/v1/preferences")
        payload = {key: preferences[key] for key in ("base_currency", "country",
                   "fiscal_year_start_month", "business_type")}
        payload["expected_version"] = preferences["version"]
        readonly.request("PUT", "/api/v1/preferences", payload, status=403)
        require(readonly.get("/api/v1/preferences") == preferences,
                "denied preferences write changed persisted values")
        return {"anonymous": 401, "invalid_bearer": 401, "unmapped_tenant": 403,
                "missing_workspace_scope": 403, "workspace_read_present": 200,
                "workspace_write_missing": 403}

    def preferences(self):
        before = self.client.get("/api/v1/preferences")
        values = {key: before[key] for key in ("base_currency", "country",
                  "fiscal_year_start_month", "business_type")}
        values["business_type"] = "retail"
        payload = dict(values, expected_version=before["version"])
        updated = self.client.request("PUT", "/api/v1/preferences", payload)
        require(updated["version"] == before["version"] + 1, "preferences version did not increment")
        fresh = Client(self.args.base, token=self.token(self.client.tenant), tenant=self.client.tenant)
        readback = fresh.get("/api/v1/preferences")
        require(all(readback[key] == value for key, value in values.items()), "preferences did not persist")
        conflict = fresh.request("PUT", "/api/v1/preferences", payload, status=409)
        require(conflict["error"]["code"] == "CONFLICT", "stale settings lack CONFLICT")
        require(fresh.get("/api/v1/preferences") == readback, "stale write changed persisted settings")
        return {"version_before": before["version"], "version_after": updated["version"],
                "stale_write": 409}

    def must(self, operation, suffix, payload):
        result = self.client.command(operation, self.key + "-" + suffix, payload)
        require(result["receipt"]["state"] == "SUCCEEDED", operation + " did not succeed")
        return result

    def tie_out(self):
        data = self.client.read("reporting", "control_tie_out", spec=json.dumps({
            "as_of": dt.date.today().isoformat(), "book_id": self.client.book,
            "currency": "USD", "limit": 100}))
        require(isinstance(data.get("rows"), list) and data["rows"], "control tie-out returned no evidence rows")
        require(all(row["difference"] == "0.0000" for row in data["rows"]),
                "canonical subledger/GL control tie-out has nonzero differences")
        return len(data["rows"])

    def money_in(self):
        require(self.client.book is not None, "fresh PRIMARY book prerequisite failed")
        today = dt.date.today().isoformat()
        for number, name, kind in (("1000", "Synthetic receipt cash", "ASSET"),
                                   ("1200", "Synthetic AR control", "ASSET"),
                                   ("2200", "Synthetic customer advances", "LIABILITY"),
                                   ("4000", "Synthetic service revenue", "REVENUE")):
            self.must("core.accounts.upsert", "money-in-account-" + number, {
                "account_number": number, "account_name": name, "account_type": kind, "is_active": True})
        chart = {row["account_number"]: row["id"]
                 for row in self.client.read("core", "accounts", limit=100)["items"]}
        for role, number in (("AR_CONTROL", "1200"), ("CUSTOMER_ADVANCE", "2200"),
                             ("REVENUE_DEFAULT", "4000")):
            self.must("commercial.account_role.map", "role-" + role, {
                "book_id": self.client.book, "account_role": role, "account_id": chart[number],
                "currency": "USD", "priority": 0})
        series = self.must("commercial.document_series.upsert", "invoice-series", {
            "kind": "INVOICE", "code": "E2E-" + self.key[-8:], "label": "Synthetic HTTP invoice",
            "prefix": "E2E-", "fiscal_profile": "STRICT", "numbering_scope": "CONTINUOUS",
            "next_number_start": 1, "requires_approval": False, "is_active": True})["receipt"]["result"]["series_id"]
        party = self.must("commercial.party.create", "customer", {
            "display_name": "Synthetic customer " + self.key, "party_kind": "ORGANIZATION",
            "notes": "Synthetic HTTP money-in journey", "roles": ["CUSTOMER"],
            "addresses": [], "channels": [], "tax_identities": []})["receipt"]["result"]["party_id"]
        draft = self.must("commercial.document.draft", "invoice-draft", {
            "kind": "INVOICE", "party_id": party, "book_id": self.client.book, "series_id": series,
            "currency": "USD", "memo": "Synthetic HTTP invoice", "source_channel": "API",
            "lines": [{"description": "Synthetic service", "quantity": "1", "unit_price": "300.0000"}]})
        header_id = draft["receipt"]["result"]["header_id"]
        header = self.client.read("commercial", "get_header", header_id=header_id)
        issue_payload = {"header_id": header_id, "expected_version": header["row_version"],
                         "book_id": self.client.book, "series_id": series, "accounting_date": today}
        issued = self.must("commercial.document.issue", "invoice-issue", issue_payload)
        issue_replay = self.must("commercial.document.issue", "invoice-issue", issue_payload)
        require(issue_replay["replayed"] and issue_replay["receipt"]["command_id"] == issued["receipt"]["command_id"],
                "invoice issue retry duplicated command identity")
        header = self.client.read("commercial", "get_header", header_id=header_id)
        digest = header["snapshot_digest"]
        require(isinstance(digest, str) and len(digest) == 64, "issued invoice lacks frozen SHA256 snapshot")
        evidence = self.client.read("evidence", "get_object", evidence_id=header["evidence_id"])
        require(evidence["checksum_sha256"] == digest, "invoice evidence checksum differs from frozen snapshot")
        open_item = self.must("receivables.open_item.materialize", "invoice-open-item", {
            "header_id": header_id})["receipt"]["result"]["open_item_id"]
        item = self.client.read("receivables", "get_open_item", open_item_id=open_item)["item"]
        require(item["open_amount"] == "300.0000" and item["lifecycle"] == "OPEN",
                "issued invoice did not become the exact AR open item")
        payments = []
        settlements = []
        for suffix, amount, allocation, remaining, total in (
                ("a", "120.0000", "120.0000", "180.0000", "120.0000"),
                ("b", "200.0000", "180.0000", "0.0000", "300.0000")):
            receipt_payload = {"source_ref": self.key + "-receipt-" + suffix,
                "amount": amount, "currency": "USD", "party_id": party, "book_id": self.client.book,
                "funding_account_id": chart["1000"], "accounting_date": today,
                "channel": "MANUAL", "targets": []}
            receipt = self.must("payments.receipt.record", "receipt-" + suffix, receipt_payload)
            payment = receipt["receipt"]["result"]["payment_id"]
            settlement = receipt["receipt"]["result"]["settlement_id"]
            replay = self.must("payments.receipt.record", "receipt-" + suffix, receipt_payload)
            require(replay["replayed"] and replay["receipt"]["command_id"] == receipt["receipt"]["command_id"]
                    and replay["receipt"]["result"]["payment_id"] == payment,
                    "receipt replay duplicated an economic effect")
            unallocated = self.client.read("receivables", "get_settlement", settlement_id=settlement)["settlement"]
            require(unallocated["residual"] == amount, "new manual receipt did not preserve its exact unapplied amount")
            if suffix == "a":
                conflict = self.client.command("payments.receipt.record", self.key + "-receipt-a",
                                               dict(receipt_payload, amount="121.0000"), status=409)
                require(conflict["error"]["code"] == "IDEMPOTENCY_CONFLICT",
                        "same-key changed receipt amount did not conflict")
            allocation_payload = {"payment_id": payment, "book_id": self.client.book,
                "accounting_date": today, "targets": [{"open_item_id": open_item, "amount": allocation}]}
            allocated = self.must("payments.unapplied.apply", "allocation-" + suffix, allocation_payload)
            retry = self.must("payments.unapplied.apply", "allocation-" + suffix, allocation_payload)
            require(retry["replayed"] and retry["receipt"]["result"] == allocated["receipt"]["result"],
                    "allocation retry changed its result")
            item = self.client.read("receivables", "get_open_item", open_item_id=open_item)["item"]
            require(item["open_amount"] == remaining and item["allocated_total"] == total,
                    "receipt allocation/readback lost exact AR amounts")
            payments.append(payment)
            settlements.append(settlement)
        require(item["lifecycle"] == "SETTLED", "fully allocated invoice is not SETTLED")
        excess = self.client.read("receivables", "get_settlement", settlement_id=settlements[1])["settlement"]
        require(excess["residual"] == "20.0000", "over-receipt did not retain exact unapplied cash")
        partial = self.client.read("receivables", "get_settlement", settlement_id=settlements[0])["settlement"]
        require(partial["residual"] == "0.0000", "fully applied partial receipt retained a residual")
        tie_rows = self.tie_out()
        self.money_in_result = {"party_id": party, "header_id": header_id, "open_item_id": open_item,
                                "payments": payments, "funding_account_id": chart["1000"]}
        return {"header_id": header_id, "snapshot_sha256": digest, "open_item_id": open_item,
                "invoice_amount": "300.0000", "receipts": ["120.0000", "200.0000"],
                "open_amount": "0.0000", "unapplied_cash": "20.0000", "tie_out_rows": tie_rows,
                "payment_execution": "MANUAL records only; no provider transfer"}

    def bank_import_and_match(self):
        require(hasattr(self, "money_in_result"), "money-in receipt prerequisites failed")
        facts = self.money_in_result
        today = dt.date.today()
        journals_before = self.client.read("core", "journals", limit=100)["items"]
        opened = self.must("banking.account.open", "bank-account", {
            "account_key": self.key, "display_name": "Synthetic receipt bank", "currency": "USD",
            "external_ref_masked": "****0000", "connector": "CSV", "posting_role": "LEDGER",
            "ledger_account_id": facts["funding_account_id"]})
        bank = opened["receipt"]["result"]["bank_account_id"]
        content = f"d,a\n{today.isoformat()},120\n{today.isoformat()},200\n".encode()
        payload = {"bank_account_id": bank, "source_kind": "CSV", "source_name": self.key + ".csv",
            "content": list(content), "parser_name": "csv", "parser_version": 1,
            "mapping": {"encoding": "utf-8", "delimiter": ",", "has_header": True,
                "date_format": "%Y-%m-%d", "decimal_separator": ".",
                "columns": {"booking_date": "d", "amount": "a"}, "amount_mode": "SIGNED",
                "sign_rule": {"negative_is_debit": True}, "currency_default": "USD", "timezone": "UTC"}}
        staged = self.must("banking.import.stage", "bank-stage", payload)
        import_id = staged["receipt"]["result"]["import_id"]
        replay = self.must("banking.import.stage", "bank-stage", payload)
        require(replay["replayed"] and replay["receipt"]["result"]["import_id"] == import_id,
                "statement retry created duplicate import identity")
        deadline = time.monotonic() + self.args.worker_timeout
        while True:
            imported = self.client.read("banking", "get_import", import_id=import_id)
            if imported["status"] == "COMMITTED":
                break
            require(imported["status"] not in ("FAILED", "REJECTED"),
                    "bank import failed: " + json.dumps(safe(imported)))
            require(time.monotonic() < deadline,
                    "real worker did not commit API-staged bank import: " + json.dumps(safe(imported)))
            time.sleep(0.5)
        # No parse/drain/commit helper was called by this harness: the
        # separately supervised worker alone advances the staged import.
        session = self.must("recon.session.open", "recon-session", {
            "bank_account_id": bank, "window_start": today.isoformat(),
            "window_end": (today + dt.timedelta(days=1)).isoformat(),
            "opening_balance": "0.0000", "closing_balance": "320.0000",
            "statement_reference": self.key})["receipt"]["result"]["session_id"]
        self.must("recon.candidates.generate", "recon-candidates", {
            "session_id": session, "policy": {"policy_id": "bank.recon", "policy_version": "v1",
                "amount_tolerance": "0.0000", "date_window_days": 30, "window_size": 64,
                "max_group_size": 8, "max_candidates_per_anchor": 16, "max_subset_evaluations": 10000,
                "enabled_rules": ["one_to_one"]}})
        lines = self.client.read("reconciliation", "fetch_session_lines", session_id=session)["items"]
        require(len(lines) == 2, "committed statement must expose exactly two bank lines")
        matches = self.client.read("reconciliation", "session_matches", session_id=session, limit=100)["items"]
        linked = set()
        resolved_lines = set()
        for match in matches:
            if match["state"] != "PROPOSED":
                continue
            match_id = match["match_id"]
            members = self.client.read("reconciliation", "match_left_lines", match_id=match_id)["items"]
            left = {row if isinstance(row, str) else row.get("bank_line_id", row.get("v"))
                    for row in members}
            require(left and None not in left, "candidate omitted its bank-line membership")
            allocations = match["allocations"]
            if isinstance(allocations, dict):
                allocations = allocations["allocations"]
            payments = {row["id"] for row in allocations if row["side"] == "right"
                        and "payment_record" in row["kind"]}
            if (not payments or payments & linked or left & resolved_lines
                    or not payments.issubset(set(facts["payments"]))):
                continue
            self.must("recon.match.confirm", "match-confirm-" + match_id, {"match_id": match_id})
            self.must("recon.match.commit", "match-commit-" + match_id, {"match_id": match_id})
            result = self.client.read("reconciliation", "fetch_match", match_id=match_id)
            require(result["state"] == "COMMITTED", "confirmed bank match did not commit")
            require(result["linked_payment_id"] in facts["payments"],
                    "bank match linked another economic event")
            linked.update(payments)
            resolved_lines.update(left)
        require(linked == set(facts["payments"]), "both manual receipts must match existing bank lines")
        self.must("recon.session.close", "recon-close", {"session_id": session})
        tie_rows = self.tie_out()
        require(self.client.read("core", "journals", limit=100)["items"] == journals_before,
                "matching existing receipts created duplicate economic journals")
        return {"import_id": import_id, "worker_import_state": "COMMITTED", "bank_lines": len(lines),
                "session_id": session, "matched_existing_payments": len(linked), "tie_out_rows": tie_rows,
                "matching_policy": "one_to_one", "journal_delta": 0,
                "worker_proof": "HTTP stage followed by polling; no direct parse/drain/commit invocation"}

    def accounting(self):
        books = self.client.read("core", "books")["items"]
        primary = [book for book in books if book.get("kind") == "PRIMARY"]
        require(len(primary) == 1, "fresh company must expose exactly one PRIMARY book")
        self.client.book = primary[0]["id"]
        amount = "9007199254740.1234"
        for number, name, kind in (("9100", "Synthetic precision cash", "ASSET"),
                                   ("9200", "Synthetic precision expense", "EXPENSE")):
            payload = {"account_number": number, "account_name": name,
                       "account_type": kind, "is_active": True}
            first = self.client.command("core.accounts.upsert", self.key + number, payload)
            require(first["receipt"]["state"] == "SUCCEEDED", "account upsert did not succeed")
            replay = self.client.command("core.accounts.upsert", self.key + number, payload)
            require(replay["replayed"] is True and
                    replay["receipt"]["command_id"] == first["receipt"]["command_id"],
                    "account retry changed command identity")
        before = self.client.read("core", "journals", limit=100)["items"]
        payload = {"accounting_date": dt.date.today().isoformat(), "description": self.key,
                   "lines": [{"account_number": "9200", "debit": amount, "credit": "0.0000"},
                             {"account_number": "9100", "debit": "0.0000", "credit": amount}]}
        key = self.key + "-journal"
        first = self.client.command("journal.post", key, payload)
        require(first["receipt"]["state"] == "SUCCEEDED", "journal did not succeed")
        require(first["replayed"] is False, "first journal unexpectedly replayed")
        command = first["receipt"]["command_id"]
        replay = self.client.command("journal.post", key, payload)
        require(replay["replayed"] is True and replay["receipt"]["command_id"] == command,
                "journal retry did not preserve command identity")
        changed = dict(payload, description=self.key + " altered")
        conflict = self.client.command("journal.post", key, changed, status=409)
        require(conflict["error"]["code"] == "IDEMPOTENCY_CONFLICT", "changed journal key did not conflict")
        outcome = self.client.get("/api/v2/finance/outcomes/journal.post/" + key)
        require(outcome["receipt"]["command_id"] == command, "outcome recovery lost command identity")
        by_id = self.client.get("/api/v2/finance/outcomes/by-id/" + command)
        require(by_id["receipt"]["command_id"] == command, "outcome by id differs")
        journals = self.client.read("core", "journals", limit=100)["items"]
        matching = [row for row in journals if row["command_id"] == command]
        require(len(journals) == len(before) + 1 and len(matching) == 1,
                "journal retries created duplicate economic rows")
        journal_id = matching[0]["id"]
        lines = self.client.read("posting", "journal_lines", journal_id=journal_id)["items"]
        require(len(lines) == 2, "expected exactly two journal lines")
        debit = sum((Decimal(line["debit_amount"]) for line in lines), Decimal(0))
        credit = sum((Decimal(line["credit_amount"]) for line in lines), Decimal(0))
        require(debit == credit == Decimal(amount), "journal line money lost precision or balance")
        require(all(line["debit_amount"] in (amount, "0.0000") and
                    line["credit_amount"] in (amount, "0.0000") for line in lines),
                "journal exact monetary strings changed")
        accounts = self.client.read("core", "accounts", limit=100)["items"]
        balances = {row["account_number"]: row["balance"] for row in accounts}
        require(balances["9200"] == amount and balances["9100"] == "-" + amount,
                "account balances do not reflect the exact single posting")
        # Recovery intentionally returns an unknown/ambiguous envelope for
        # both missing and out-of-scope commands, rather than a receipt.
        hidden = self.other.get("/api/v2/finance/outcomes/by-id/" + command)
        require(hidden.get("found") is False and hidden.get("status") == "unknown_or_ambiguous"
                and "receipt" not in hidden, "another tenant recovered a command receipt")
        return {"book_id": self.client.book, "journal_id": journal_id, "command_id": command,
                "amount": amount, "lines": len(lines), "idempotency_conflict": 409}

    def media(self):
        content = ("Synthetic Ledger Studio bytes " + self.key + "\nUSD 12.3400\n").encode()
        checksum = hashlib.sha256(content).hexdigest()
        uploaded = self.client.post("/api/v1/media", content, headers={
            "Content-Type": "text/plain", "x-filename": self.key + ".txt"})["object"]
        self.media_id = uploaded["id"]
        require(uploaded["checksum_sha256"] == checksum and uploaded["size_bytes"] == len(content),
                "media checksum/length differs from uploaded bytes")
        require(any(row["id"] == self.media_id for row in
                    self.client.get("/api/v1/media?include_count=true")["objects"]),
                "uploaded media is absent from real listing")
        data, headers = self.client.get("/api/v1/media/" + self.media_id + "/download", raw=True)
        require(data == content and hashlib.sha256(data).hexdigest() == checksum,
                "download did not roundtrip exact bytes")
        require(headers.get("content-type", "").startswith("text/plain"), "download MIME differs")
        # The media perimeter deliberately maps tenant-scoped registry misses
        # to403 (Req6.2), indistinguishable from an unknown object ID.
        self.other.get("/api/v1/media/" + self.media_id + "/download", status=403)
        require(not any(row["id"] == self.media_id for row in self.other.get("/api/v1/media")["objects"]),
                "other tenant can list uploaded media")
        return {"media_id": self.media_id, "sha256": checksum, "bytes": len(content),
                "cross_tenant_download": 403}

    def extraction(self):
        require(hasattr(self, "media_id"), "media prerequisite failed")
        capabilities = self.client.get("/api/v1/media/extraction-capabilities")
        require(capabilities["available"] is True and capabilities["pdf_text"] is True,
                "current runtime must advertise embedded PDF text extraction")
        self.public.get("/api/v1/media/extraction-capabilities", status=401)
        body = self.client.post("/api/v1/media/" + self.media_id + "/extract", status=415)
        require(body["error"]["code"] == "UNSUPPORTED_MEDIA_TYPE", "unsupported extraction code differs")
        details = {"status": 415, "code": "UNSUPPORTED_MEDIA_TYPE", "capabilities": capabilities}
        if not capabilities["image_ocr"]:
            # A complete synthetic PNG reaches the explicit unavailable-OCR
            # boundary without borrowing a personal image or document.
            png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
            image = self.client.post("/api/v1/media", png, headers={
                "Content-Type": "image/png", "x-filename": self.key + ".png"})["object"]
            unavailable = self.client.post("/api/v1/media/" + image["id"] + "/extract", status=503)
            require(unavailable["error"]["code"] == "OCR_MODELS_UNAVAILABLE",
                    "non-OCR runtime did not return actionable unavailable code")
            details["unavailable_image_ocr"] = 503
        else:
            details["image_ocr"] = "available; image-content accuracy is a separate gate"
        return details

    def pdf_extraction(self):
        # Repository-owned, generated test document: Acme Supplies INV-104.
        # Its expected literals are shared with the canonical API contract test.
        fixture = pathlib.Path(__file__).resolve().parents[1] / "apps/core/tests/fixtures/documents/invoice.pdf"
        content = fixture.read_bytes()
        media = self.client.post("/api/v1/media", content, headers={
            "Content-Type": "application/pdf", "x-filename": self.key + "-invoice.pdf"})["object"]
        require(media["checksum_sha256"] == hashlib.sha256(content).hexdigest(),
                "PDF upload checksum differs")
        registration = self.client.command("evidence.register", self.key + "-pdf-evidence", {
            "document_type": "SUPPLIER_BILL", "origin_channel": "WEB", "retention_class": "STANDARD",
            "book_id": self.client.book, "source_media_object_id": media["id"],
            "source_bucket": media["bucket"], "source_object_key": media["object_key"],
            "checksum_sha256": media["checksum_sha256"], "encryption_status": "UNENCRYPTED",
            "size_bytes": media["size_bytes"], "version_media_object_id": media["id"], "detail": {}})
        require(registration["receipt"]["state"] == "SUCCEEDED", "PDF evidence registration failed")
        evidence = registration["receipt"]["result"]["evidence_id"]
        journals_before = self.client.read("core", "journals", limit=100)["items"]
        payload = {"evidence_id": evidence, "assist_with_ai": False}
        started = self.client.command("evidence.extract", self.key + "-extract", payload)
        job = started["receipt"]["result"]["job_id"]
        repeat = self.client.command("evidence.extract", self.key + "-extract-reconnect", payload)
        require(repeat["receipt"]["result"]["job_id"] == job,
                "reconnect created duplicate extraction work")
        print("EXTRACTION_WAIT " + json.dumps({"tenant_id": self.client.tenant,
              "entity_id": self.client.entity, "job_id": job}), flush=True)
        deadline = time.monotonic() + self.args.worker_timeout
        while True:
            status = self.client.read("evidence", "extraction_status", job_id=job)
            if status["state"] == "SUCCEEDED":
                break
            require(status["state"] not in ("DEAD", "CANCELLED"),
                    "durable extraction failed: " + json.dumps(safe(status)))
            require(time.monotonic() < deadline,
                    "document worker did not finish within deadline: " + json.dumps(safe(status)))
            time.sleep(0.5)
        require(status["assist_with_ai"] is False and status["evidence_id"] == evidence,
                "worker changed opt-in or evidence binding")
        run_id = status["run_id"]
        original = self.client.read("evidence", "get_extraction_run", run_id=run_id)
        fields = original["extracted_fields"]
        require("INV-104" in fields["text"], "real parser did not recover invoice reference")
        require(fields["suggestions"]["declared_total"] == "1250.5000" and
                fields["suggestions"]["vendor_name"] == "Acme Supplies",
                "local extraction suggestions lost literal source facts")
        require(fields["pages"][0]["page"] == 1 and original["source_refs"][0]["page"] == 1,
                "worker lost one-based source provenance")
        require(original["evidence_version_id"] == status["evidence_version_id"],
                "worker output is not pinned to the job's immutable evidence version")
        corrections = {"declared_total": "9007199254740.1234", "memo": "Synthetic exact human correction"}
        review_body = {"run_id": run_id, "decision": "CORRECTED", "corrected_fields": corrections}
        review = self.client.command("extraction.review", self.key + "-review", review_body)
        require(review["receipt"]["state"] == "SUCCEEDED", "human extraction review failed")
        replay = self.client.command("extraction.review", self.key + "-review", review_body)
        require(replay["replayed"] is True, "review retry did not retain its command")
        fresh = Client(self.args.base, token=self.token(self.client.tenant), tenant=self.client.tenant,
                       entity=self.client.entity, book=self.client.book)
        reviewed = fresh.read("evidence", "get_extraction_run", run_id=run_id)
        require(reviewed["extracted_fields"] == fields, "review overwrote original parser output")
        require(reviewed["corrected_fields"] == corrections and reviewed["review_decision"] == "CORRECTED",
                "exact human corrections did not persist")
        require(fresh.read("core", "journals", limit=100)["items"] == journals_before,
                "advisory extraction/review posted accounting without confirmation")
        self.other.get("/api/v2/finance/reads/evidence/extraction_status?job_id=" + job, status=404)
        self.other.get("/api/v2/finance/reads/evidence/get_extraction_run?run_id=" + run_id, status=404)
        self.review_body = review_body
        return {"media_id": media["id"], "evidence_id": evidence, "job_id": job, "run_id": run_id,
                "worker_state": status["state"], "source_pages": len(fields["pages"]),
                "ai_assistance": False, "original_total": "1250.5000", "corrected_total": corrections["declared_total"]}

    def review_conflict(self):
        require(hasattr(self, "review_body"), "PDF extraction/review prerequisite failed")
        changed = dict(self.review_body, corrected_fields={"declared_total": "1.0000"})
        result = self.client.command("extraction.review", self.key + "-review", changed, status=409)
        require(result["error"]["code"] == "IDEMPOTENCY_CONFLICT",
                "same-key changed human corrections did not conflict")
        return {"changed_review_payload": 409}

    def settle(self, run_id):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            run = self.client.get("/api/v1/copilot/runs/" + run_id)["run"]
            if run["status"] in ("completed", "failed", "cancelled", "awaiting_approval"):
                return run
            time.sleep(0.1)
        raise Failure("Copilot did not settle within 30 seconds")

    def sse(self, run_id, after=0):
        data, head = self.client.get("/api/v1/copilot/runs/" + run_id + "/events?stream=sse",
                                    headers={"Accept": "text/event-stream", "Last-Event-ID": str(after)},
                                    raw=True)
        require(head.get("content-type", "").startswith("text/event-stream"), "events did not use SSE")
        events = []
        for block in data.decode().replace("\r\n", "\n").split("\n\n"):
            fields = {}
            for line in block.splitlines():
                if line and not line.startswith(":") and ":" in line:
                    name, value = line.split(":", 1)
                    fields[name] = value.lstrip()
            if "id" in fields:
                events.append({"sequence": int(fields["id"]), "event_type": fields["event"],
                               "data": json.loads(fields["data"])})
        return events

    def copilot(self):
        catalog = self.client.get("/api/v1/copilot/models")
        require(any(model["model_id"] == self.args.model and model["available"]
                    for model in catalog["models"]), "synthetic provider model is unavailable")
        conversation = self.client.post("/api/v1/copilot/conversations",
                                        {"title": self.key}, status=201)["conversation"]["id"]
        path = "/api/v1/copilot/conversations/" + conversation + "/runs"
        body = {"message": self.args.read_message, "mode": "analyze", "model_id": self.args.model,
                "idempotency_key": self.key + "-run"}
        run_id = self.client.post(path, body, status=202)["run"]["id"]
        require(self.client.post(path, body, status=202)["run"]["id"] == run_id,
                "Copilot retry created another run")
        run = self.settle(run_id)
        require(run["status"] == "completed", "Copilot failed: " + json.dumps(safe(run)))
        events = self.client.get("/api/v1/copilot/runs/" + run_id + "/events")["events"]
        kinds = [event["event_type"] for event in events]
        require("tool.completed" in kinds and kinds.count("run.completed") == 1,
                "Copilot did not persist a tool result and exactly one completion")
        first = self.sse(run_id)
        require([row["sequence"] for row in first] == [row["sequence"] for row in events],
                "SSE replay does not match durable event sequence")
        pivot = first[len(first) // 2]["sequence"]
        resumed = self.sse(run_id, pivot)
        require([row["sequence"] for row in resumed] ==
                [row["sequence"] for row in first if row["sequence"] > pivot],
                "Last-Event-ID replay duplicated/lost an event")
        fresh = Client(self.args.base, token=self.token(self.client.tenant), tenant=self.client.tenant)
        history = fresh.get("/api/v1/copilot/conversations/" + conversation)["messages"]
        users = [row for row in history if row["role"] == "user"]
        require(len(users) == 1, "idempotent run duplicated initiating messages")
        require(any(row["role"] == "tool" for row in history), "tool result missing from persisted history")
        self.other.get("/api/v1/copilot/runs/" + run_id, status=404)
        self.conversation_id = conversation
        return {"run_id": run_id, "conversation_id": conversation, "events": len(events),
                "SSE_reconnect_events": len(resumed), "inference": "deterministic loopback simulation"}

    def cancel(self):
        conversation = self.client.post("/api/v1/copilot/conversations",
                                        {"title": self.key + " cancellation"}, status=201)["conversation"]["id"]
        marker = self.key + "-hold"
        body = {"message": "ledger-e2e:hold:" + marker, "mode": "analyze", "model_id": self.args.model,
                "idempotency_key": self.key + "-cancel"}
        run_id = self.client.post("/api/v1/copilot/conversations/" + conversation + "/runs",
                                  body, status=202)["run"]["id"]
        deadline = time.monotonic() + 10
        while marker not in self.provider.get("/__test__/state")["seen_hold"]:
            require(time.monotonic() < deadline, "provider did not observe the held inference")
            time.sleep(0.1)
        try:
            cancelled = self.client.post("/api/v1/copilot/runs/" + run_id + "/cancel")
            require(cancelled["run"]["status"] == "cancelled", "held inference did not cancel")
        finally:
            self.provider.post("/__test__/release/" + marker)
        # Give the held completion time to return through the real transport;
        # durable cancellation must continue to win before tool dispatch.
        time.sleep(1)
        require(self.settle(run_id)["status"] == "cancelled", "released inference overrode cancellation")
        events = self.client.get("/api/v1/copilot/runs/" + run_id + "/events")["events"]
        require(sum(row["event_type"] == "run.cancelled" for row in events) == 1,
                "cancel terminal event missing or duplicated")
        require(not any(row["event_type"] in ("tool.completed", "tool.approval_required", "run.completed")
                        for row in events), "cancelled run dispatched an action")
        return {"run_id": run_id, "status": "cancelled",
                "provider_observed_before_cancel": True, "released_after_cancel": True}

    def provider_failure(self):
        conversation = self.client.post("/api/v1/copilot/conversations",
                                        {"title": self.key + " failure recovery"}, status=201)["conversation"]["id"]
        path = "/api/v1/copilot/conversations/" + conversation + "/runs"
        marker = self.key + "-failure"
        body = {"message": "ledger-e2e:fail-once:" + marker, "mode": "analyze",
                "model_id": self.args.model, "idempotency_key": self.key + "-failed-run"}
        run_id = self.client.post(path, body, status=202)["run"]["id"]
        failed = self.settle(run_id)
        require(failed["status"] == "failed" and failed["error"]["code"] == "provider_unavailable",
                "controlled provider 503 did not persist a provider_unavailable failure")
        require(self.client.post(path, body, status=202)["run"]["id"] == run_id,
                "retrying failed run identity created a duplicate")
        require(marker in self.provider.get("/__test__/state")["failed_once"],
                "controlled provider failure was not observed")
        body["idempotency_key"] = self.key + "-recovery-run"
        recovery = self.client.post(path, body, status=202)["run"]["id"]
        require(recovery != run_id and self.settle(recovery)["status"] == "completed",
                "explicit new run did not recover after transient provider failure")
        return {"failed_run": run_id, "recovery_run": recovery,
                "failure_code": "provider_unavailable", "same_key_preserved_failed_run": True}

    def run(self):
        if self.check("fresh HTTP company provisioning and authoritative dev token", self.setup):
            self.check("auth, tenant selection and scope denials", self.auth)
            self.check("preferences persistence and stale-version conflict", self.preferences)
            self.check("accounts, exact journal, idempotency and outcome recovery", self.accounting)
            self.check("invoice issue, partial receipts, allocations, excess and GL tie-out", self.money_in)
            self.check("media byte/checksum/list/download and tenant isolation", self.media)
            self.check("unsupported extraction boundary", self.extraction)
            self.check("PDF upload, durable worker extraction and exact immutable review", self.pdf_extraction)
            self.check("review correction idempotency conflict", self.review_conflict)
            self.check("real-worker bank import and receipt reconciliation", self.bank_import_and_match)
            if self.args.model:
                self.check("durable Copilot tool dispatch, retry, SSE and persisted history", self.copilot)
                if self.args.provider_controls:
                    self.check("durable Copilot cancellation", self.cancel)
                    self.check("provider failure persistence and explicit recovery", self.provider_failure)
                else:
                    self.blocked("durable Copilot cancellation", "No held-provider scenario configured")
            else:
                self.blocked("durable Copilot", "Pass --model only for a configured synthetic loopback provider")
        self.report["finished_at"] = dt.datetime.now(dt.timezone.utc).isoformat()
        counts = {state: sum(item["status"] == state for item in self.report["checks"])
                  for state in ("PASS", "FAIL", "BLOCKED")}
        self.report["counts"] = counts
        self.report["result"] = "FAIL" if counts["FAIL"] else "BLOCKED" if counts["BLOCKED"] else "PASS"
        output = pathlib.Path(self.args.output)
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps(self.report, indent=2) + "\n")
        print(json.dumps({"result": self.report["result"], "counts": counts, "report": str(output)}))
        return 1 if counts["FAIL"] else 2 if counts["BLOCKED"] else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default="http://127.0.0.1:8000")
    parser.add_argument("--output", default="/tmp/ledger-studio-backend-e2e.json")
    parser.add_argument("--worker-timeout", type=float, default=90,
                        help="Seconds to wait for the separately managed real extraction worker")
    parser.add_argument("--model", help="Configured synthetic provider model; never a live credential")
    parser.add_argument("--read-message", default="ledger-e2e:tool")
    parser.add_argument("--provider-base", default="http://127.0.0.1:18081")
    parser.add_argument("--provider-controls", action="store_true",
                        help="Exercise hold/release/fail-once controls of ledger-studio-provider.py")
    args = parser.parse_args()
    parsed = urllib.parse.urlparse(args.base)
    require(parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "localhost", "::1")
            and not parsed.username and not parsed.password, "Only a loopback HTTP backend is allowed")
    provider = urllib.parse.urlparse(args.provider_base)
    require(provider.scheme == "http" and provider.hostname in ("127.0.0.1", "localhost", "::1")
            and not provider.username and not provider.password, "Only a loopback synthetic provider is allowed")
    return Suite(args).run()


if __name__ == "__main__":
    raise SystemExit(main())
