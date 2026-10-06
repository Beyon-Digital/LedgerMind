import {
  approvePayload,
  dispatchStage,
  extractUuid,
  intentStage,
  isPaymentApproval,
  matchAllocations,
  matchNeedsDecision,
  parseTargets,
  preparePayload,
  sessionCloseReady,
} from "./payments";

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
    expect(payload.targets).toEqual([
      { open_item_id: "o1", amount: "10.0000" },
    ]);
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
  });
});

describe("intentStage / dispatchStage", () => {
  it("maps lifecycle and dispatch state to lane stages", () => {
    expect(intentStage("PREPARED")).toBe("prepared");
    expect(intentStage("RELEASE_DISABLED")).toBe("parked");
    expect(intentStage("REJECTED")).toBe("closed");
    expect(dispatchStage("SETTLED")).toBe("settled");
    expect(dispatchStage(undefined)).toBe("none");
  });
});

describe("parseTargets / isPaymentApproval / extractUuid", () => {
  it("keeps only well-shaped targets", () => {
    expect(
      parseTargets([
        { open_item_id: "o1", amount: "5.0000" },
        { open_item_id: "o2" },
        "junk",
      ]),
    ).toEqual([{ open_item_id: "o1", amount: "5.0000" }]);
    expect(parseTargets(undefined)).toEqual([]);
  });

  it("matches the payments.release op or payment_intents source", () => {
    expect(
      isPaymentApproval({ operation: "payments.release", source_kind: null }),
    ).toBe(true);
    expect(
      isPaymentApproval({
        operation: "journal.post",
        source_kind: "documents",
      }),
    ).toBe(false);
  });

  it("extracts the session id out of a session_already_open error", () => {
    expect(
      extractUuid("session_already_open:7f2a8a3c-1111-4222-8333-444455556666"),
    ).toBe("7f2a8a3c-1111-4222-8333-444455556666");
    expect(extractUuid("none")).toBeNull();
  });
});

describe("recon match helpers", () => {
  const match = {
    allocations: {
      allocations: [
        {
          side: "left",
          kind: "bank.statement_line",
          id: "l1",
          amount: "-25.0000",
          currency: "USD",
          observed_residual: "0",
          observed_version: "1",
        },
        {
          side: "right",
          kind: "open_item",
          id: "o1",
          amount: "25.0000",
          currency: "USD",
          observed_residual: "0",
          observed_version: "3",
        },
      ],
    },
  };

  it("unwraps the nested allocations envelope", () => {
    const all = matchAllocations(match);
    expect(all).toHaveLength(2);
    expect(all.filter((a) => a.side === "right")).toHaveLength(1);
    expect(matchAllocations({ allocations: null })).toEqual([]);
  });

  it("gates decisions and close on wire state", () => {
    expect(matchNeedsDecision("PROPOSED")).toBe(true);
    expect(matchNeedsDecision("COMMITTED")).toBe(false);
    expect(
      sessionCloseReady({ status: "OPEN", lines_total: 2, lines_resolved: 2 }),
    ).toBe(true);
    expect(
      sessionCloseReady({ status: "OPEN", lines_total: 2, lines_resolved: 1 }),
    ).toBe(false);
    expect(
      sessionCloseReady({
        status: "CLOSED",
        lines_total: 2,
        lines_resolved: 2,
      }),
    ).toBe(false);
  });
});
