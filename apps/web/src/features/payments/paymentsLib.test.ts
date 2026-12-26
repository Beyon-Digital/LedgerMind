import { ApiError, type PaidBy } from "@finops/api-client";
import { describe, expect, it } from "vitest";

import {
  approvePayload,
  extractUuid,
  intentStage,
  isPaymentApproval,
  parseTargets,
  preparePayload,
} from "./paymentsLib";
import { reasonWords, runRefusal } from "../payment-runs/words";
import {
  nextStep,
  payeeShown,
  stateWords,
  stepRefusal,
  HAND_REFUSALS,
  methodWords,
  paidHow,
} from "../paying/paymentWords";

describe("payments.prepare payload", () => {
  const input = {
    party_id: "p1",
    book_id: "b1",
    targets: [{ open_item_id: "o1", amount: "10.0000" }],
    funding_account_id: "fa",
    value_date: "2026-10-06",
  };

  it("keeps spec fields flat, and names the way the person chose", () => {
    const payload = preparePayload({ ...input, pay: { way: "file", beneficiary_id: "ben" } });
    expect(payload).toMatchObject({ connector: "LIVE", beneficiary_id: "ben" });
    expect(payload).not.toHaveProperty("paid_by");
    expect(payload.targets).toEqual([{ open_item_id: "o1", amount: "10.0000" }]);
    expect(payload).not.toHaveProperty("spec");
    expect(payload).not.toHaveProperty("pay");
  });

  it("names how it is paid by hand, and no payee", () => {
    const pay = (paid_by: PaidBy, paid_reference: string | null) =>
      preparePayload({ ...input, pay: { way: "self", paid_by, paid_reference } });
    expect(pay("CHEQUE", "000412")).toMatchObject({
      connector: "SANDBOX",
      paid_by: "CHEQUE",
      paid_reference: "000412",
    });
    expect(pay("CASH", null)).not.toHaveProperty("beneficiary_id");
    expect(pay("CASH", null)).not.toHaveProperty("paid_reference");
  });
});

describe("payments.approve payload", () => {
  it("emits UPPER_SNAKE decisions and a nullable reason", () => {
    expect(approvePayload("i1", "APPROVE")).toEqual({
      intent_id: "i1",
      decision: "APPROVE",
      reason: null,
    });
    expect(approvePayload("i1", "REJECT", "wrong amount")).toEqual({
      intent_id: "i1",
      decision: "REJECT",
      reason: "wrong amount",
    });
  });
});

describe("intentStage", () => {
  it("maps lifecycle to the lane stage", () => {
    expect(intentStage("PREPARED")).toBe("prepared");
    expect(intentStage("APPROVED")).toBe("approved");
    expect(intentStage("RELEASED_SANDBOX")).toBe("released");
    expect(intentStage("RELEASED_TO_FILE")).toBe("filed");
    expect(intentStage("PAID")).toBe("released");
    expect(intentStage("RELEASE_DISABLED")).toBe("parked");
    expect(intentStage("REJECTED")).toBe("closed");
    expect(intentStage(undefined)).toBe("closed");
  });

  it("is said without the server's own words, and never claims money was sent", () => {
    const states = [
      "PREPARED",
      "APPROVED",
      "RELEASED_SANDBOX",
      "RELEASED_TO_FILE",
      "PAID",
      "FILE_RETURNED",
      "RELEASE_DISABLED",
      "SOMETHING_NEW",
    ];
    expect(states.map((state) => stateWords(state, "self"))).toEqual([
      "Waiting for approval",
      "To record",
      "Recorded",
      "In a bank file",
      "Paid",
      "Returned by the bank",
      "Not paid",
      "Unknown",
    ]);
    expect(stateWords("APPROVED", "file")).toBe("Waiting for a payment run");
  });

  it("sends an approved payment where its way can finish it", () => {
    const at = (connector: string) =>
      nextStep({ intent_id: "i1", lifecycle: "APPROVED", connector }).href;
    expect(at("LIVE")).toBe("/app/money/payments/runs");
    expect(at("SANDBOX")).toBe("/app/money/payments/release?intent=i1");
  });
});

