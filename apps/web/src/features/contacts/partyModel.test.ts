import { describe, expect, it } from "vitest";

import type { PartyAddress } from "../suite/api";
import {
  addressChange,
  creditLimitError,
  formatCreditLimit,
  identityReasonText,
  taxTreatmentLabel,
  addressErrors,
  addressLines,
  emailError,
  emptyAddressForm,
  groupAddresses,
  phoneError,
  roleDiff,
  termsCodeError,
  termsLabel,
} from "./partyModel";

const addr = (over: Partial<PartyAddress>): PartyAddress => ({
  address_id: "a1",
  address_kind: "BILLING",
  line1: "1 Market Road",
  line2: null,
  city: "Pune",
  region: "Maharashtra",
  postal_code: "411001",
  country_code: "IN",
  is_primary: false,
  ...over,
});

describe("groupAddresses", () => {
  it("groups by kind in a fixed order and puts the primary first", () => {
    const groups = groupAddresses([
      addr({ address_id: "s", address_kind: "SHIPPING" }),
      addr({ address_id: "b2", address_kind: "BILLING" }),
      addr({ address_id: "b1", address_kind: "BILLING", is_primary: true }),
    ]);
    expect(groups.map((g) => g.kind)).toEqual(["BILLING", "SHIPPING"]);
    expect(groups[0]?.items.map((i) => i.address_id)).toEqual(["b1", "b2"]);
  });

  it("omits kinds with no address", () => {
    expect(groupAddresses([])).toEqual([]);
  });
});

describe("addressLines", () => {
  it("skips empty parts and spells out the country", () => {
    expect(addressLines(addr({ line2: "Floor 2" }))).toEqual([
      "1 Market Road",
      "Floor 2",
      "Pune, Maharashtra, 411001",
      "India",
    ]);
    expect(addressLines(addr({ city: null, region: null, postal_code: null }))).toEqual([
      "1 Market Road",
      "India",
    ]);
  });
});

describe("addressErrors and addressChange", () => {
  it("requires a street address and a country", () => {
    expect(addressErrors(emptyAddressForm())).toEqual({ line1: "Enter the street address." });
    expect(addressErrors({ ...emptyAddressForm(), line1: "x", country: "" }).country).toBeTruthy();
  });

  it("addresses an existing address by id and a new one by key only", () => {
    const form = { ...emptyAddressForm(), line1: " 9 Dock Lane ", city: "  " };
    const fresh = addressChange(form, "key-1");
    expect(fresh).not.toHaveProperty("address_id");
    expect(fresh.line1).toBe("9 Dock Lane");
    expect(fresh.city).toBeNull();
    expect(addressChange(form, "key-1", { address_id: "a9" }).address_id).toBe("a9");
  });
});

describe("contact and terms checks", () => {
  it("checks email and phone shape", () => {
    expect(emailError("ap@acme.test")).toBeNull();
    expect(emailError("not-an-email")).toBeTruthy();
    expect(emailError(" ")).toBeTruthy();
    expect(phoneError("+91 20 5550100")).toBeNull();
    expect(phoneError("call me")).toBeTruthy();
  });

  it("checks a terms code and labels terms", () => {
    expect(termsCodeError("NET30")).toBeNull();
    expect(termsCodeError("net 30")).toBeTruthy();
    expect(termsLabel({ code: "NET30", label: "Net 30", due_days: 30 })).toBe("Net 30 (30 days)");
    expect(termsLabel({ code: "DOR", label: "On receipt", due_days: 0 })).toBe(
      "On receipt (due on receipt)",
    );
  });
});

describe("roleDiff", () => {
  it("opens new roles and closes dropped ones", () => {
    expect(roleDiff(["CUSTOMER"], ["CUSTOMER", "PAYEE"])).toEqual({ open: ["PAYEE"], close: [] });
    expect(roleDiff(["CUSTOMER", "PAYEE"], ["VENDOR"])).toEqual({
      open: ["VENDOR"],
      close: ["CUSTOMER", "PAYEE"],
    });
  });
});

describe("credit limit", () => {
  it("accepts empty and exact decimals, rejects the rest", () => {
    expect(creditLimitError("")).toBeNull();
    expect(creditLimitError("250000")).toBeNull();
    expect(creditLimitError("250000.5")).toBeNull();
    expect(creditLimitError("1.00001")).toBeTruthy();
    expect(creditLimitError("-5")).toBeTruthy();
    expect(creditLimitError("1e3")).toBeTruthy();
  });

  it("regroups digits without converting to a number", () => {
    expect(formatCreditLimit("125000.5000", "INR")).toBe("INR 1,25,000.50");
    expect(formatCreditLimit("1250000.0000", "USD")).toBe("USD 1,250,000.00");
    expect(formatCreditLimit("999999999999999999999999.1234", null)).toBe(
      "999,999,999,999,999,999,999,999.1234",
    );
    expect(formatCreditLimit("0.0001", "INR")).toBe("INR 0.0001");
  });
});

describe("server reasons", () => {
  it("turns a refusal into a sentence", () => {
    expect(identityReasonText("invalid_tax_identity:gstin_invalid")).toMatch(/not a valid GSTIN/);
    expect(identityReasonText("something_else")).toBeNull();
    expect(taxTreatmentLabel("SEZ")).toBe("Special economic zone");
    expect(taxTreatmentLabel(null)).toBe("Not set");
  });
});
