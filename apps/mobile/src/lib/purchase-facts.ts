//! What a paid expense or a bank line bought, and what becomes of its GST
//! (`@finops/api-client/purchase-credit`). The figures are the server's: it
//! works out the same line saving would make, and nothing is added up here.

import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  creditView,
  creditWhyWords,
  indiaTaxRefusal,
  purchaseCredit,
  scaledMoney,
  statedReasonError,
  taxV2Api,
  type PurchaseFacts,
  type PurchasePreview,
} from "@finops/api-client";

import { tidyGstin, validGstin } from "./gstin";
import { hsnSacError } from "./items";
import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** What a person says about a purchase. Text as typed, "" for nothing said. */
export interface Bought {
  taxCode: string;
  itemId: string;
  /** HSN or SAC, when no item is chosen. */
  code: string;
  /** Their own answer, when they do not leave it to the rules. */
  answer: { outcome: "ELIGIBLE" | "INELIGIBLE"; reason: string } | null;
  /** Whose invoice a claim's line is for. Elsewhere the vendor says it. */
  supplier?: Supplier;
}

/** The supplier's own invoice behind a line of a claim, as typed. */
export interface Supplier {
  gstin: string;
  number: string;
  date: string;
}

export const NO_SUPPLIER: Supplier = { gstin: "", number: "", date: "" };

/** What is wrong with each part, once any of it is filled in: it is needed
 * whole, or not at all. `by` is the day the claim is handed in. */
export function supplierErrors(
  supplier: Supplier,
  by: string,
): Partial<Record<keyof Supplier, string>> {
  const gstin = tidyGstin(supplier.gstin);
  const number = supplier.number.trim();
  if (!gstin && !number && !supplier.date) return {};
  return {
    ...(validGstin(gstin)
      ? {}
      : { gstin: gstin ? "Check the GSTIN." : "Enter the GSTIN." }),
    ...(number ? {} : { number: "Enter the invoice number." }),
    ...(!supplier.date
      ? { date: "Enter the invoice date." }
      : supplier.date > by
        ? { date: "This is after the claim’s date." }
        : {}),
  };
}

const supplierGiven = (supplier: Supplier | undefined): boolean =>
  !!supplier &&
  !!(supplier.gstin.trim() || supplier.number.trim() || supplier.date);

export const NOTHING_SAID: Bought = {
  taxCode: "",
  itemId: "",
  code: "",
  answer: null,
};

/** The first thing to put right before this can be worked out or saved. */
export function boughtProblem(
  bought: Bought,
  partyId: string,
  /** The day a claim is handed in. */
  by = "9999-12-31",
): "vendor" | "code" | "supplier" | "reason" | null {
  if (!bought.taxCode) return null;
  if (!partyId) return "vendor";
  if (!bought.itemId && hsnSacError(bought.code)) return "code";
  if (
    bought.supplier &&
    Object.keys(supplierErrors(bought.supplier, by)).length > 0
  )
    return "supplier";
  if (bought.answer && statedReasonError(bought.answer.reason) !== null)
    return "reason";
  return null;
}

/** The fields both commands and both previews take, and none left empty. */
export function boughtFields(bought: Bought): PurchaseFacts & {
  tax_code?: string;
  supplier_invoice?: { gstin: string; number: string; date: string };
} {
  if (!bought.taxCode) return {};
  const code = bought.code.trim();
  return {
    tax_code: bought.taxCode,
    ...(bought.itemId
      ? { catalog_item_id: bought.itemId }
      : code
        ? { hsn_sac: code }
        : {}),
    ...(bought.answer
      ? {
          itc_override: {
            outcome: bought.answer.outcome,
            reason: bought.answer.reason.trim(),
          },
        }
      : {}),
    ...(bought.supplier && supplierGiven(bought.supplier)
      ? {
          supplier_invoice: {
            gstin: tidyGstin(bought.supplier.gstin),
            number: bought.supplier.number.trim(),
            date: bought.supplier.date,
          },
        }
      : {}),
  };
}