describe("paying by hand", () => {
  it.each(Object.entries(HAND_REFUSALS))("%s is refused in plain words", (code, words) => {
    const error = new ApiError(403, "forbidden", `command:settlements:${code}`, "FORBIDDEN");
    expect(stepRefusal(error)).toBe(words);
    expect(words).not.toMatch(/_|sandbox|connector|beneficiary|intent/i);
  });

  it("is told by how it was paid, never by our own codes", () => {
    expect(paidHow({ connector: "SANDBOX", paid_by: "UPI" })).toBe("UPI");
    expect(paidHow({ connector: "SANDBOX", paid_by: null })).toBe("By hand");
    expect(paidHow({ connector: "LIVE", paid_by: null })).toBe("With a bank file");
    expect(["CHEQUE", "UPI", "MANUAL", "BANK_IMPORT", "CARD_FEED", null].map(methodWords)).toEqual([
      "Cheque",
      "UPI",
      "Recorded by hand",
      "From a bank statement",
      "Card feed",
      null,
    ]);
  });
});

describe("a refused payee", () => {
  it.each([
    ["payee_details_not_in_vault", /Add their bank details, then prepare/],
    ["payee_account_mismatch", /Don’t pay it\. Add their bank details again/],
    ["payee_name_not_shown", /Prepare the payment again/],
    ["payee_name_changed", /Check their bank details, then prepare/],
    ["beneficiary_moved", /Check them, then prepare/],
  ])("%s says what to do next, on the payment and in a run", (code, words) => {
    const error = new ApiError(403, "forbidden", `command:settlements:${code}`, "FORBIDDEN");
    expect(stepRefusal(error)).toMatch(words);
    expect(runRefusal(error)).toBe(stepRefusal(error));
    expect(reasonWords(code)).toBe(stepRefusal(error));
    expect(stepRefusal(error)).not.toMatch(/_|vault|beneficiary/);
  });

  it("reads who is paid from what the approval kept", () => {
    expect(payeeShown({ impact_preview: { payee_account: "****1", payee_name: null } })).toEqual({
      vendor: null,
      account: "****1",
      name: null,
      differs: false,
      paidBy: null,
      reference: null,
    });
    expect(payeeShown(null).account).toBeNull();
  });
});

describe("parseTargets", () => {
  it("keeps only well-shaped targets", () => {
    expect(
      parseTargets([
        { open_item_id: "o1", amount: "5.0000" },
        { open_item_id: "o2" },
        "junk",
        { open_item_id: 1, amount: "x" },
      ]),
    ).toEqual([{ open_item_id: "o1", amount: "5.0000" }]);
    expect(parseTargets(undefined)).toEqual([]);
    expect(parseTargets({ not: "array" })).toEqual([]);
  });
});

describe("extractUuid", () => {
  it("pulls a session id out of the session_already_open error", () => {
    expect(
      extractUuid(
        "recon.session.open failed: session_already_open:7f2a8a3c-1111-4222-8333-444455556666",
      ),
    ).toBe("7f2a8a3c-1111-4222-8333-444455556666");
    expect(extractUuid("no uuid here")).toBeNull();
    expect(extractUuid(null)).toBeNull();
  });
});

describe("isPaymentApproval", () => {
  it("matches the payments.release operation or the payment_intents source", () => {
    expect(isPaymentApproval({ operation: "payments.release", source_kind: null })).toBe(true);
    expect(isPaymentApproval({ operation: "journal.post", source_kind: "payment_intents" })).toBe(
      true,
    );
    expect(isPaymentApproval({ operation: "journal.post", source_kind: "documents" })).toBe(false);
  });
});
