//! India tax on the phone, in the words the web uses
//! (`@finops/api-client/india-tax-words`): whether the GST on a purchase line can be
//! claimed and why, and what reverse charge, TDS and TCS do to a document.
//! Everything is the server's answer; no amount is worked out here. Setting up
//! registrations, sections and HSN lists stays on the web.

import {
  activeGstRegistration,
  creditPayload,
  creditView as sharedCreditView,
  financeV2Api,
  formatMoney,
  hasWithholdingProblem,
  indiaTaxApi,
  indiaTaxRefusal,
  lineCreditUndecided,
  lineGst,
  ratePercent,
  rateSourceWords,
  taxV2Api,
  type DocumentWithholding,
  type DraftTaxPreview,
  type DraftTaxPreviewLine,
  type WithholdingRateSource,
} from "@finops/api-client";
import { useQuery } from "@tanstack/react-query";

import { CommandRefused } from "./surface-commands";
import { getPreferences } from "./preferences";
import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";
import type { DocumentLine } from "../screens/money/api";

const isZeroText = (amount: string) => /^-?0*(\.0*)?$/.test(amount);

// ---------------------------------------------------------------------------
// input credit
// ---------------------------------------------------------------------------

export interface CreditView {
  label: string;
  /** Why, in a sentence or two. */
  why: string | null;
  /** The GST becomes cost, and nobody has decided that. */
  unclaimed: boolean;
  /** What a person may do about it on a draft. */
  change: "claim" | "undo" | null;
}

/** What becomes of a purchase line's GST in the shared words, with what a person
 * may do about it; null when there is none or the books say nothing about it. */
export function creditView(tax: DraftTaxPreviewLine): CreditView | null {
  const credit = tax.input_credit;
  const shared = sharedCreditView(credit);
  if (!credit || !shared || isZeroText(lineGst(tax))) return null;
  // Under the composition scheme nobody can claim anything.
  const fixed = credit.reason === "composition_taxpayer";
  return {
    label:
      credit.overridden && !shared.toCost ? "Claimed by you" : shared.label,
    why: shared.reason
      ? `Reason: ${shared.reason}`
      : (shared.missing ??
        (shared.toCost ? "Its GST is posted to cost." : null)),
    unclaimed: lineCreditUndecided(tax),
    change: credit.overridden
      ? "undo"
      : shared.toCost && !fixed
        ? "claim"
        : null,
  };
}

/** The lines whose GST would become cost without anybody having said so. */
export const unclaimedLines = (
  preview: DraftTaxPreview,
): DraftTaxPreviewLine[] => preview.lines.filter(lineCreditUndecided);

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
      lines: creditPayload(
        input.lines,
        input.preview,
        input.ordinal,
        input.reason === null
          ? null
          : { outcome: "ELIGIBLE", reason: input.reason },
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

/** Why a change to a bill's tax was refused, or null without words for it. */
export function creditRefusal(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  if (/document_not_draft/.test(text))
    return "This bill is already in the books, so its tax is settled.";
  if (/version_conflict/i.test(text))
    return "This bill changed since you opened it. Try again.";
  if (/capability:/.test(text)) return "Your role here can’t do this.";
  return indiaTaxRefusal(text);
}

// ---------------------------------------------------------------------------
// reverse charge, TDS and TCS
// ---------------------------------------------------------------------------

export interface TaxCharge {
  label: string;
  amount: string | null;
  note: string | null;
}

/** A rate that needs saying why it is what it is. */
const rateNote = (
  source: WithholdingRateSource,
  certificate?: string | null,
) =>
  source === "DEDUCTEE_KIND"
    ? null
    : `${rateSourceWords(source, certificate ?? null)}.`;

const problemWords = (problem: string): string =>
  indiaTaxRefusal(problem) ??
  "It could not be worked out. Check it on the web.";

const joined = (...parts: (string | null | false | undefined)[]) =>
  parts.filter(Boolean).join(" ") || null;

/** What a draft's reverse charge, TDS and TCS come to, where they apply. */
export function draftCharges(
  preview: DraftTaxPreview,
  currency: string,
): TaxCharge[] {
  const header = preview.tax;
  const out: TaxCharge[] = [];
  const self = preview.self_assessed_total;
  if (self && !isZeroText(self))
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
      label: `TDS ${tds.section} · ${ratePercent(tds.rate)}`,
      amount: tds.amount,
      note: joined(
        tds.below_threshold && "Below the threshold.",
        rateNote(tds.rate_source, tds.certificate_number),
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
      label: `TCS ${tcs.section} · ${ratePercent(tcs.rate)}`,
      amount: tcs.amount,
      note: joined(
        tcs.below_threshold && "Below the threshold.",
        rateNote(tcs.rate_source),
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
      label: `${withheld.direction === "DEDUCT" ? "TDS" : "TCS"} ${withheld.section} · ${ratePercent(withheld.rate)}`,
      amount: withheld.amount,
      note: joined(
        withheld.below_threshold && "Below the threshold.",
        rateNote(withheld.rate_source, withheld.certificate_number),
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
  return activeGstRegistration(registrations.data?.registrations) !== null;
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
