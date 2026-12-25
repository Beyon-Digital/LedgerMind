//! India tax on the phone, in words: whether the GST on a purchase line can be
//! claimed and why, and what reverse charge, TDS and TCS do to a document.
//! Everything is the server's answer; no amount is worked out here. Setting up
//! registrations, sections and HSN lists stays on the web.

import {
  financeV2Api,
  formatMoney,
  hasWithholdingProblem,
  indiaTaxApi,
  lineSetPayload,
  taxV2Api,
  type DocumentWithholding,
  type DraftTaxPreview,
  type DraftTaxPreviewLine,
  type IndiaDraftTaxHeader,
  type JsonRecord,
  type LineInputCredit,
} from "@finops/api-client";
import { useQuery } from "@tanstack/react-query";

import { CommandRefused } from "./surface-commands";
import { getPreferences } from "./preferences";
import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";
import type { DocumentLine } from "../screens/money/api";

/** The India parts of a preview; an older server sends none of them. */
type IndiaLine = DraftTaxPreviewLine & {
  input_credit?: LineInputCredit | null;
};
const indiaHeader = (preview: DraftTaxPreview) =>
  preview.tax as DraftTaxPreview["tax"] & Partial<IndiaDraftTaxHeader>;

// ---------------------------------------------------------------------------
// input credit
// ---------------------------------------------------------------------------

/** The least a reason may say, as the server counts it. */
export const REASON_MIN = 10;

export interface CreditView {
  label: string;
  /** Why, in a sentence or two. */
  why: string | null;
  /** The GST becomes cost, and nobody has decided that. */
  unclaimed: boolean;
  /** What a person may do about it on a draft. */
  change: "claim" | "undo" | null;
}

const ZERO = /^-?0*(\.0*)?$/;

const BLOCKED: Record<string, string> = {
  motor_vehicles: "motor vehicles",
  food_beverages_catering: "food, beverages and catering",
  health_beauty_cosmetic: "health, beauty and cosmetic services",
  immovable_property_construction: "construction of immovable property",
  construction_immovable_property: "construction of immovable property",
};
const spoken = (code: string) =>
  BLOCKED[code] ??
  BLOCKED[code.replace(/-/g, "_")] ??
  code.replace(/[-_]/g, " ");

/** What becomes of a purchase line's GST, or null when there is none or the
 * books say nothing about it. */
export function creditView(
  tax: DraftTaxPreviewLine,
  line: Pick<DocumentLine, "catalog_item_id">,
): CreditView | null {
  const credit = (tax as IndiaLine).input_credit;
  if (!credit) return null;
  if (ZERO.test(tax.tax) && ZERO.test(tax.self_assessed ?? "0")) return null;
  const reason = credit.override_reason
    ? `Reason: ${credit.override_reason}`
    : null;
  if (credit.overridden)
    return {
      label:
        credit.eligibility === "ELIGIBLE"
          ? "Claimed by you"
          : "Not claimed: posted to cost",
      why: reason,
      unclaimed: false,
      change: "undo",
    };
  switch (credit.eligibility) {
    case "ELIGIBLE":
      return {
        label: "Eligible credit",
        why: null,
        unclaimed: false,
        change: null,
      };
    case "INELIGIBLE":
      if (credit.reason === "composition_taxpayer")
        return {
          label: "Not creditable: posted to cost",
          why: "Nothing is claimed under the composition scheme.",
          unclaimed: true,
          change: null,
        };
      return {
        label: `Not creditable: ${credit.blocked ? "17(5) " : ""}${credit.reason ? spoken(credit.reason) : "posted to cost"}`,
        why: "Its GST is posted to cost.",
        unclaimed: true,
        change: "claim",
      };
    case "UNREVIEWED": {
      const open = [...new Set(credit.unevaluated.map(spoken))];
      const missing = line.catalog_item_id
        ? "Not enough is known about the item"
        : "The line names no item";
      return {
        label: "Not reviewed: posted to cost",
        why: open.length
          ? `${missing}, so blocked credit could not be ruled out: ${open.join("; ")}.`
          : `${missing} to decide its credit.`,
        unclaimed: true,
        change: "claim",
      };
    }
  }
}

/** The lines whose GST would become cost without anybody having said so. */
export const unclaimedLines = (
  preview: DraftTaxPreview,
  lines: readonly DocumentLine[],
): DocumentLine[] =>
  lines.filter((line) => {
    const tax = preview.lines.find((l) => l.line_key === line.line_id);
    return tax ? (creditView(tax, line)?.unclaimed ?? false) : false;
  });

