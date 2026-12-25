//! A stand-in for paying a vendor, from prepare to its end, under the server's
//! own rules (`settlements/intents.rs`, `payment_runs/store.rs`). Which approved
//! payments a run may take is read out of `store.rs` itself, so a screen that
//! prepares something no run would take fails here. Not shipped.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { data, done, json, page, type Call } from "../lists/testTransport";
import { candidate, group, respondRuns, type RunWorld } from "../payment-runs/standIn";
import type { PaymentProblem } from "@finops/api-client";

// Tests run from `apps/web`.
const STORE = readFileSync(
  resolve(process.cwd(), "../core/src/finance/payment_runs/store.rs"),
  "utf8",
);
const RULE = /WHERE i\.entity_id = \$1::uuid AND i\.lifecycle = '(\w+)' AND i\.connector = '(\w+)'/;

/** What a payment must be for a run to list it, in the server's own query. */
export function runTakes(): { lifecycle: string; connector: string } {
  const found = RULE.exec(STORE);
  if (!found) throw new Error("payment_runs/store.rs no longer says which payments a run takes");
  return { lifecycle: found[1]!, connector: found[2]! };
}

export const id = (n: number) => `${String(n).repeat(8)}-1111-4111-8111-111111111111`;
export const VENDOR = id(2);
export const ITEM = id(3);
export const PAYEE = id(4);
export const FUNDING = id(8);

interface Intent {
  intent_id: string;
  approval_id: string;
  payment_id: string | null;
  lifecycle: string;
  connector: string;
  [field: string]: unknown;
}

export interface PayWorld {
  /** The name sealed with the account; `null` when only the vendor's is known. */
  holder: string | null;
  vendor: string;
  /** Set to refuse the next command with this reason. */
  refuse: string | null;
  /** Null when the vendor has no saved account. */
  payee: { account_display: string; status: string; details_stored: boolean } | null;
  currency: string;
  intents: Intent[];
  approvals: Record<string, unknown>[];
  runs: RunWorld;
}

export const payWorld = (over: Partial<PayWorld> = {}): PayWorld => ({
  holder: null,
  vendor: "Dune Logistics",
  refuse: null,
  payee: { account_display: "****9911", status: "ACTIVE", details_stored: true },
  currency: "INR",
  intents: [],
  approvals: [],
  runs: { groups: [], runs: [], refuse: {} },
  ...over,
});

const letters = (name: string) => name.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
const refused = (reason: string) =>
  json({ error: { code: "FORBIDDEN", message: `command:settlements:${reason}` } }, 403);

/** The approved payments a run could take, as the server's query lists them. */
function candidates(world: PayWorld) {
  const rule = runTakes();
  const inRun = new Set(
    world.runs.runs.flatMap((run) =>
      run.lines
        .filter((line) => ["INCLUDED", "IN_FILE", "PAID"].includes(line.state))
        .map((line) => line.intent_id),
    ),
  );
  return world.intents
    .filter(
      (one) =>
        one.lifecycle === rule.lifecycle &&
        one.connector === rule.connector &&
        !inRun.has(one.intent_id),
    )
    .map((one) => {
      const preview = previewOf(world, one.approval_id);
      const problem: PaymentProblem | null = preview.payee_name ? null : "payee_name_not_shown";
      return candidate({
        intent_id: one.intent_id,
        party_id: VENDOR,
        party_name: world.vendor,
        payee_account: preview.payee_account as string,
        payee_name: preview.payee_name as string | null,
        payee_name_differs: preview.payee_name_differs === true,
        pay_date: String(one.value_date),
        problem,
      });
    });
}

const previewOf = (world: PayWorld, approvalId: string) =>
  world.approvals.find((one) => one.approval_id === approvalId)!.impact_preview as Record<
    string,
    unknown
  >;

const openItem = (world: PayWorld) => ({
  open_item_id: ITEM,
  party_id: VENDOR,
  document_number: "B-104",
  currency: world.currency,
  open_amount: "4200.5000",
  due_date: "2026-12-18",
  beneficiary_id: world.payee ? PAYEE : null,
  lifecycle: "OPEN",
  hold_state: "NONE",
});

