//! Builders for the tests of the draft tax screens: a document line, what the
//! books settled for it, and the whole `commercial/preview_totals` answer.
//! Shapes match the server's wire; money stays text.

import type {
  DocumentTaxCodeOption,
  DraftTaxHeader,
  DraftTaxPreview,
  DraftTaxPreviewLine,
  LineInputCredit,
  TaxRegistration,
} from "@finops/api-client";

import type { DocumentLine } from "../money-in/api";

export const GST18: DocumentTaxCodeOption = {
  code: "GST18",
  name: "GST 18%",
  jurisdiction: "IN",
  components: [
    { name: "CGST", rate: "9.0000" },
    { name: "SGST", rate: "9.0000" },
  ],
};

export const IGST18: DocumentTaxCodeOption = {
  code: "IGST18",
  name: "IGST 18%",
  jurisdiction: "IN",
  components: [{ name: "IGST", rate: "18.0000" }],
};

export const GST5: DocumentTaxCodeOption = {
  code: "GST5",
  name: "GST 5%",
  jurisdiction: "IN",
  components: [
    { name: "CGST", rate: "2.5000" },
    { name: "SGST", rate: "2.5000" },
  ],
};

export const EXP0: DocumentTaxCodeOption = {
  code: "EXP0",
  name: "Export 0%",
  jurisdiction: "IN",
  components: [{ name: "IGST", rate: "0.0000" }],
};

export const ALL_CODES: DocumentTaxCodeOption[] = [GST18, IGST18, GST5, EXP0];

export function docLine(over: Partial<DocumentLine> = {}): DocumentLine {
  return {
    line_id: "line-1",
    header_id: "header-1",
    ordinal: 1,
    description: "Consulting services",
    catalog_item_id: "item-1",
    quantity: "1",
    unit_price: "1000.0000",
    discount_percent: "0",
    extended: "1000.0000",
    line_discount: "0.0000",
    tax_base: "1000.0000",
    net_amount: "1000.0000",
    tax_amount: "180.0000",
    gross_amount: "1180.0000",
    tax_code: "GST18",
    tax_mode: null,
    uom_code: "HR",
    account_id: null,
    dimension_set_id: null,
    source_line_ref: null,
    ...over,
  };
}

/** A line the books determined to be GST18, intra-state, from the shipping address. */
export function taxLine(over: Partial<DraftTaxPreviewLine> = {}): DraftTaxPreviewLine {
  return {
    line_key: "line-1",
    extended: "1000.0000",
    line_discount: "0.0000",
    doc_discount_share: "0.0000",
    tax_base: "1000.0000",
    net: "1000.0000",
    tax: "180.0000",
    gross: "1180.0000",
    tax_code: "GST18",
    components: [
      { name: "CGST", rate: "9", account_number: "2210", tax_amount: "90.0000" },
      { name: "SGST", rate: "9", account_number: "2211", tax_amount: "90.0000" },
    ],
    tax_source: "DETERMINED",
    determined_tax_code: "GST18",
    tax_reason: null,
    outcome: "determined",
    outcome_reason: null,
    place_of_supply: { country: "IN", region: "27", source: "shipping_address" },
    supply: "intra_state",
    jurisdiction: "IN",
    unknown: [],
    candidates: [GST18],
    other_codes: [IGST18, GST5, EXP0],
    stale: false,
    ...over,
  };
}

export function draftPreview(
  lines: DraftTaxPreviewLine[],
  tax: Partial<DraftTaxHeader> = {},
): DraftTaxPreview {
  return {
    header_id: "header-1",
    tax: {
      engaged: true,
      tax_date: "2026-11-19",
      tax_date_source: "today",
      place_of_supply_override: null,
      ...tax,
    },
    lines,
    extended_total: "1000.0000",
    discount_total: "0.0000",
    net_total: "1000.0000",
    tax_total: "180.0000",
    gross_total: "1180.0000",
    residual_net: "0.0000",
  };
}

/** The active GST registration of an India workspace, with rules that check
 * input credit. */
export function gstRegistration(over: Partial<TaxRegistration> = {}): TaxRegistration {
  return {
    id: "reg-1",
    pack_id: "in-gst",
    pack_version: "2026.3.0",
    jurisdiction: "IN",
    registration_number: "27AAACM5586C1Z6",
    account_map: {},
    is_active: true,
    display_name: "India — Goods and Services Tax",
    registration_label: "GSTIN",
    active_code_count: 12,
    enabled_at: "2026-04-01T00:00:00+00:00",
    disabled_at: null,
    upgraded_from_version: null,
    update_available: false,
    ...over,
  };
}

export function inputCredit(over: Partial<LineInputCredit> = {}): LineInputCredit {
  return {
    eligibility: "ELIGIBLE",
    blocked: false,
    rule_key: null,
    reason: null,
    unevaluated: [],
    overridden: false,
    override_reason: null,
    ...over,
  };
}