/** What is being paid: an expense not saved yet, a line of a statement, or a
 * line of a claim. */
export type Purchase =
  | { kind: "expense"; date: string; currency: string; amount: string }
  | { kind: "line"; bankLineId: string }
  | { kind: "claim"; date: string; currency: string; amount: string };

const ask = (
  purchase: Purchase,
  partyId: string,
  fields: ReturnType<typeof boughtFields>,
  signal: AbortSignal,
): Promise<PurchasePreview> =>
  purchase.kind === "expense"
    ? purchaseCredit.previewExpense(
        {
          expense_date: purchase.date,
          currency: purchase.currency,
          amount: purchase.amount,
          vendor_party_id: partyId,
          ...fields,
        },
        { signal },
      )
    : purchase.kind === "claim"
      ? purchaseCredit.previewClaimLine(
          {
            report_date: purchase.date,
            currency: purchase.currency,
            amount: purchase.amount,
            party_id: partyId,
            ...fields,
          },
          { signal },
        )
      : purchaseCredit.previewLine(
          { bank_line_id: purchase.bankLineId, party_id: partyId, ...fields },
          { signal },
        );

/** How long typing has to rest before the server is asked. */
const REST_MS = 350;

function useRested(value: string): string {
  const [rested, setRested] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setRested(value), REST_MS);
    return () => clearTimeout(timer);
  }, [value]);
  return rested;
}

export interface CreditPreview {
  data: PurchasePreview | undefined;
  /** Being worked out for what is on screen now. */
  pending: boolean;
  error: Error | null;
  refetch: () => void;
}

/** What saving would do with the GST, for exactly what is on screen: figures of
 * an earlier amount or code are never shown. */
export function useCreditPreview(
  purchase: Purchase | null,
  bought: Bought,
  partyId: string,
): CreditPreview {
  const tenant = useActiveTenant();
  const by = purchase?.kind === "claim" ? purchase.date : undefined;
  const problem = boughtProblem(bought, partyId, by);
  // An answer without its reason is not one yet: what the rules say still shows.
  const said = problem === "reason" ? { ...bought, answer: null } : bought;
  const ready =
    purchase !== null &&
    bought.taxCode !== "" &&
    (problem === null || problem === "reason");
  const fields = boughtFields(said);
  // The words of a reason change no figure.
  const about = JSON.stringify([
    purchase,
    partyId,
    { ...fields, itc_override: fields.itc_override?.outcome },
  ]);
  const rested = useRested(about) === about;
  const query = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "purchase-credit", about],
    staleTime: stale.feed,
    enabled: ready && rested,
    queryFn: ({ signal }) => ask(purchase!, partyId, fields, signal),
  });
  return {
    data: ready ? query.data : undefined,
    pending: ready && !query.data && (!rested || query.isFetching),
    error: ready && rested && !query.isFetching ? query.error : null,
    refetch: () => void query.refetch(),
  };
}

/** Whether it can be saved: no tax is stated, or what becomes of it was shown. */
export const creditShown = (
  bought: Bought,
  partyId: string,
  preview: CreditPreview,
  by?: string,
): boolean =>
  !bought.taxCode ||
  (boughtProblem(bought, partyId, by) === null && preview.data !== undefined);

const some = (amount: string | undefined) =>
  amount !== undefined && scaledMoney(amount) !== 0n;

export interface CreditOutcome {
  /** What the supplier charged, or what is owed on it under reverse charge. */
  tax: { label: string; amount: string };
  claimed: string | null;
  toCost: string | null;
  /** With the GST that goes to cost: what the account is charged. */
  cost: string | null;
  why: string;
  /** It goes to cost only because nobody has said enough. */
  undecided: boolean;
  /** What a person may answer instead. */
  change: "claim" | "decline" | null;
}