/** A changed line set that keeps what a person said about other lines' credit:
 * the server replaces every line, so an answer left out would be lost. */
export function keepingCredit(
  payload: JsonRecord[],
  lines: readonly DocumentLine[],
  change?: { ordinal: number; reason: string | null },
): JsonRecord[] {
  const byOrdinal = [...lines].sort((a, b) => a.ordinal - b.ordinal);
  return payload.map((entry, index) => {
    const line = byOrdinal[index];
    if (change && line?.ordinal === change.ordinal) {
      // Whatever the shared line set carries, this line's answer is this one.
      const rest = { ...entry };
      delete rest.itc_override;
      return change.reason === null
        ? rest
        : {
            ...rest,
            itc_override: { outcome: "ELIGIBLE", reason: change.reason.trim() },
          };
    }
    const held = line?.detail?.itc_override;
    return held ? { ...entry, itc_override: held } : entry;
  });
}

/** Claims the GST of one line with a reason, or with `reason: null` leaves it
 * to the rules again. */
export async function setLineCredit(
  input: {
    headerId: string;
    version: number;
    bookId: string | null;
    lines: readonly DocumentLine[];
    preview: DraftTaxPreview;
    ordinal: number;
    reason: string | null;
  },
  key: string,
): Promise<void> {
  const { receipt } = await financeV2Api.commandWithRecovery(
    "commercial.document.update",
    {
      header_id: input.headerId,
      expected_version: input.version,
      lines: keepingCredit(
        lineSetPayload(input.lines, input.preview),
        input.lines,
        { ordinal: input.ordinal, reason: input.reason },
      ),
    },
    key,
    input.bookId ? { headers: { "x-book-id": input.bookId } } : {},
  );
  if (receipt?.state !== "SUCCEEDED")
    throw new CommandRefused(
      receipt?.error_reason ?? receipt?.error_code ?? "",
    );
}

const REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /itc_override_reason_required/,
    `Give a reason of at least ${REASON_MIN} characters.`,
  ],
  [
    /itc_override_under_composition/,
    "Nothing is claimed under the composition scheme.",
  ],
  [
    /itc_override_requires_pack_upgrade/,
    "Your GST rules do not check credit yet. Update the registration on the web first.",
  ],
  [/tax_input_person_only/, "Only a person may decide this."],
  [
    /document_not_draft/,
    "This bill is already in the books, so its tax is settled.",
  ],
  [
    /VERSION_CONFLICT|version_conflict/,
    "This bill changed since you opened it. Try again.",
  ],
  [/capability:/, "Your role here can’t do this."],
];

/** Why a change to a bill's tax was refused, or null without words for it. */
export function creditRefusal(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  return REFUSALS.find(([code]) => code.test(text))?.[1] ?? null;
}

// ---------------------------------------------------------------------------
// reverse charge, TDS and TCS
// ---------------------------------------------------------------------------

export interface TaxCharge {
  label: string;
  amount: string | null;
  note: string | null;
}

const trimRate = (rate: string) =>
  rate.includes(".") ? rate.replace(/0+$/, "").replace(/\.$/, "") : rate;

const RATE_NOTE: Record<string, string> = {
  NO_PAN: "Higher rate: no PAN on record.",
};

function problemWords(problem: string): string {
  if (/not_in_force/.test(problem)) return "Not in force on this date.";
  if (/section_unknown/.test(problem))
    return "This section is not in your list.";
  if (/not_enabled/.test(problem)) return "Not set up in this workspace.";
  if (/foreign_currency/.test(problem))
    return "Worked out only on documents in the books’ currency.";
  return "It could not be worked out. Check it on the web.";
}

const joined = (...parts: (string | null | false | undefined)[]) =>
  parts.filter(Boolean).join(" ") || null;

