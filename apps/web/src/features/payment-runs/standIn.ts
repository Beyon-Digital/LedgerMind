//! A stand-in for the payment run routes, answered the way the server is
//! specified to (`.kiro/specs/payment-runs/`). It keeps runs in memory, checks
//! versions and never answers with an account number. Not shipped: only tests
//! import it.

import {
  sumMoney,
  type PaymentRun,
  type PaymentRunCandidate,
  type PaymentRunGroup,
  type PaymentRunLine,
  type WaitingPayment,
} from "@finops/api-client";

import { json } from "../firm/standIn";
import type { Call } from "../lists/testTransport";

const data = (value: unknown) => json({ ok: true, data: value });
const done = (result: Record<string, unknown>) =>
  json({ ok: true, receipt: { state: "SUCCEEDED", result }, effects: [] });

const plain = (amounts: string[]) => sumMoney(amounts).replaceAll(",", "");

export const candidate = (over: Partial<PaymentRunCandidate> = {}): PaymentRunCandidate => ({
  intent_id: "i-1",
  party_id: "v-1",
  party_name: "Dune Logistics",
  amount: "4200.5000",
  currency: "INR",
  pay_date: "2026-12-28",
  payee_account: "****9911",
  payee_name: "Dune Logistics",
  payee_name_differs: false,
  bills: "B-104",
  approval_expires_at: null,
  problem: null,
  ...over,
});

const vendorsOf = (rows: { party_id: string; party_name: string; amount: string }[]) =>
  [...new Set(rows.map((row) => row.party_id))].map((party_id) => {
    const own = rows.filter((row) => row.party_id === party_id);
    return {
      party_id,
      party_name: own[0]!.party_name,
      count: own.length,
      total: plain(own.map((row) => row.amount)),
    };
  });

export function group(intents: PaymentRunCandidate[]): PaymentRunGroup {
  const ready = intents.filter((intent) => intent.problem === null);
  return {
    pay_date: "2026-12-28",
    bank_account_id: "bank-1",
    bank_account_name: "ICICI Current",
    currency: "INR",
    book_id: "book-1",
    count: ready.length,
    total: plain(ready.map((intent) => intent.amount)),
    vendors: vendorsOf(ready),
    intents,
  };
}

const settle = (run: PaymentRun): PaymentRun => {
  const live = run.lines.filter((line) => line.state !== "REMOVED");
  run.line_count = live.length;
  run.control_total = plain(live.map((line) => line.amount));
  run.vendors = vendorsOf(live);
  run.paid_count = live.filter((line) => line.state === "PAID").length;
  run.returned_count = live.filter((line) => line.state === "RETURNED").length;
  run.row_version += 1;
  return run;
};

export function runOf(intents: PaymentRunCandidate[], over: Partial<PaymentRun> = {}): PaymentRun {
  const lines = intents.map(
    (intent, index): PaymentRunLine => ({
      line_id: `line-${index + 1}`,
      intent_id: intent.intent_id,
      party_id: intent.party_id,
      party_name: intent.party_name,
      payee_account: intent.payee_account,
      payee_name: intent.payee_name,
      payee_name_differs: intent.payee_name_differs,
      amount: intent.amount,
      method: "NEFT",
      payment_reference: `LM000000000000000${index + 1}`,
      state: "INCLUDED",
      return_reason: null,
      payment_id: null,
      bank_line_id: null,
      bills: intent.bills,
      row_version: 1,
    }),
  );
  return settle({
    run_id: "run-1",
    status: "DRAFT",
    format: "IN_NEFT_RTGS_CSV",
    pay_date: "2026-12-28",
    currency: "INR",
    line_count: 0,
    control_total: "0.0000",
    bank_account_id: "bank-1",
    bank_account_name: "ICICI Current",
    bank_details_stored: true,
    book_id: "book-1",
    file_name: null,
    file_sha256: null,
    created_by_id: "u1",
    created_at: "2026-12-25T06:00:00Z",
    exported_by_id: null,
    exported_at: null,
    ended_at: null,
    row_version: 0,
    paid_count: 0,
    returned_count: 0,
    vendors: [],
    lines,
    ...over,
  });
}

export interface RunWorld {
  groups: PaymentRunGroup[];
  runs: PaymentRun[];
  waiting?: WaitingPayment[];
  /** Reasons an export refuses, by line id. */
  refuse: Record<string, string>;
}

const copy = <T>(value: T): T => structuredClone(value);
const refusal = (code: string, reason: string, status = 403) =>
  json({ error: { code, message: reason } }, status);

/** The answer to a payment run call, or nothing when it is not one. */
export function respondRuns(world: RunWorld, call: Call): Response | undefined {
  const payload = call.body?.payload ?? {};
  switch (call.name) {
    case "payments/run_candidates":
      return data({ groups: copy(world.groups) });
    case "payments/list_waiting":
      return data({ items: copy(world.waiting ?? []), next_cursor: null });
    case "payments/list_runs":
      return data({ items: copy(world.runs) });
    case "payments/get_run": {
      const run = world.runs.find((r) => r.run_id === call.url.searchParams.get("run_id"));
      return run ? data(copy(run)) : refusal("RESOURCE_NOT_FOUND", "payment_run", 404);
    }
    case "payments.run.create": {
      const ids = payload.intent_ids as string[];
      const chosen = world.groups
        .flatMap((g) => g.intents)
        .filter((i) => ids.includes(i.intent_id));
      const run = runOf(chosen, { run_id: `run-${world.runs.length + 1}` });
      world.runs.push(run);
      return done(copy(run) as unknown as Record<string, unknown>);
    }
    case "banking.account.store_details":
      world.runs.forEach((run) => {
        run.bank_details_stored = true;
      });
      return done({ bank_account_id: payload.bank_account_id, account_display: "****6789" });
  }
  if (!call.name.startsWith("payments.run.")) return undefined;
  const run = world.runs.find(
    (r) => r.run_id === payload.run_id || r.lines.some((line) => line.line_id === payload.line_id),
  );
  if (!run) return refusal("RESOURCE_NOT_FOUND", "payment_run", 404);
  if (payload.expected_version !== undefined && payload.expected_version !== run.row_version) {
    return refusal("VERSION_CONFLICT", "payment_runs", 409);
  }
  const line = run.lines.find((l) => l.line_id === payload.line_id);
  switch (call.name) {
    case "payments.run.remove_line":
      line!.state = "REMOVED";
      delete world.refuse[line!.line_id];
      break;
    case "payments.run.cancel":
      run.status = "CANCELLED";
      break;
    case "payments.run.export": {
      const refused = run.lines.filter((l) => l.state === "INCLUDED" && world.refuse[l.line_id]);
      if (refused.length > 0) {
        const named = refused.map((l) => `${l.line_id}:${world.refuse[l.line_id]}`).join(";");
        return refusal("FORBIDDEN", `lines_not_exportable:${named}`);
      }
      run.status = "EXPORTED";
      run.file_name = "LM-2026-12-28.csv";
      run.exported_at = "2026-12-25T07:00:00Z";
      run.lines.filter((l) => l.state === "INCLUDED").forEach((l) => (l.state = "IN_FILE"));
      break;
    }
    case "payments.run.mark_returned":
      line!.state = "RETURNED";
      line!.return_reason = String(payload.reason);
      break;
    case "payments.run.download":
      return new Response("the file", {
        status: 200,
        headers: {
          "content-type": "text/csv",
          "content-disposition": `attachment; filename="${run.file_name}"`,
          "x-file-sha256": "aa",
        },
      });
  }
  return done(copy(settle(run)) as unknown as Record<string, unknown>);
}
