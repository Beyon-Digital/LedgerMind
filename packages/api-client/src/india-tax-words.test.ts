import { describe, expect, it } from "vitest";

import type { LineInputCredit } from "./india-tax";
import {
  activeGstRegistration,
  checksInputCredit,
  creditSplit,
  creditView,
  indiaControlsVisible,
  indiaTaxRefusal,
  needsTaxReview,
  statedReasonError,
} from "./india-tax-words";
import {
  carriedLineFields,
  creditPayload,
  describeTaxRefusal,
  lineSetPayload,
  type StoredDocumentLine,
} from "./line-tax";
import type {
  DraftTaxPreview,
  DraftTaxPreviewLine,
  TaxRegistration,
} from "./tax-v2";

const credit = (over: Partial<LineInputCredit> = {}): LineInputCredit => ({
  eligibility: "ELIGIBLE",
  blocked: false,
  rule_key: null,
  reason: null,
  unevaluated: [],
  overridden: false,
  override_reason: null,
  ...over,
});

const taxed = (
  key: string,
  over: Partial<DraftTaxPreviewLine> = {},
): DraftTaxPreviewLine => ({
  line_key: key,
  extended: "1000.0000",
  line_discount: "0.0000",
  doc_discount_share: "0.0000",
  tax_base: "1000.0000",
  net: "1000.0000",
  tax: "180.0000",
  gross: "1180.0000",
  tax_code: "GST18",
  components: [],
  tax_source: "DETERMINED",
  determined_tax_code: "GST18",
  tax_reason: null,
  outcome: "determined",
  outcome_reason: null,
  place_of_supply: null,
  supply: "intra_state",
  jurisdiction: "IN",
  unknown: [],
  candidates: [],
  other_codes: [],
  stale: false,
  ...over,
});

const preview = (
  lines: DraftTaxPreviewLine[],
  tax: Partial<DraftTaxPreview["tax"]> = {},
): DraftTaxPreview => ({
  header_id: "h",
  tax: {
    engaged: true,
    tax_date: "2026-11-19",
    tax_date_source: "today",
    place_of_supply_override: null,
    ...tax,
  },
  lines,
  extended_total: "0",
  discount_total: "0",
  net_total: "0",
  tax_total: "0",
  gross_total: "0",
  residual_net: "0",
});

const stored = (id: string, ordinal: number): StoredDocumentLine => ({
  line_id: id,
  ordinal,
  description: id,
  catalog_item_id: null,
  quantity: "1",
  unit_price: "1000.0000",
  discount_percent: "0",
  tax_code: "GST18",
  tax_mode: null,
  uom_code: null,
  account_id: null,
  dimension_set_id: null,
  source_line_ref: null,
});

const registration = (over: Partial<TaxRegistration>): TaxRegistration => ({
  id: "r",
  pack_id: "in-gst",
  pack_version: "2026.3.0",
  jurisdiction: "IN",
  registration_number: "27AAACM5586C1Z6",
  account_map: {},
  is_active: true,
  display_name: null,
  registration_label: "GSTIN",
  active_code_count: 1,
  enabled_at: "2026-04-01",
  disabled_at: null,
  upgraded_from_version: null,
  update_available: false,
  ...over,
});

describe("a purchase line's credit in words", () => {
  it("says what becomes of the GST", () => {
    expect(creditView(credit())).toMatchObject({
      label: "Eligible credit",
      toCost: false,
    });
    expect(
      creditView(
        credit({
          eligibility: "INELIGIBLE",
          blocked: true,
          reason: "motor_vehicles",
        }),
      ),
    ).toMatchObject({
      label: "Not creditable: 17(5) motor vehicles",
      toCost: true,
    });
    expect(creditView(credit({ eligibility: "UNREVIEWED" }))).toMatchObject({
      label: "Not reviewed: posted to cost",
      toCost: true,
    });
    expect(creditView(null)).toBeNull();
  });

  it("splits the GST exactly, the business's own reverse charge included", () => {
    const split = creditSplit(
      preview([
        taxed("a", { tax: "0.1000", input_credit: credit() }),
        taxed("b", {
          tax: "0.0000",
          self_assessed: "0.2000",
          input_credit: credit({ eligibility: "UNREVIEWED" }),
        }),
        taxed("c", {
          tax: "12345678901234.0001",
          input_credit: credit({ eligibility: "INELIGIBLE" }),
        }),
        taxed("untaxed", { tax: "0.0000", input_credit: credit() }),
      ]),
    );
    expect(split).toMatchObject({ costLines: 2 });
    expect(Number(split?.credit)).toBe(0.1);
    expect(split?.cost).toMatch(/^12345678901234\.2001$/);
    expect(creditSplit(preview([taxed("a")]))).toBeNull();
  });

  it("asks for a look only while nobody has decided", () => {
    const at = (c: LineInputCredit) =>
      needsTaxReview(preview([taxed("a", { input_credit: c })]));
    expect(at(credit())).toBe(false);
    expect(at(credit({ eligibility: "UNREVIEWED" }))).toBe(true);
    expect(at(credit({ eligibility: "INELIGIBLE", overridden: true }))).toBe(
      false,
    );
    expect(
      needsTaxReview(
        preview([taxed("a", { tax: "0", input_credit: credit() })], {
          withholding: { section: "194C", problem: "withholding_not_enabled" },
        }),
      ),
    ).toBe(true);
  });
});

