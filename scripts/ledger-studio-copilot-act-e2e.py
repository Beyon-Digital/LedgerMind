#!/usr/bin/env python3
"""Real HTTP Copilot Act approval checks with synthetic, loopback inference.

Requires a running source core and ledger-studio-provider.py with Act markers.
Starts no services and seeds no SQL. All company/run/approval/journal actions
use the real public HTTP surface; development bearer values stay in memory.
"""

import argparse
import importlib.util
import json
import pathlib
import time
import urllib.parse
from decimal import Decimal


SPEC = importlib.util.spec_from_file_location(
    "ledger_studio_backend_e2e", pathlib.Path(__file__).with_name("ledger-studio-backend-e2e.py")
)
backend = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(backend)
Client, require = backend.Client, backend.require


class ActSuite(backend.Suite):
    def __init__(self, args):
        super().__init__(args)
        self.report["mode"] = "real core/PostgreSQL/HTTP Act approval; synthetic loopback model"
        self.report["limitations"] = [
            "No live inference, payment provider, production OAuth/OTP, or deployment",
            "No browser/native UI proof; this harness exercises the HTTP perimeter",
            "No crash/restart or concurrent approval proof; duplicate approval is sequential",
            "Manual journal tool only; other mutation tools remain separate acceptance cases",
        ]

    def setup(self):
        require(self.public.get("/health") == {"status": "ok"}, "core health differs")
        self.client = self.provision("act-approvals")
        books = self.client.read("core", "books")["items"]
        primary = [book for book in books if book["kind"] == "PRIMARY" and book["lifecycle"] == "ACTIVE"]
        require(len(primary) == 1, "fresh company must expose exactly one active PRIMARY book")
        self.client.book = primary[0]["id"]
        accounts = self.client.read("core", "accounts", limit=100)["items"]
        require({"1000", "4000"}.issubset({row["account_number"] for row in accounts}),
                "normal provisioning did not seed journal fixture accounts")
        catalog = self.client.get("/api/v1/copilot/models")["models"]
        require(any(row["model_id"] == self.args.model and row["available"] for row in catalog),
                "synthetic provider model unavailable")
        self.report["synthetic_tenant_id"] = self.client.tenant
        return {"tenant_id": self.client.tenant, "entity_id": self.client.entity, "book_id": self.client.book}

    def journals(self):
        return self.client.read("core", "journals", limit=100)["items"]

    def events(self, run):
        return self.client.get("/api/v1/copilot/runs/" + run + "/events")["events"]

    def wait(self, run_id, expected):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            run = self.client.get("/api/v1/copilot/runs/" + run_id)["run"]
            if run["status"] in expected:
                return run
            require(run["status"] not in ("failed", "cancelled", "completed"),
                    "Act run reached unexpected state: " + json.dumps(backend.safe(run)))
            time.sleep(0.1)
        raise backend.Failure("Act run did not reach " + ",".join(expected) + " within30s")

    def proposal(self, suffix):
        before = self.journals()
        marker = "ledger-e2e:act:" + self.key + "-" + suffix
        conversation = self.client.post("/api/v1/copilot/conversations", {
            "title": "Synthetic Act " + suffix}, status=201)["conversation"]["id"]
        body = {"message": marker, "mode": "act", "model_id": self.args.model,
                "idempotency_key": self.key + "-" + suffix}
        path = "/api/v1/copilot/conversations/" + conversation + "/runs"
        run = self.client.post(path, body, status=202)["run"]["id"]
        retry = self.client.post(path, body, status=202)["run"]["id"]
        require(run == retry, "Act start retry created a second run")
        self.wait(run, {"awaiting_approval"})
        events = self.events(run)
        proposals = [row for row in events if row["event_type"] == "tool.approval_required"]
        require(len(proposals) == 1, "Act run must persist exactly one approval-required event")
        require(proposals[0]["data"]["tool"] == "submit_journal_entry",
                "provider did not request the advertised manual journal mutation")
        proposal = proposals[0]["data"]["proposal_id"]
        history = self.client.get("/api/v1/copilot/conversations/" + conversation)["messages"]
        calls = [row for row in history if row["content"].get("type") == "tool_call"]
        require(len(calls) == 1 and calls[0]["content"]["name"] == "submit_journal_entry",
                "pending journal tool call was not persisted once")
        require(calls[0]["content"]["arguments"]["description"] == marker,
                "proposal is not bound to this synthetic scenario")
        require(self.journals() == before, "Copilot mutated the ledger before human approval")
        return {"run_id": run, "conversation_id": conversation, "proposal_id": proposal,
                "tool_call_id": proposals[0]["data"]["tool_call_id"], "marker": marker, "before": before}

    def approve(self):
        scenario = self.proposal("approve")
        path = "/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/approve"
        approved = self.client.post(path)
        require(approved["run_id"] == scenario["run_id"], "approval resumed a different run")
        self.client.post(path, status=409)
        self.wait(scenario["run_id"], {"completed"})
        rows = self.journals()
        matching = [row for row in rows if row["description"] == scenario["marker"]]
        require(len(rows) == len(scenario["before"]) + 1 and len(matching) == 1,
                "approved Act journal did not post exactly once")
        journal = matching[0]
        lines = self.client.read("posting", "journal_lines", journal_id=journal["id"])["items"]
        require(len(lines) == 2 and
                sum((Decimal(row["debit_amount"]) for row in lines), Decimal(0)) == Decimal("10.0000") and
                sum((Decimal(row["credit_amount"]) for row in lines), Decimal(0)) == Decimal("10.0000"),
                "approved journal did not preserve exact balanced money")
        require(all(row["debit_amount"] in ("10.0000", "0.0000") and
                    row["credit_amount"] in ("10.0000", "0.0000") for row in lines),
                "approved journal wire values are not exact monetary strings")
        receipt = self.client.get("/api/v2/finance/outcomes/by-id/" + journal["command_id"])["receipt"]
        require(receipt["operation"] == "journal.post" and receipt["state"] == "SUCCEEDED" and
                isinstance(receipt["claim_id"], str) and len(receipt["payload_digest"]) == 64,
                "Act effect lacks the canonical successful journal receipt/claim")
        history = self.client.get("/api/v1/copilot/conversations/" + scenario["conversation_id"])["messages"]
        # Approval continuations persist the provider/tool call identity;
        # unlike inline reads, they need not repeat the tool's name.
        results = [row["content"]["result"] for row in history if row["role"] == "tool" and
                   row["content"].get("tool_call_id") == scenario["tool_call_id"]]
        require(len(results) == 1 and results[0]["submitted"] is True and
                results[0]["authorization_denied"] is False and results[0]["status"]["success"] is True,
                "model continuation did not receive the real successful journal result exactly once")
        executed = [row for row in self.events(scenario["run_id"])
                    if row["event_type"] == "proposal.executed"]
        require(len(executed) == 1 and executed[0]["data"]["proposal_id"] == scenario["proposal_id"] and
                executed[0]["data"]["execution_id"] == scenario["proposal_id"],
                "proposal execution identity or event count differs")
        return {"run_id": scenario["run_id"], "proposal_id": scenario["proposal_id"],
                "journal_id": journal["id"], "command_id": journal["command_id"],
                "amount": "10.0000", "second_approval": 409, "tool_results": len(results)}

    def reject(self):
        scenario = self.proposal("reject")
        self.client.post("/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/reject")
        self.wait(scenario["run_id"], {"completed"})
        self.client.post("/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/approve", status=409)
        require(self.journals() == scenario["before"], "rejected Act proposal changed accounting")
        events = self.events(scenario["run_id"])
        require(sum(row["event_type"] == "proposal.rejected" for row in events) == 1 and
                not any(row["event_type"] == "proposal.executed" for row in events),
                "rejected proposal produced execution evidence")
        return {"run_id": scenario["run_id"], "proposal_id": scenario["proposal_id"], "journal_delta": 0}

    def cancel_parked(self):
        scenario = self.proposal("cancel")
        cancelled = self.client.post("/api/v1/copilot/runs/" + scenario["run_id"] + "/cancel")
        require(cancelled["run"]["status"] == "cancelled", "pending Act run did not cancel")
        self.client.post("/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/approve", status=409)
        require(self.journals() == scenario["before"], "cancelled Act proposal changed accounting")
        require(not any(row["event_type"] == "proposal.executed" for row in self.events(scenario["run_id"])),
                "cancelled proposal emitted successful execution")
        return {"run_id": scenario["run_id"], "proposal_id": scenario["proposal_id"], "journal_delta": 0}

    def missing_copilot_scope(self):
        scenario = self.proposal("missing-copilot-scope")
        restricted = Client(self.args.base, self.token(self.client.tenant, ["ledger:read", "ledger:write"]),
                            self.client.tenant, self.client.entity, self.client.book)
        restricted.post("/api/v1/copilot/conversations/" + scenario["conversation_id"] + "/runs", {
            "message": "ledger-e2e:act:" + self.key + "-denied-start", "mode": "act",
            "model_id": self.args.model, "idempotency_key": self.key + "-denied-start"}, status=403)
        restricted.post("/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/approve", status=403)
        require(self.client.get("/api/v1/copilot/runs/" + scenario["run_id"])["run"]["status"] == "awaiting_approval",
                "missing copilot scope consumed a pending proposal")
        require(self.journals() == scenario["before"], "unauthorized Copilot request wrote accounting")
        self.client.post("/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/reject")
        self.wait(scenario["run_id"], {"completed"})
        return {"run_start": 403, "approval": 403, "pending_identity_preserved": True, "journal_delta": 0}

    def missing_ledger_scope(self):
        scenario = self.proposal("missing-ledger-scope")
        restricted = Client(self.args.base, self.token(self.client.tenant, ["copilot:write", "ledger:read"]),
                            self.client.tenant, self.client.entity, self.client.book)
        restricted.post("/api/v1/copilot/proposals/" + scenario["proposal_id"] + "/approve", status=403)
        self.wait(scenario["run_id"], {"completed"})
        require(self.journals() == scenario["before"], "approval without ledger authority wrote accounting")
        require(not any(row["event_type"] == "proposal.executed" for row in self.events(scenario["run_id"])),
                "denied ledger authority emitted successful execution")
        return {"approval": 403, "ledger_scope_rechecked": True, "journal_delta": 0}

    def run(self):
        if self.check("fresh synthetic company, primary book and seeded accounts", self.setup):
            self.check("Act approval posts one canonical exact journal and duplicate approval conflicts", self.approve)
            self.check("Act rejection preserves the ledger", self.reject)
            self.check("Act cancellation prevents later approval and preserves the ledger", self.cancel_parked)
            self.check("missing copilot scope blocks start and approval without consuming proposal", self.missing_copilot_scope)
            self.check("missing ledger write scope blocks approval execution", self.missing_ledger_scope)
        self.report["counts"] = {state: sum(row["status"] == state for row in self.report["checks"])
                                 for state in ("PASS", "FAIL", "BLOCKED")}
        self.report["result"] = "FAIL" if self.report["counts"]["FAIL"] else "PASS"
        output = pathlib.Path(self.args.output)
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps(self.report, indent=2) + "\n")
        print(json.dumps({"result": self.report["result"], "counts": self.report["counts"], "report": str(output)}))
        return int(self.report["result"] != "PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default="http://127.0.0.1:8000")
    parser.add_argument("--provider-base", default="http://127.0.0.1:18081")
    parser.add_argument("--model", default="synthetic-e2e")
    parser.add_argument("--output", default="/tmp/ledger-studio-copilot-act-e2e.json")
    args = parser.parse_args()
    parsed = urllib.parse.urlparse(args.base)
    require(parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "localhost", "::1")
            and not parsed.username and not parsed.password, "Only a loopback HTTP backend is allowed")
    return ActSuite(args).run()


if __name__ == "__main__":
    raise SystemExit(main())
