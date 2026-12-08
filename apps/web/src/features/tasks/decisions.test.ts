import {
  ApiError,
  decisionErrorText,
  describePayload,
  formatAmount,
  PERMISSION_TEXT,
  relativeWords,
} from "@finops/api-client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { install, makeWorld, needItem, refused } from "../home/surfaceWorld";
import { decideNeed } from "./decisions";

const NOW = Date.parse("2026-11-18T12:00:00Z");

describe("relativeWords", () => {
  it("speaks in words, past and future", () => {
    expect(relativeWords("2026-11-15T12:00:00Z", NOW)).toBe("3 days ago");
    expect(relativeWords("2026-11-19T12:00:00Z", NOW)).toBe("tomorrow");
    expect(relativeWords("2026-11-18T09:00:00Z", NOW)).toBe("3 hours ago");
    expect(relativeWords("2026-11-18T11:59:50Z", NOW)).toBe("just now");
  });
  it("returns nothing for a missing or invalid date", () => {
    expect(relativeWords(null, NOW)).toBeNull();
    expect(relativeWords("not a date", NOW)).toBeNull();
  });
});

describe("formatAmount", () => {
  it("writes the amount in its currency, grouped, with a dash for a non-amount", () => {
    expect(formatAmount("12500.0000", "INR")).toBe("₹12,500.00");
    expect(formatAmount("12500.0000", null)).toBe("12,500.00");
    expect(formatAmount("12,500", "USD")).toBe("USD —");
  });
});

describe("describePayload", () => {
  it("hides identifiers and nested objects, and writes money in the currency", () => {
    const fields = describePayload(
      {
        memo: "Rent",
        total_amount: "10.5000",
        bank_transaction_id: "x",
        meta: { a: 1 },
        expected_version: 2,
      },
      "EUR",
    );
    expect(fields).toEqual([
      { label: "Memo", value: "Rent" },
      { label: "Total amount", value: "€10.50" },
    ]);
  });
});

afterEach(() => {
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("decideNeed", () => {
  const inline = (via: string, id: string, rejectVia = via) =>
    needItem({
      decide: { kind: "inline", approve: { via, id }, reject: { via: rejectVia, id } },
    });

  it("runs the generic approval command for the row's own id", async () => {
    const world = makeWorld({ needs: [needItem()] });
    install(world);
    await decideNeed(needItem(), "REJECT");
    expect(world.calls[0]?.path).toMatch(/\/commands\/workflow\.approval\.decide$/);
    expect(world.calls[0]?.body).toMatchObject({
      payload: { approval_id: "a1", decision: "REJECT" },
    });
  });

  it("decides a bill through the bill's own command, with the bill's id", async () => {
    const world = makeWorld();
    install(world);
    await decideNeed(inline("payables.bill.decide", "bill-1"), "APPROVE");
    expect(world.calls[0]?.path).toMatch(/\/commands\/payables\.bill\.decide$/);
    expect(world.calls[0]?.body).toMatchObject({
      payload: { bill_id: "bill-1", decision: "APPROVE" },
    });
  });

  it("approves and rejects a proposal through the Copilot routes", async () => {
    const world = makeWorld();
    install(world);
    const item = inline("copilot.proposal.approve", "p1", "copilot.proposal.reject");
    await decideNeed(item, "APPROVE");
    await decideNeed(item, "REJECT");
    expect(world.calls.map((c) => c.path)).toEqual([
      "/api/v1/copilot/proposals/p1/approve",
      "/api/v1/copilot/proposals/p1/reject",
    ]);
  });

  it("rejects a suggestion durably through the person-only command", async () => {
    const world = makeWorld();
    install(world);
    await decideNeed(
      inline("copilot.suggestion.accept", "s1", "agent.suggestion.reject"),
      "REJECT",
    );
    expect(world.calls[0]?.path).toMatch(/\/commands\/agent\.suggestion\.reject$/);
    expect(world.calls[0]?.body).toMatchObject({ payload: { suggestion_id: "s1" } });
  });

  it("throws the receipt's reason when a command is refused, so the row can say so", async () => {
    install(
      makeWorld({ commands: { "agent.suggestion.reject": () => refused("scope:copilot:write") } }),
    );
    await expect(
      decideNeed(inline("copilot.suggestion.accept", "s1", "agent.suggestion.reject"), "REJECT"),
    ).rejects.toThrow("scope:copilot:write");
  });

  it("offers a held AI approval only its reject: approving it is never sent", async () => {
    const world = makeWorld();
    install(world);
    const held = needItem({
      decide: {
        kind: "reject_only",
        why: "Approving here would not run it",
        reject: { via: "workflow.approval.decide", id: "a1" },
        ask_copilot: { kind: "ai_action", id: "a1" },
      },
    });
    await expect(decideNeed(held, "APPROVE")).rejects.toThrow(/own page/);
    expect(world.calls).toHaveLength(0);
    await decideNeed(held, "REJECT");
    expect(world.calls[0]?.body).toMatchObject({
      payload: { approval_id: "a1", decision: "REJECT" },
    });
  });

  it("does not guess at a deciding path it does not know, nor decide a row that has none", async () => {
    const world = makeWorld();
    install(world);
    await expect(decideNeed(inline("somewhere.new", "x"), "APPROVE")).rejects.toThrow(/own page/);
    await expect(
      decideNeed(
        needItem({ decide: { kind: "none", why: "Another person must decide this" } }),
        "REJECT",
      ),
    ).rejects.toThrow(/own page/);
    await expect(
      decideNeed(
        needItem({ decide: { kind: "open_record", href_kind: "bill", id: "b" } }),
        "APPROVE",
      ),
    ).rejects.toThrow(/own page/);
    expect(world.calls).toHaveLength(0);
  });

  it("reads the receipt's own verdict, not the HTTP status", async () => {
    install(
      makeWorld({
        commands: {
          "workflow.approval.decide": () => ({ state: "FAILED", error_reason: "closed" }),
        },
      }),
    );
    await expect(decideNeed(needItem(), "APPROVE")).rejects.toThrow("closed");
  });
});

describe("decisionErrorText", () => {
  it("turns denials into words", () => {
    expect(decisionErrorText(new Error("FORBIDDEN"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new ApiError(403, "forbidden", "nope"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new Error("Period is closed"))).toBe("Period is closed");
  });
});
