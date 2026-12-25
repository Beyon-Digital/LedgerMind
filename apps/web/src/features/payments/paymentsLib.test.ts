import { ApiError } from "@finops/api-client";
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
import { nextStep, payeeShown, stateWords, stepRefusal } from "../paying/paymentWords";

describe("payments.prepare payload", () => {
  const input = {
    party_id: "p1",
    book_id: "b1",
    targets: [{ open_item_id: "o1", amount: "10.0000" }],
    beneficiary_id: "ben",
    funding_account_id: "fa",
    value_date: "2026-10-06",
  };

  it("keeps spec fields flat, and names the way the person chose", () => {
    const payload = preparePayload({ ...input, way: "file" });
    expect(payload.connector).toBe("LIVE");
    expect(preparePayload({ ...input, way: "self" }).connector).toBe("SANDBOX");
    expect(payload.targets).toEqual([{ open_item_id: "o1", amount: "10.0000" }]);
    expect(payload).not.toHaveProperty("spec");
    expect(payload).not.toHaveProperty("way");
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
