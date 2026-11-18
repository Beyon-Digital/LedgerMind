import { describe, expect, it } from "vitest";
import type { ExecutionResult } from "@finops/api-client";

import {
  hasErrors,
  isCalendarDate,
  positiveDecimalError,
  readRegisterOutcome,
  validateBill,
  type BillFormValues,
} from "./billEntry";

const result = (value: Record<string, unknown>) =>
  ({ receipt: { state: "SUCCEEDED", result: value }, effects: [] }) as unknown as ExecutionResult;

const valid: BillFormValues = {
  vendor: { id: "v-1", label: "Acme" },
  vendorReference: "INV-1",
  invoiceDate: "2026-11-10",
  dueDate: "",
  currency: "INR",
  memo: "",
  lines: [{ rowId: 0, description: "Paper", quantity: "1", unitPrice: "10", account: null }],
};

describe("validateBill", () => {
  it("accepts a complete bill", () => {
    expect(hasErrors(validateBill(valid))).toBe(false);
  });
  it("requires a currency and at least one line", () => {
    const errors = validateBill({ ...valid, currency: null, lines: [] });
    expect(errors.currency).toBe("Choose a currency.");
    expect(errors.noLines).toBe("Add at least one line.");
  });
  it("rejects an over-long invoice number", () => {
    expect(validateBill({ ...valid, vendorReference: "x".repeat(128) }).vendorReference).toMatch(
      /127/,
    );
  });
});

describe("amounts and dates", () => {
  it("keeps amounts as plain positive decimals", () => {
    expect(positiveDecimalError("12.5", "unit price")).toBeNull();
    expect(positiveDecimalError("0.0001", "unit price")).toBeNull();
    expect(positiveDecimalError("", "quantity")).toBe("Enter the quantity.");
    expect(positiveDecimalError("1e3", "quantity")).toMatch(/digits and a decimal point/);
    expect(positiveDecimalError("0.0000", "quantity")).toMatch(/more than zero/);
    expect(positiveDecimalError("1.00001", "quantity")).toMatch(/at most 4 decimal places/);
  });
  it("rejects dates that do not exist", () => {
    expect(isCalendarDate("2026-11-10")).toBe(true);
    expect(isCalendarDate("2026-02-31")).toBe(false);
    expect(isCalendarDate("10/11/2026")).toBe(false);
  });
});

describe("readRegisterOutcome", () => {
  it("reads each shape the register receipt can take", () => {
    expect(readRegisterOutcome(result({ bill: { bill_id: "b1" }, created: true }))).toEqual({
      kind: "registered",
      billId: "b1",
    });
    expect(
      readRegisterOutcome(result({ bill: { bill_id: "b1", duplicate_state: "SUSPECT" } })),
    ).toEqual({ kind: "suspect", billId: "b1" });
    expect(
      readRegisterOutcome(
        result({ bill: { bill_id: "b0" }, created: false, duplicate_of_bill_id: "b0" }),
      ),
    ).toEqual({ kind: "already", billId: "b0" });
    // The same header registered again converges on its own bill: not a duplicate.
    expect(readRegisterOutcome(result({ bill: { bill_id: "b1" }, created: false }))).toEqual({
      kind: "registered",
      billId: "b1",
    });
    expect(
      readRegisterOutcome(
        result({ bill: null, duplicate_conflict: true, duplicate_of_bill_id: "b0" }),
      ),
    ).toEqual({ kind: "conflict", existingBillId: "b0" });
    expect(readRegisterOutcome(result({}))).toEqual({ kind: "unknown" });
  });
});
