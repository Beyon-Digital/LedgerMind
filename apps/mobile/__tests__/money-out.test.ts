import { submissionKey } from "../src/lib/money-out";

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
    const a = submissionKey("payables.bill.decide", {
      billId: "b1",
      d: "APPROVE",
    });
    const b = submissionKey("payables.bill.decide", {
      billId: "b1",
      d: "REJECT",
    });
    expect(a).not.toBe(b);
  });
});
