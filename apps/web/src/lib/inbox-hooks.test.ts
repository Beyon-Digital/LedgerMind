import { describe, expect, it } from "vitest";

import { markSeenIdempotencyKey } from "./inbox-hooks";

describe("the mark-seen idempotency key", () => {
  it("differs for each attempt, so two members sharing a newest item do not share a receipt", () => {
    const through = "2026-11-19T10:00:00+00:00";
    const keys = new Set([
      markSeenIdempotencyKey(through),
      markSeenIdempotencyKey(through),
      markSeenIdempotencyKey(through),
    ]);
    expect(keys.size).toBe(3);
    for (const key of keys) expect(key.startsWith("workflow.inbox.mark_seen-")).toBe(true);
  });
});
