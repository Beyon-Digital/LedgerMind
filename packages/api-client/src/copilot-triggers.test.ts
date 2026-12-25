import { describe, expect, it } from "vitest";

import type { TriggerRun } from "./copilot-types";
import {
  triggerRunAttention,
  triggerFailureWords,
  triggerKindWords,
  triggerMessageText,
  triggerStartedText,
} from "./copilot-triggers";

describe("automatic run words", () => {
  it("names each trigger kind", () => {
    expect(triggerStartedText("DOCUMENT_REGISTERED")).toBe(
      "Started automatically: supplier bill uploaded",
    );
    expect(triggerStartedText("BANK_IMPORT_COMMITTED")).toBe(
      "Started automatically: bank import",
    );
    expect(triggerStartedText("DAILY_SWEEP")).toBe(
      "Started automatically: daily review",
    );
    expect(triggerStartedText("TAX_RETURN_PREP")).toBe(
      "Started automatically: GST return",
    );
  });

  it("still reads as automatic for a kind it does not know, and never echoes it", () => {
    expect(triggerStartedText("SOMETHING_NEW")).toBe("Started automatically");
    expect(triggerStartedText(null)).toBe("Started automatically");
    expect(triggerKindWords("constructor")).toBeNull();
  });

  it("recognises only a trigger message, and ignores its stored instruction", () => {
    expect(
      triggerMessageText({
        type: "trigger",
        kind: "DAILY_SWEEP",
        text: "List overdue items. Write nothing.",
      }),
    ).toBe("Started automatically: daily review");
    expect(triggerMessageText({ type: "trigger" })).toBe(
      "Started automatically",
    );
    expect(triggerMessageText({ type: "text", text: "hello" })).toBeNull();
    expect(triggerMessageText("hello")).toBeNull();
    expect(triggerMessageText(null)).toBeNull();
  });

  it("says a failure in plain words and never shows a raw code", () => {
    expect(triggerFailureWords("provider_unavailable")).toBe(
      "The AI service could not be reached.",
    );
    expect(triggerFailureWords("deadline_exceeded")).toMatch(/too long/);
    for (const code of [
      "internal",
      "weird_code",
      "",
      null,
      undefined,
      "toString",
    ]) {
      const words = triggerFailureWords(code);
      expect(words).toBe(
        "Something went wrong. Open the conversation to see what finished before you try again.",
      );
      expect(words).not.toMatch(/nothing was changed/i);
    }
  });
});

describe("which automatic runs need a person", () => {
  const run = (over: Partial<TriggerRun>): TriggerRun => ({
    run_id: "r1",
    conversation_id: "c1",
    kind: "DOCUMENT_REGISTERED",
    status: "completed",
    created_at: "2026-11-18T10:00:00Z",
    updated_at: "2026-11-18T11:00:00Z",
    error_code: null,
    proposal: null,
    ...over,
  });
  const proposal = (status: string) => ({
    id: "p1",
    status,
    headline: "Draft a bill",
    expires_at: null,
  });

  it("flags a draft to review, a failure and a lapsed draft, and nothing else", () => {
    expect(
      triggerRunAttention(
        run({ status: "awaiting_approval", proposal: proposal("pending") }),
      ),
    ).toBe("awaiting");
    expect(triggerRunAttention(run({ status: "failed" }))).toBe("failed");
    expect(
      triggerRunAttention(
        run({ status: "completed", proposal: proposal("expired") }),
      ),
    ).toBe("expired");
    expect(triggerRunAttention(run({ status: "completed" }))).toBeNull();
    expect(
      triggerRunAttention(
        run({ status: "completed", proposal: proposal("approved") }),
      ),
    ).toBe(null);
    expect(
      triggerRunAttention(
        run({ status: "awaiting_approval", proposal: proposal("approved") }),
      ),
    ).toBeNull();
    expect(triggerRunAttention(run({ status: "running" }))).toBeNull();
    expect(triggerRunAttention(run({ status: "cancelled" }))).toBeNull();
  });
});