describe("the line set of an update", () => {
  const lines = [stored("a", 1), stored("b", 2)];
  const before = preview([
    taxed("a", {
      input_credit: credit({
        overridden: true,
        override_reason: "Driving school car",
      }),
    }),
    taxed("b", { input_credit: credit({ eligibility: "UNREVIEWED" }) }),
  ]);

  it("keeps an answer a person gave, whatever else changes", () => {
    const kept = {
      itc_override: { outcome: "ELIGIBLE", reason: "Driving school car" },
    };
    expect(
      lineSetPayload(lines, before, {
        ordinal: 2,
        choice: { kind: "no_tax" },
        reason: "Exempt supplier",
      })[0],
    ).toMatchObject(kept);
    expect(carriedLineFields(lines[0]!, before)).toMatchObject(kept);
    expect(lineSetPayload(lines, before)[1]).not.toHaveProperty("itc_override");
  });

  it("changes one line's credit, or hands it back to the rules", () => {
    const changed = creditPayload(lines, before, 2, {
      outcome: "INELIGIBLE",
      reason: "  For the owner's own use  ",
    });
    expect(changed[1]!.itc_override).toEqual({
      outcome: "INELIGIBLE",
      reason: "For the owner's own use",
    });
    expect(changed[0]!.itc_override).toBeDefined();
    expect(creditPayload(lines, before, 1, null)[0]).not.toHaveProperty(
      "itc_override",
    );
  });
});

describe("who sees India's controls", () => {
  it("needs a settled answer with an active India registration", () => {
    const query = (registrations: TaxRegistration[], isSuccess = true) => ({
      isSuccess,
      data: { registrations },
    });
    expect(indiaControlsVisible(query([registration({})]))).toBe(true);
    expect(indiaControlsVisible(query([registration({})], false))).toBe(false);
    expect(
      indiaControlsVisible(query([registration({ is_active: false })])),
    ).toBe(false);
    expect(
      indiaControlsVisible(query([registration({ pack_id: "uk-vat" })])),
    ).toBe(false);
    expect(indiaControlsVisible({ isSuccess: false })).toBe(false);
    expect(activeGstRegistration([registration({ pack_id: "in-tds" })])).toBe(
      null,
    );
  });

  it("knows which rules decide credit", () => {
    for (const [version, expected] of [
      ["2026.3.0", true],
      ["2026.10.0", true],
      ["2027.1.0", true],
      ["2026.2.9", false],
      ["2025.9.0", false],
    ] as const)
      expect(checksInputCredit(registration({ pack_version: version }))).toBe(
        expected,
      );
  });
});

describe("refusals and reasons in words", () => {
  it("reads the code wherever it sits", () => {
    expect(
      indiaTaxRefusal("FORBIDDEN: itc_override_requires_pack_upgrade:3"),
    ).toMatch(/^Line 3: update the GST registration/);
    expect(
      indiaTaxRefusal("withholding_section_not_in_force:194C:2026-04-01"),
    ).toMatch(/^Section 194C does not apply/);
    expect(indiaTaxRefusal("capability:bill:draft")).toBeNull();
    expect(indiaTaxRefusal(null)).toBeNull();
  });

  it("is what every document screen already asks", () => {
    expect(describeTaxRefusal("reverse_charge_reason_required")).toMatchObject({
      refusal: { kind: "india_rule" },
      action: null,
    });
    expect(describeTaxRefusal("reverse_charge_mixed")?.refusal.kind).toBe(
      "reverse_charge_mixed",
    );
  });

  it("wants ten characters, not counting the space around them", () => {
    expect(statedReasonError("   ")).toBe("Say why.");
    expect(statedReasonError(" too short ")).toMatch(/at least 10/);
    expect(statedReasonError("long enough")).toBeNull();
  });
});