/** A preview in words, or null when there is no tax in it. */
export function creditOutcome(
  preview: PurchasePreview,
  bought: Bought,
  taxName: string,
): CreditOutcome | null {
  const own = some(preview.self_assessed);
  if (!own && !some(preview.tax)) return null;
  const credit = preview.input_credit ?? null;
  const why = preview.why ?? "NO_TAX";
  const toCost = some(preview.to_cost);
  const open = why === "UNDECIDED" && toCost;
  // Nothing finds a claim's tax in GSTR-2B but the supplier's own invoice.
  const unproven = !!bought.supplier && !supplierGiven(bought.supplier);
  const code = bought.itemId ? "" : bought.code.trim();
  return {
    tax: {
      label: own ? "Reverse charge" : taxName,
      amount: own ? preview.self_assessed : preview.tax,
    },
    claimed: preview.claimed ?? null,
    toCost: preview.to_cost ?? null,
    cost: preview.cost ?? null,
    why:
      open && code
        ? `Added to the cost: ${code} is too short to decide. Enter the full code.`
        : open && bought.itemId
          ? "Added to the cost: this item’s code does not decide it."
          : why === "RULE"
            ? `${creditView(credit)?.label ?? "Not creditable"}. Added to the cost.`
            : creditWhyWords(why, credit),
    undecided: open || why === "NO_SUPPLIER_INVOICE",
    // Without credit rules, and under composition, there is no answer to give.
    change:
      !credit || credit.overridden || why === "COMPOSITION"
        ? null
        : !toCost
          ? "decline"
          : unproven
            ? null
            : "claim",
  };
}

const REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /purchase_facts_need_a_bill/,
    "An item or a code needs a vendor and a tax code.",
  ],
  [/vendor_required_for_tax/, "Choose a vendor to use a tax code."],
  [/party_role_required/, "That contact is not a vendor. Choose another."],
  [/itc_override_needs_a_tax_code/, "Choose a tax code first."],
  [/item_not_active/, "That item is not in use. Choose another."],
  [/item_or_code_not_both/, "Choose an item or enter a code, not both."],
  [
    /tax_code_changes_total/,
    "That tax code changes the total. Choose another.",
  ],
  [/tax_code_not_active/, "That tax code is not in use. Choose another."],
  [/supplier_gstin_invalid/, "Check the supplier’s GSTIN."],
  [
    /supplier_gstin_is_your_own/,
    "That GSTIN is your own. Enter the supplier’s.",
  ],
  [/supplier_invoice_number_invalid/, "Check the supplier’s invoice number."],
  [
    /supplier_invoice_date_after_claim/,
    "The supplier’s invoice is dated after the claim.",
  ],
  [
    /itc_override_needs_supplier_invoice/,
    "To claim it, enter the supplier’s GSTIN, invoice number and date.",
  ],
  [
    /RATE_REQUIRED|foreign_currency/,
    "Only your books’ currency can be recorded here.",
  ],
];

/** Why a purchase was refused, or null when it is about something else. */
export function purchaseRefusal(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  const own = REFUSALS.find(([code]) => code.test(text))?.[1];
  if (own) return own;
  // It has one line, which nobody sees as a line.
  const words = indiaTaxRefusal(text)?.replace(/^(Line \d+|A line): /, "");
  return words ? words[0]!.toUpperCase() + words.slice(1) : null;
}

/** The same for a claim, whose lines are seen: which one it is about. */
export function claimRefusal(error: unknown): string | null {
  const words = purchaseRefusal(error);
  const line = /:(\d+)\b/.exec(
    error instanceof Error ? error.message : "",
  )?.[1];
  return words && line ? `Line ${line}: ${words}` : words;
}

/** The workspace's tax codes in use, as choices. */
export function useTaxCodes(enabled = true) {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: [...workspaceKeys.taxCodes(tenant), "profile"],
    staleTime: stale.tax,
    enabled,
    queryFn: ({ signal }) => taxV2Api.profile({ signal }),
  });
  return (profile.data?.codes ?? [])
    .filter((code) => code.is_active)
    .map((code) => ({
      value: code.code,
      label: code.code,
      subtitle: code.name,
    }));
}
