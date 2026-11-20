import { AI_ACTIVITY_CHANNELS, AI_ACTIVITY_OUTCOMES } from "@finops/api-client";
import { describe, expect, it } from "vitest";

import { activityEntry } from "../home/surfaceWorld";
import {
  asDoneItem,
  channelFilter,
  channelLabel,
  CHANNEL_LABELS,
  OUTCOME_LABELS,
  outcomeFilter,
  outcomeTone,
  rangeError,
  undoNote,
} from "./activityWords";

describe("filters", () => {
  it("has a label for every outcome and channel the server knows, and none else", () => {
    expect(Object.keys(OUTCOME_LABELS).sort()).toEqual([...AI_ACTIVITY_OUTCOMES].sort());
    expect(Object.keys(CHANNEL_LABELS).sort()).toEqual([...AI_ACTIVITY_CHANNELS].sort());
  });

  it("reads a select value as a filter, and anything unknown as any", () => {
    expect(outcomeFilter("held")).toBe("held");
    expect(outcomeFilter("all")).toBeUndefined();
    expect(outcomeFilter("nonsense")).toBeUndefined();
    expect(channelFilter("MCP")).toBe("MCP");
    expect(channelFilter("all")).toBeUndefined();
  });

  it("calls a tool call's missing channel a tool call", () => {
    expect(channelLabel({ channel: null })).toBe("Tool call");
    expect(channelLabel({ channel: "TRIGGER" })).toBe("Automatic task");
  });

  it("refuses a range whose first day is after its last, and nothing else", () => {
    expect(rangeError("2026-02-01", "2026-01-01")).toBe("The first day is after the last day.");
    expect(rangeError("2026-01-01", "2026-01-01")).toBeNull();
    expect(rangeError("2026-01-01", "")).toBeNull();
    expect(rangeError("", "2026-01-01")).toBeNull();
  });

  it("never repeats an outcome by colour alone: danger and success are the words' own", () => {
    expect(outcomeTone("failed")).toBe("danger");
    expect(outcomeTone("refused")).toBe("danger");
    expect(outcomeTone("done_on_its_own")).toBe("success");
    expect(outcomeTone("held")).toBe("neutral");
  });
});

describe("asDoneItem", () => {
  it("makes a Done-for-you item of a write that ran on its own", () => {
    const entry = activityEntry();
    const item = asDoneItem(entry);
    expect(item).toMatchObject({
      approval_id: entry.approval_id,
      state: "done",
      state_words: "Done on its own",
      amount: "1200.0000",
      channel: "REST",
    });
    expect(item?.undo.available).toBe(true);
  });

  it("reads a reviewed write as reviewed and an undone one as undone", () => {
    expect(
      asDoneItem(activityEntry({ reviewed: { by: null, at: "2026-11-20T10:00:00+00:00" } }))?.state,
    ).toBe("reviewed");
    expect(asDoneItem(activityEntry({ outcome: "undone", outcome_words: "Undone" }))?.state).toBe(
      "undone",
    );
  });

  it("tells a discarded draft and a resolved dispute from a reversed journal by the entry's words", () => {
    const separately = (words: string) =>
      asDoneItem(activityEntry({ outcome: "reversed_separately", outcome_words: words }))?.state;
    expect(separately("Reversed separately")).toBe("reversed_separately");
    expect(separately("Discarded")).toBe("discarded");
    expect(separately("Dispute resolved")).toBe("dispute_resolved");
  });

  it("is null for every entry that is not a write that ran on its own", () => {
    for (const outcome of [
      "approved",
      "approved_not_run",
      "held",
      "rejected",
      "expired",
      "failed",
      "refused",
      "stopped_before_review",
      "changed_without_review",
    ] as const) {
      expect(asDoneItem(activityEntry({ outcome }))).toBeNull();
    }
    expect(asDoneItem(activityEntry({ kind: "decision", approval_id: null }))).toBeNull();
    expect(asDoneItem(activityEntry({ undo: null }))).toBeNull();
  });
});

describe("undoNote", () => {
  it("is the server's words when Undo is not on offer, and nothing otherwise", () => {
    expect(
      undoNote({ undo: { available: false, reason: "no_compensator", words: "Use Correct" } }),
    ).toBe("Use Correct");
    expect(undoNote({ undo: { available: true, reason: null, words: "Undo" } })).toBeNull();
    expect(
      undoNote({ undo: { available: false, reason: "compensated", words: "Already undone" } }),
    ).toBeNull();
    expect(undoNote({ undo: null })).toBeNull();
  });
});
