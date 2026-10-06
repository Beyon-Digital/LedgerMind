import { describe, expect, it } from "vitest";

import {
  approvePayload,
  dispatchStage,
  extractUuid,
  intentStage,
  isPaymentApproval,
  parseTargets,
  preparePayload,
} from "./paymentsLib";

describe("payments.prepare payload", () => {
  it("keeps spec fields flat and the connector UPPER_SNAKE", () => {
    const payload = preparePayload({
      party_id: "p1",
      book_id: "b1",
      targets: [{ open_item_id: "o1", amount: "10.0000" }],
      beneficiary_id: "ben",
      funding_account_id: "fa",
      value_date: "2026-10-06",
      connector: "SANDBOX",
    });
    expect(payload.connector).toBe("SANDBOX");
    expect(payload.targets).toEqual([{ open_item_id: "o1", amount: "10.0000" }]);
    expect(payload).not.toHaveProperty("spec");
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

describe("intentStage / dispatchStage", () => {
  it("maps lifecycle to the lane stage", () => {
    expect(intentStage("PREPARED")).toBe("prepared");
    expect(intentStage("APPROVED")).toBe("approved");
    expect(intentStage("RELEASED_SANDBOX")).toBe("released");
    expect(intentStage("RELEASE_DISABLED")).toBe("parked");
    expect(intentStage("REJECTED")).toBe("closed");
    expect(intentStage(undefined)).toBe("closed");
  });

  it("maps dispatch state to progress stages", () => {
    expect(dispatchStage("ACCEPTED")).toBe("accepted");
    expect(dispatchStage("SUBMITTED")).toBe("submitted");
    expect(dispatchStage("SETTLED")).toBe("settled");
    expect(dispatchStage("FAILED")).toBe("failed");
    expect(dispatchStage(null)).toBe("none");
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