/** The server's answer to a call, or nothing when it is not about payments. */
export function respondPaying(world: PayWorld, call: Call): Response | undefined {
  const payload = call.body?.payload ?? {};
  const param = (name: string) => call.url.searchParams.get(name);
  if (call.url.pathname.includes("/commands/") && world.refuse) {
    const reason = world.refuse;
    world.refuse = null;
    return refused(reason);
  }
  switch (call.name) {
    case "context/get_entity_profile":
      return data({ functional_currency: "INR" });
    case "commercial/list_contacts":
      return page([{ id: "c1", name: world.vendor, is_active: true, party_id: VENDOR }]);
    case "commercial/get_party":
      return data({ party_id: VENDOR, display_name: world.vendor });
    case "commercial/list_beneficiaries":
      return page(
        world.payee?.status === "ACTIVE"
          ? [
              {
                beneficiary_id: PAYEE,
                label: "Main account",
                currency: world.currency,
                ...world.payee,
              },
            ]
          : [],
      );
    case "payables/list_open_items":
      return page([openItem(world)]);
    case "payables/get_open_item":
      return data(openItem(world));
    case "treasury/list_cash_accounts":
      return data({
        cash_accounts: [
          { cash_account_id: "ca", cash_key: "Main bank", account_id: FUNDING, currency: "INR" },
        ],
      });
    case "banking/list_accounts":
      return page([
        {
          bank_account_id: "bank-1",
          display_name: "ICICI Current",
          currency: "INR",
          posting_role: "LEDGER",
          ledger_account_id: FUNDING,
          clearing_account_id: null,
          status: "ACTIVE",
        },
      ]);
    case "workflow/list_approvals":
      return page(world.approvals.filter((one) => one.state === param("state")));
    case "workflow/get_approval":
      return data(world.approvals.find((one) => one.approval_id === param("approval_id")));
    case "settlements/get_intent":
      return data(world.intents.find((one) => one.intent_id === param("intent_id")));
    case "settlements/get_payment": {
      const paid = world.intents.find((one) => one.payment_id === param("payment_id"));
      return data({
        method: paid?.paid_by ?? "MANUAL",
        reference: paid?.paid_reference ?? null,
        payment_id: param("payment_id"),
        party_id: VENDOR,
        book_id: "book-1",
        currency: "INR",
        amount: "4200.5000",
        accounting_date: "2026-12-28",
        channel: "SANDBOX",
        lifecycle: "RECORDED",
      });
    }
    case "payments.prepare": {
      const file = payload.connector === "LIVE";
      const paid_by = payload.paid_by ?? null;
      const paid_reference = payload.paid_reference ?? null;
      if (file && !payload.beneficiary_id) return refused("beneficiary_required");
      if (file && (paid_by || paid_reference)) return refused("paid_by_is_for_hand_payments");
      if (file && !world.payee?.details_stored) return refused("payee_details_not_in_vault");
      if (!file && !payload.beneficiary_id && !paid_by) return refused("paid_by_required");
      if (paid_by === "CHEQUE" && !paid_reference) return refused("cheque_number_required");
      const name = file ? (world.holder ?? world.vendor) : null;
      const at = world.intents.length;
      const intent_id = `${String(at + 1).repeat(8)}-2222-4222-8222-222222222222`;
      const approval_id = `${String(at + 1).repeat(8)}-3333-4333-8333-333333333333`;
      const preview = {
        payee_account: file ? world.payee!.account_display : null,
        payee_name: name,
        paid_by,
        paid_reference,
        payee_name_differs: name !== null && letters(name) !== letters(world.vendor),
        vendor_name: world.vendor,
      };
      world.intents.push({
        ...payload,
        beneficiary_id: payload.beneficiary_id ?? null,
        paid_by,
        paid_reference,
        intent_id,
        approval_id,
        payment_id: null,
        connector: String(payload.connector),
        currency: "INR",
        total: "4200.5000",
        lifecycle: "PREPARED",
      });
      world.approvals.push({
        approval_id,
        operation: "payments.release",
        source_kind: "payment_intents",
        source_id: intent_id,
        amount: "4200.5000",
        currency: "INR",
        expires_at: "2099-12-30T00:00:00Z",
        impact_preview: preview,
        state: "REQUESTED",
      });
      return done({ intent_id, approval_id, lifecycle: "PREPARED", preview });
    }
    case "payments.approve": {
      const intent = world.intents.find((one) => one.intent_id === payload.intent_id)!;
      const approve = payload.decision === "APPROVE";
      if (
        approve &&
        intent.connector === "LIVE" &&
        !previewOf(world, intent.approval_id).payee_name
      )
        return refused("payee_name_not_shown");
      intent.lifecycle = approve ? "APPROVED" : "REJECTED";
      world.approvals.find((one) => one.approval_id === intent.approval_id)!.state =
        intent.lifecycle;
      return done({ intent_id: intent.intent_id, lifecycle: intent.lifecycle });
    }
    case "payments.release": {
      const intent = world.intents.find((one) => one.intent_id === payload.intent_id)!;
      if (intent.lifecycle !== "APPROVED") return refused(`lifecycle:${intent.lifecycle}`);
      if (payload.paid_reference) {
        if (intent.paid_reference && intent.paid_reference !== payload.paid_reference)
          return refused("paid_reference_already_given");
        intent.paid_reference = payload.paid_reference;
      }
      // The server pays nothing for a file payment released on its own: it parks.
      const recorded = intent.connector === "SANDBOX";
      intent.lifecycle = recorded ? "RELEASED_SANDBOX" : "RELEASE_DISABLED";
      intent.payment_id = recorded ? id(5) : null;
      return done({ intent_id: intent.intent_id, lifecycle: intent.lifecycle });
    }
    case "payables/list_allocations_for_settlement":
      return page([]);
  }
  const able = candidates(world);
  world.runs.groups = able.length > 0 ? [{ ...group(able), pay_date: able[0]!.pay_date }] : [];
  const answer = respondRuns(world.runs, call);
  if (answer && call.name === "payments.run.export" && answer.ok) {
    const filed = world.runs.runs
      .flatMap((run) => run.lines)
      .filter((line) => line.state === "IN_FILE")
      .map((line) => line.intent_id);
    world.intents
      .filter((one) => filed.includes(one.intent_id))
      .forEach((one) => (one.lifecycle = "RELEASED_TO_FILE"));
  }
  return answer;
}