/** What a draft's reverse charge, TDS and TCS come to, where they apply. */
export function draftCharges(
  preview: DraftTaxPreview,
  currency: string,
): TaxCharge[] {
  const header = indiaHeader(preview);
  const out: TaxCharge[] = [];
  const self = preview.self_assessed_total;
  if (self && !ZERO.test(self))
    out.push({
      label: "Reverse charge",
      amount: self,
      note: "You owe this GST, not the supplier.",
    });
  const tds = header.withholding ?? null;
  if (tds && "none_reason" in tds)
    out.push({ label: "No TDS", amount: null, note: tds.none_reason });
  else if (tds && hasWithholdingProblem(tds))
    out.push({
      label: `TDS ${tds.section}`,
      amount: null,
      note: problemWords(tds.problem),
    });
  else if (tds && "net_payable" in tds) {
    out.push({
      label: `TDS ${tds.section} · ${trimRate(tds.rate)}%`,
      amount: tds.amount,
      note: joined(
        tds.below_threshold && "Below the threshold.",
        RATE_NOTE[tds.rate_source],
        tds.certificate_number && `Certificate ${tds.certificate_number}.`,
        tds.catch_up_suggestion &&
          `${formatMoney(tds.catch_up_suggestion, currency)} of earlier bills this year had no TDS.`,
        tds.approximate && "Rate not verified.",
      ),
    });
    out.push({
      label: "To pay the vendor",
      amount: tds.net_payable,
      note: null,
    });
  }
  const tcs = header.collection ?? null;
  if (tcs && hasWithholdingProblem(tcs))
    out.push({
      label: `TCS ${tcs.section}`,
      amount: null,
      note: problemWords(tcs.problem),
    });
  else if (tcs && "total_due" in tcs) {
    out.push({
      label: `TCS ${tcs.section} · ${trimRate(tcs.rate)}%`,
      amount: tcs.amount,
      note: joined(
        tcs.below_threshold && "Below the threshold.",
        RATE_NOTE[tcs.rate_source],
        tcs.approximate && "Rate not verified.",
      ),
    });
    out.push({ label: "Total with TCS", amount: tcs.total_due, note: null });
  }
  return out;
}

/** The same for an issued document, as it was frozen when it issued. */
export function issuedCharges(
  facts: { reverse_charge: boolean } | null,
  withheld: DocumentWithholding | null,
): TaxCharge[] {
  const out: TaxCharge[] = [];
  if (facts?.reverse_charge)
    out.push({ label: "Reverse charge", amount: null, note: "Applies" });
  if (withheld)
    out.push({
      label: `${withheld.direction === "DEDUCT" ? "TDS" : "TCS"} ${withheld.section} · ${trimRate(withheld.rate)}%`,
      amount: withheld.amount,
      note: joined(
        withheld.below_threshold && "Below the threshold.",
        RATE_NOTE[withheld.rate_source],
        withheld.certificate_number &&
          `Certificate ${withheld.certificate_number}.`,
      ),
    });
  return out;
}

// ---------------------------------------------------------------------------
// where it applies
// ---------------------------------------------------------------------------

/** Whether this is an India workspace; undefined until that is known. */
export function useIndia(): boolean | undefined {
  const tenant = useActiveTenant();
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  return preferences.data ? preferences.data.country === "IN" : undefined;
}

/** Whether this workspace is registered for GST. */
export function useGstRegistered(): boolean {
  const tenant = useActiveTenant();
  const india = useIndia() === true;
  const registrations = useQuery({
    queryKey: [...workspaceKeys.taxRegistrations(tenant), "active"],
    staleTime: stale.accounts,
    enabled: india,
    queryFn: ({ signal }) => taxV2Api.registrations({}, { signal }),
  });
  return (registrations.data?.registrations ?? []).some(
    (r) => r.is_active && /gst/i.test(r.pack_id) && /^IN/i.test(r.jurisdiction),
  );
}

/** The frozen India facts of an issued document, empty where none apply. */
export function useIssuedCharges(
  headerId: string,
  issued: boolean,
): TaxCharge[] {
  const tenant = useActiveTenant();
  const enabled = useIndia() === true && issued && headerId !== "";
  const key = [...workspaceKeys.moneyDocument(headerId, tenant), "india"];
  const facts = useQuery({
    queryKey: [...key, "facts"],
    staleTime: stale.accounts,
    enabled,
    queryFn: ({ signal }) => indiaTaxApi.documentFacts(headerId, { signal }),
  });
  const withheld = useQuery({
    queryKey: [...key, "withheld"],
    staleTime: stale.accounts,
    enabled,
    queryFn: ({ signal }) =>
      indiaTaxApi.documentWithholding(headerId, { signal }),
  });
  return issuedCharges(facts.data?.facts ?? null, withheld.data ?? null);
}
