#!/usr/bin/env python3
"""Loopback-only scripted inference fixture for real LedgerMind E2E tests.

This is simulated inference. It runs the application's real provider HTTP,
tool dispatch, durable run, and SSE paths without an external model or key.
Only synthetic test conversations should be sent to this server.
"""

import argparse
import json
import re
import threading
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Fixture:
    def __init__(self):
        self.lock = threading.Lock()
        self.requests = 0
        self.tools_advertised = 0
        self.mutation_advertised = 0
        self.tool_results = 0
        self.errors = set()
        self.holds = {}

    def snapshot(self):
        with self.lock:
            return {
                "simulated_inference": True,
                "requests": self.requests,
                "tools_advertised": self.tools_advertised,
                "mutation_advertised": self.mutation_advertised,
                "tool_results": self.tool_results,
                "seen_hold": sorted(self.holds),
                "failed_once": sorted(self.errors),
            }


fixture = Fixture()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        # Never log authorization headers, prompts, or fixture data.
        pass

    def send_json(self, status, body):
        encoded = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(encoded)))
        self.end_headers()
        try:
            self.wfile.write(encoded)
        except (BrokenPipeError, ConnectionResetError):
            pass  # Cancelling a real run can close its in-flight request.

    def do_GET(self):
        if self.path == "/__test__/state":
            self.send_json(200, fixture.snapshot())
        else:
            self.send_json(404, {"error": "unknown fixture endpoint"})

    def do_POST(self):
        if self.path.startswith("/__test__/release/"):
            key = self.path.rsplit("/", 1)[-1]
            with fixture.lock:
                event = fixture.holds.get(key)
            if event:
                event.set()
            self.send_json(200 if event else 404, {"released": bool(event)})
            return
        if self.path not in ("/v1/chat/completions", "/chat/completions"):
            self.send_json(404, {"error": "unknown fixture endpoint"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if length < 1 or length > 2_000_000:
                raise ValueError("fixture request size")
            request = json.loads(self.rfile.read(length))
            messages = request.get("messages", [])
            latest_user = next(
                (i for i in range(len(messages) - 1, -1, -1) if messages[i].get("role") == "user"),
                -1,
            )
            prompt = str(messages[latest_user].get("content", "")) if latest_user >= 0 else ""
            advertised = {
                t.get("function", {}).get("name") for t in request.get("tools", [])
            }
            tool_messages = [m for m in messages[latest_user + 1:] if m.get("role") == "tool"]
            journal_call_ids = {
                tool.get("id")
                for message in messages[latest_user + 1:]
                if message.get("role") == "assistant"
                for tool in message.get("tool_calls", [])
                if tool.get("function", {}).get("name") == "submit_journal_entry"
                and tool.get("id")
            }
            journal_results = [
                message for message in tool_messages
                if message.get("name") == "submit_journal_entry"
                or message.get("tool_call_id") in journal_call_ids
            ]
            with fixture.lock:
                fixture.requests += 1
                call = fixture.requests
                fixture.tools_advertised += int("list_accounts" in advertised)
                fixture.mutation_advertised += int("submit_journal_entry" in advertised)
                fixture.tool_results += len(tool_messages)
            failure = re.search(r"ledger-e2e:fail-once:([A-Za-z0-9_-]+)", prompt)
            if failure:
                key = failure.group(1)
                with fixture.lock:
                    fail = key not in fixture.errors
                    fixture.errors.add(key)
                if fail:
                    self.send_json(503, {"error": {"message": "Synthetic transient provider failure"}})
                    return
            hold = re.search(r"ledger-e2e:hold:([A-Za-z0-9_-]+)", prompt)
            if hold and not tool_messages:
                key = hold.group(1)
                with fixture.lock:
                    event = fixture.holds.setdefault(key, threading.Event())
                if not event.wait(90):
                    self.send_json(504, {"error": {"message": "Synthetic barrier timed out"}})
                    return
            act = re.search(r"ledger-e2e:act:([A-Za-z0-9_-]+)", prompt)
            if act and not tool_messages and "submit_journal_entry" in advertised:
                arguments = {
                    "description": act.group(0),
                    "value_date": datetime.now(timezone.utc).date().isoformat(),
                    "lines": [
                        {"account_number": "1000", "debit_amount": "10.0000", "credit_amount": "0.0000"},
                        {"account_number": "4000", "debit_amount": "0.0000", "credit_amount": "10.0000"},
                    ],
                }
                message = {
                    "role": "assistant",
                    "content": None,
                    "tool_calls": [{
                        "id": "synthetic-journal-" + str(call),
                        "type": "function",
                        "function": {"name": "submit_journal_entry", "arguments": json.dumps(arguments)},
                    }],
                }
                finish = "tool_calls"
            elif not tool_messages and "list_accounts" in advertised:
                message = {
                    "role": "assistant",
                    "content": None,
                    "tool_calls": [{
                        "id": "synthetic-tool-" + str(call),
                        "type": "function",
                        "function": {"name": "list_accounts", "arguments": "{}"},
                    }],
                }
                finish = "tool_calls"
            else:
                content = "Synthetic provider verified the real LedgerMind account tool result. No accounting changes were submitted."
                if journal_results:
                    # A tool continuation can report success, rejection or
                    # uncertainty. Receipt text must not invent an outcome.
                    content = "Synthetic provider received the real LedgerMind journal tool result after the approval decision. Check the recorded tool receipt for the accounting outcome."
                    result = journal_results[-1].get("content")
                    if isinstance(result, str):
                        try:
                            result = json.loads(result)
                        except ValueError:
                            result = None
                    if isinstance(result, dict):
                        status = result.get("status")
                        success = status.get("success") if isinstance(status, dict) else None
                        if success is True:
                            content = "Synthetic provider verified the approved LedgerMind journal tool result. The recorded result reports success."
                        elif success is False or result.get("error"):
                            content = "Synthetic provider received a LedgerMind journal tool result reporting a failed, denied or unproven outcome. Check the recorded tool receipt."
                message = {
                    "role": "assistant",
                    "content": content,
                }
                finish = "stop"
            self.send_json(200, {
                "id": "synthetic-call-" + str(call),
                "object": "chat.completion",
                "created": 1,
                "model": request.get("model", "synthetic-e2e"),
                "choices": [{"index": 0, "message": message, "finish_reason": finish}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
            })
        except (ValueError, TypeError, KeyError):
            self.send_json(400, {"error": {"message": "Invalid synthetic completion request"}})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=18081)
    args = parser.parse_args()
    print("Simulated inference fixture on loopback port " + str(args.port), flush=True)
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()
