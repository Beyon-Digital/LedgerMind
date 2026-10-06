import { describe, expect, it } from "vitest";

import { getErrorDetail, submissionKey } from "./api";
import { ApiError } from "@finops/api-client";

describe("money-out submissionKey", () => {
  it("scopes keys under ux2:<operation>", () => {
    const key = submissionKey("payables.bill.submit", { billId: "b1" });
    expect(key.startsWith("ux2:payables.bill.submit-")).toBe(true);
  });

  it("mints a distinct key per call (submit-attempt nonce)", () => {
    const a = submissionKey("expenses.claim.submit", { claimId: "c1" });
    const b = submissionKey("expenses.claim.submit", { claimId: "c1" });
    expect(a).not.toBe(b);
  });

  it("varies with the payload so edits mint new keys", () => {
    const a = submissionKey("payables.bill.decide", { billId: "b1", d: "APPROVE" });
    const b = submissionKey("payables.bill.decide", { billId: "b1", d: "REJECT" });
    expect(a).not.toBe(b);
  });
});

describe("money-out getErrorDetail", () => {
  it("surfaces the v2 error code + message", () => {
    const error = new ApiError(503, "server", "OCR bundle missing", "OCR_MODELS_UNAVAILABLE");
    expect(getErrorDetail(error)).toContain("OCR_MODELS_UNAVAILABLE");
    expect(getErrorDetail(error)).toContain("OCR bundle missing");
  });

  it("falls back to the message for plain errors", () => {
    expect(getErrorDetail(new Error("boom"))).toBe("boom");
    expect(getErrorDetail("string")).toBe("string");
  });
});
