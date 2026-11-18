import { describe, expect, it } from "vitest";
import { ApiError } from "@finops/api-client";

import {
  checklistFailure,
  expiryText,
  fiscalYearFailure,
  fiscalYearLabel,
  isPermissionDenied,
  nextFiscalYearStart,
  plainDate,
  plainError,
  reopenFailure,
  summarizeYears,
} from "./close-messages";

describe("checklistFailure", () => {
  it("names the owner when the capability is missing", () => {
    expect(checklistFailure(new Error("capability:entity:manage"))).toBe(
      "Only a workspace owner can set up the checklist.",
    );
    expect(
      checklistFailure(
        new ApiError(403, "forbidden", "[FORBIDDEN] capability:entity:manage", "FORBIDDEN"),
      ),
    ).toBe("Only a workspace owner can set up the checklist.");
  });

  it("never shows a raw token", () => {
    expect(checklistFailure(new Error("unmapped_operation:close.definition.create"))).toMatch(
      /Nothing was changed/,
    );
  });
});

describe("reopenFailure", () => {
  it.each([
    ["period_not_closed:OPEN", "not_closed"],
    ["already_decided", "decided"],
    ["approval_expired", "expired"],
    ["source_version_moved", "stale"],
    ["approval_digest_mismatch", "stale"],
    ["self_approval", "self_approval"],
    ["capability:period:reopen", "permission"],
    ["reason_bound", "reason"],
    ["something_new", "other"],
  ])("maps %s to %s", (token, kind) => {
    expect(reopenFailure(new Error(token)).kind).toBe(kind);
  });

  it("uses the exact words for a moved period", () => {
    expect(reopenFailure(new Error("source_version_moved")).text).toBe(
      "This period changed since the request. Request again.",
    );
  });

  it("reads the reason out of a transport error", () => {
    expect(
      reopenFailure(
        new ApiError(409, "conflict", "[APPROVAL_STALE] approval_expired", "APPROVAL_STALE"),
      ).kind,
    ).toBe("expired");
  });
});

describe("fiscalYearFailure", () => {
  it("handles a moved calendar and one already far ahead", () => {
    expect(fiscalYearFailure(new Error("calendar_moved:2028-01-01"))).toEqual({
      text: "Another year was opened already. Reload.",
      reload: true,
    });
    expect(fiscalYearFailure(new Error("calendar_already_far_ahead"))).toEqual({
      text: "The calendar already runs well ahead.",
      reload: false,
    });
  });
});

describe("plainError and isPermissionDenied", () => {
  it("keeps readable sentences and hides tokens", () => {
    expect(plainError(new Error("The server is busy."))).toBe("The server is busy.");
    expect(plainError(new Error("calendar_date_invalid"))).toMatch(/Nothing was changed/);
  });

  it("detects permission denials", () => {
    expect(isPermissionDenied(new Error("capability:period:close"))).toBe(true);
    expect(isPermissionDenied(new Error("period_scope"))).toBe(false);
  });
});

describe("dates and years", () => {
  it("formats ISO dates plainly", () => {
    expect(plainDate("2027-01-01")).toBe("Jan 1, 2027");
    expect(plainDate("not a date")).toBe("not a date");
  });

  it("reports expiry in words", () => {
    const now = new Date("2026-11-18T10:00:00Z");
    expect(expiryText(null, now)).toBeNull();
    expect(expiryText("2026-11-17T10:00:00Z", now)).toBe("This request has expired.");
    expect(expiryText("2026-11-19T10:00:00Z", now)).toMatch(/^This request expires on /);
  });

  it("derives the next year start from the latest period end", () => {
    expect(nextFiscalYearStart([{ end_date: "2026-12-01" }, { end_date: "2027-01-01" }])).toBe(
      "2027-01-01",
    );
    expect(nextFiscalYearStart([])).toBeNull();
    expect(fiscalYearLabel("2027-01-01")).toBe("FY2027");
  });

  it("summarises one row per year, newest first", () => {
    expect(
      summarizeYears([
        { year_code: "FY2025", start_date: "2025-01-01" },
        { year_code: "FY2026", start_date: "2026-02-01" },
        { year_code: "FY2026", start_date: "2026-01-01" },
      ]),
    ).toEqual([
      { code: "FY2026", start: "2026-01-01", periods: 2 },
      { code: "FY2025", start: "2025-01-01", periods: 1 },
    ]);
  });
});
