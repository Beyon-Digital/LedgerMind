//! Pure words for the tax of a draft invoice's lines on the phone (roadmap
//! Phase 5c, requirements 8.1, 8.4 and 8.5): how each line's tax was settled,
//! the candidates a person may choose for an unresolved line, and the sentence
//! for a refusal with what to do about it here. The sentences come from
//! `@finops/api-client` (`line-tax.ts`), the same ones the web shows. Money is
//! the server's text; nothing is added or parsed.

import {
  codeWordsOf,
  describeTaxRefusal,
  headerPlace,
  notTaxableWords,
  ratesInWords,
  taxDateLabel,
  taxSourceView,
  unresolvedWords,
  type DocumentTaxCodeOption,
  type DraftTaxPreview,
  type DraftTaxPreviewLine,
  type TaxSourceIcon,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";

import type { DocumentLine } from "./api";
import {
  creditView,
  draftCharges,
  type CreditView,
  type TaxCharge,
} from "../../lib/india-tax";

/** The glyphs the shared icon set has for each source; the label beside it
 * says the same in words, so the icon is never the only signal. */
const SOURCE_ICONS: Record<TaxSourceIcon, IconName> = {
  check: "check",
  pencil: "document",
  user: "customers",
  alert: "warning",
  minus: "close",
  undo: "back",
};

export const WEB_POINTER = "Open this invoice on the web to change it.";

export interface CodeChoice {
  code: string;
  /** The code's rates in words, empty when it has no components. */
  rates: string;
}

export interface LineTaxRow {
  lineId: string;
  ordinal: number;
  description: string;
  /** The code, or "No tax code" / "No tax code yet" when the line carries none. */
  heading: string;
  rates: string;
  /** The line's tax as the server's text: what the supplier charges, or on a
   * reverse-charge line what the business assesses on itself. */
  tax: string;
  source: { label: string; icon: IconName } | null;
  /** The reason a person gave for changing the books' answer. */
  reason: string | null;
  /** One sentence of why: the books' suggestion, why no tax applies, why the
   * line could not be settled, or that it is out of date. */
  notes: string[];
  unresolved: boolean;
  /** What a person may pick for an unresolved line: the candidates, or the
   * active codes when determination offered none. Empty for other lines. */
  choices: CodeChoice[];
  /** What becomes of a purchase line's GST, when the books say. */
  credit?: CreditView;
}

export interface TaxView {
  rows: LineTaxRow[];
  /** Reverse charge, TDS and TCS, where they apply. */
  charges?: TaxCharge[];
  /** The place of supply in words with where it came from, India workspaces. */
  place: string | null;
  /** `Tax worked out for 19 Nov 2026`, when the workspace determines. */
  taxDate: string | null;
}

function choice(option: DocumentTaxCodeOption): CodeChoice {
  return { code: option.code, rates: ratesInWords(option.components ?? []) };
}

function choicesFor(tax: DraftTaxPreviewLine): CodeChoice[] {
  const offered = tax.candidates.length > 0 ? tax.candidates : tax.other_codes;
  return offered.map(choice);
}

function notesFor(
  tax: DraftTaxPreviewLine,
  codeWords: (code: string) => string | null,
): string[] {
  const notes: string[] = [];
  if (tax.tax_source === "OVERRIDE" && tax.determined_tax_code) {
    const rates = codeWords(tax.determined_tax_code);
    notes.push(
      `The books suggested ${tax.determined_tax_code}${rates ? ` (${rates})` : ""}.`,
    );
  }
  if (tax.tax_source === "NOT_TAXABLE") {
    notes.push(notTaxableWords(tax.outcome_reason));
  }
  if (tax.tax_source === "UNRESOLVED") {
    notes.push(unresolvedWords(tax.outcome_reason));
  }
  if (tax.stale) {
    notes.push(
      "This tax is out of date for its tax date. Open this invoice on the web to work it out again.",
    );
  }
  return notes;
}

function headingFor(tax: DraftTaxPreviewLine): string {
  if (tax.tax_code) return tax.tax_code;
  return tax.tax_source === "UNRESOLVED" ? "No tax code yet" : "No tax code";
}

/** What the screen shows under "Tax": a row per line the books have something
 * to say about, in line order. A workspace that does not determine shows only
 * the lines that carry a code, with no source (requirement 8.1: as today). */
export function taxView(
  lines: readonly DocumentLine[],
  preview: DraftTaxPreview,
  currency = "",
): TaxView {
  const byLine = new Map(preview.lines.map((l) => [l.line_key, l]));
  const codeWords = codeWordsOf(preview);
  const rows: LineTaxRow[] = [];
  for (const line of [...lines].sort((a, b) => a.ordinal - b.ordinal)) {
    const tax = byLine.get(line.line_id);
    if (!tax) continue;
    if (!preview.tax.engaged && !tax.tax_code) continue;
    const source = taxSourceView(tax.tax_source);
    const unresolved = tax.tax_source === "UNRESOLVED";
    const reverseCharge = tax.charge_basis === "REVERSE_CHARGE";
    const credit = creditView(tax, line);
    const rates = ratesInWords(tax.components);
    rows.push({
      lineId: line.line_id,
      ordinal: line.ordinal,
      description: line.description,
      heading: headingFor(tax),
      rates: reverseCharge
        ? [rates, "Reverse charge"].filter(Boolean).join(" · ")
        : rates,
      tax: reverseCharge ? (tax.self_assessed ?? tax.tax) : tax.tax,
      source: source
        ? { label: source.label, icon: SOURCE_ICONS[source.icon] }
        : null,
      reason: tax.tax_reason,
      notes: notesFor(tax, codeWords),
      unresolved,
      choices: unresolved ? choicesFor(tax) : [],
      ...(credit ? { credit } : {}),
    });
  }
  let place: string | null = null;
  const where = headerPlace(preview.tax, preview.lines);
  if (preview.tax.engaged && where.kind === "known") {
    place = where.source
      ? `Place of supply: ${where.words}, ${where.source}.`
      : `Place of supply: ${where.words}.`;
  }
  const charges = draftCharges(preview, currency);
  return {
    rows,
    ...(charges.length > 0 ? { charges } : {}),
    place,
    taxDate: preview.tax.engaged
      ? `Tax worked out for ${taxDateLabel(preview.tax.tax_date)}.`
      : null,
  };
}

export interface FailureNotice {
  /** What went wrong, as a sentence naming the line. */
  sentence: string;
  /** What to do about it on this screen. */
  hint: string | null;
  /** The refusal was a tax refusal (not some other failure). */
  tax: boolean;
}

/** A failed issue or save in words. A tax refusal becomes its sentence with the
 * way to fix it on a phone: pick a code for an unresolved line below, or open
 * the invoice on the web for anything else. A failure that is not a tax
 * refusal is shown as the server worded it, with no hint. */
export function failureNotice(
  text: string,
  preview?: DraftTaxPreview | null,
): FailureNotice {
  if (text.includes("VERSION_CONFLICT")) {
    return {
      sentence: "This invoice changed since you opened it.",
      hint: "It has been reloaded below. Try again.",
      tax: false,
    };
  }
  const described = describeTaxRefusal(text, {
    action: "issue",
    ...(preview ? { codeWords: codeWordsOf(preview) } : {}),
  });
  if (!described) return { sentence: text, hint: null, tax: false };
  const kind = described.refusal.kind;
  const hint =
    kind === "unresolved"
      ? "Choose a tax code for each line marked below."
      : WEB_POINTER;
  return { sentence: described.sentence, hint, tax: true };
}

/** A bill registration refused by the tax rules, in words with the way to fix
 * it: the bill's draft is saved, and its tax is chosen on the web. `null` when
 * the failure is not a tax refusal, so the caller shows it as it is. */
export function billRefusalNotice(text: string): string | null {
  const described = describeTaxRefusal(text, { action: "register" });
  return described
    ? `${described.sentence} Open this bill on the web to choose its tax.`
    : null;
}
