import { describe, expect, it } from "vitest";
import type { NeedItem } from "@finops/api-client";

import {
  announcement,
  bellName,
  countLabel,
  isUnseen,
  needItemHref,
  openHref,
} from "./notifications";

function item(open: NeedItem["open"], createdAt = "2026-11-20T09:00:00+00:00"): NeedItem {
  return {
    key: "approval:1",
    kind: "approval",
    id: "1",
    title: "Approve a bill",
    detail: null,
    who: "Priya Nair",
    created_at: createdAt,
    expires_at: null,
    amount: null,
    currency: null,
    readable: null,
    rule: null,
    waiting_reason: { code: "approval", words: "Waiting for you" },
    decide: { kind: "none", why: "" },
    open,
    record: null,
  };
}

describe("the count in words and text", () => {
  it("shows the number as text, capped, and names it for assistive technology", () => {
    expect(countLabel(3)).toBe("3");
    expect(countLabel(99)).toBe("99");
    expect(countLabel(100)).toBe("99+");
    expect(bellName(0)).toBe("Notifications");
    expect(bellName(1)).toBe("Notifications, 1 new");
    expect(bellName(12)).toBe("Notifications, 12 new");
    expect(announcement(0)).toBe("No new notifications");
    expect(announcement(1)).toBe("1 new notification");
    expect(announcement(4)).toBe("4 new notifications");
  });
});

describe("what is new", () => {
  it("counts an item as new only when it was created after the cursor, and all of them with no cursor", () => {
    const row = item(null, "2026-11-20T09:00:00.500000+00:00");
    expect(isUnseen(row, null)).toBe(true);
    expect(isUnseen(row, "2026-11-20T08:59:59+00:00")).toBe(true);
    expect(isUnseen(row, "2026-11-20T09:00:00.500000+00:00")).toBe(false);
    expect(isUnseen(row, "2026-11-20T09:30:00+00:00")).toBe(false);
    expect(isUnseen(row, "not a time")).toBe(false);
  });
});

describe("where a notification opens", () => {
  it("opens the record when its screen exists and the Tasks list otherwise", () => {
    expect(needItemHref(item({ href_kind: "bill", id: "b 1" }))).toBe("/app/money/bills/b%201");
    expect(needItemHref(item({ href_kind: "conversation", id: "c1" }))).toBe(
      "/app/ask?conversation=c1",
    );
    expect(needItemHref(item({ href_kind: "expense_claims", id: null }))).toBe(
      "/app/tools/expenses",
    );
    expect(needItemHref(item({ href_kind: "procurement", id: null }))).toBe("/app/tools/purchases");
    expect(needItemHref(item({ href_kind: "purchase_order", id: "po-1" }))).toBe(
      "/app/tools/purchases/po-1",
    );
    expect(needItemHref(item({ href_kind: "period_close", id: null }))).toBe("/app/tools/close");
    expect(needItemHref(item({ href_kind: "bill", id: null }))).toBe("/app/money/bills");
    expect(needItemHref(item({ href_kind: "payment_approval", id: "p1" }))).toBe(
      "/app/money/payments/approve?intent=p1&approval=1",
    );
    expect(needItemHref(item({ href_kind: "payment_approval", id: null }))).toBe("/app/tasks");
    expect(needItemHref(item({ href_kind: "work_item", id: "w1" }))).toBe(
      "/app/settings?tab=audit",
    );
    expect(needItemHref(item({ href_kind: "unknown_kind", id: "x" }))).toBe("/app/tasks");
    expect(needItemHref(item(null))).toBe("/app/tasks");
    expect(openHref(null)).toBeNull();
    expect(openHref({ href_kind: "unknown_kind", id: null })).toBeNull();
  });
});
