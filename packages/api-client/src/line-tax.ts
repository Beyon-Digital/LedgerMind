//! Pure words and payloads for the tax of a draft document's lines (roadmap
//! Phase 5c, requirements 8.1 and 8.2): how a line's tax was settled, the
//! sentences for every refusal of sections 3 and 4, rates in words, the place
//! of supply, and the exact `commercial.document.update` line set that keeps
//! every line's stored choice. No money is added or parsed here; amounts stay
//! the server's text.

import type {
  DocumentPlaceOfSupply,
  DocumentTaxCodeOption,
  DocumentTaxSource,
  DraftLineTax,
  DraftTaxHeader,
  DraftTaxPreview,
  DraftTaxPreviewLine,
} from "./tax-v2";
import type { JsonRecord } from "./finance-v2";
import type { ItcOverride } from "./india-tax";
import { indiaTaxRefusal } from "./india-tax-words";

/** A stored document line as `commercial/list_lines` returns it: the fields a
 * saved tax choice and a line-set update need. Web and native each type their
 * own wider row; both satisfy this. */
export interface StoredDocumentLine {
  line_id: string;
  ordinal: number;
  description: string;
  catalog_item_id: string | null;
  quantity: string;
  unit_price: string;
  discount_percent: string;
  tax_code: string | null;
  tax_mode: string | null;
  uom_code: string | null;
  account_id: string | null;
  dimension_set_id: string | null;
  /** Where the line came from; a correction names the original's line here. */
  source_line_ref: string | null;
}

// ---------------------------------------------------------------------------
// dates and rates
// ---------------------------------------------------------------------------

const MONTHS = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
] as const;

/** `2025-08-14` as `14 Aug 2025`. Read from the text, never through a time
 * zone, so the date a person sees is the date the books use. */
export function taxDateLabel(iso: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso);
  const month = match ? MONTHS[Number(match[2]) - 1] : undefined;
  if (!match || !month) return iso;
  return `${Number(match[3])} ${month} ${match[1]}`;
}

/** `9.0000` as `9`, `2.5000` as `2.5`. Text in, text out. */
function trimRate(rate: string): string {
  const text = rate.trim();
  return text.includes(".") ? text.replace(/0+$/, "").replace(/\.$/, "") : text;
}

/** A code's components in words: `CGST 9% + SGST 9%`. Empty when the code has
 * none, so the caller falls back to the code itself. */
export function ratesInWords(
  components: readonly { name: string; rate: string }[],
): string {
  return components.map((c) => `${c.name} ${trimRate(c.rate)}%`).join(" + ");
}

/** `GST18 (CGST 9% + SGST 9%)`, or just the code when it has no components. */
export function codeWithRates(option: DocumentTaxCodeOption): string {
  const words = ratesInWords(option.components ?? []);
  return words ? `${option.code} (${words})` : option.code;
}

// ---------------------------------------------------------------------------
// how a line's tax was settled
// ---------------------------------------------------------------------------

export type TaxSourceIcon =
  | "check"
  | "pencil"
  | "user"
  | "alert"
  | "minus"
  | "undo";

export interface TaxSourceView {
  label: string;
  icon: TaxSourceIcon;
}

const SOURCE_VIEWS: Record<
  Exclude<DocumentTaxSource, "NOT_DETERMINED">,
  TaxSourceView
> = {
  DETERMINED: { label: "Set from item and place of supply", icon: "check" },
  OVERRIDE: { label: "Changed by you", icon: "pencil" },
  MANUAL: { label: "Chosen by you", icon: "user" },
  UNRESOLVED: { label: "Choose a tax code for this line", icon: "alert" },
  NOT_TAXABLE: { label: "No tax", icon: "minus" },
  ORIGINAL: { label: "Same as the original document", icon: "undo" },
};

/** The source as text and an icon, never colour alone. A line that belongs to
 * a workspace with no determining registration (`NOT_DETERMINED`, or saved
 * before determination) shows its code as before, with no source. */
export function taxSourceView(
  source: DocumentTaxSource | null,
): TaxSourceView | null {
  if (source === null || source === "NOT_DETERMINED") return null;
  return SOURCE_VIEWS[source];
}

export function taxSourceLabel(
  source: DocumentTaxSource | null,
): string | null {
  return taxSourceView(source)?.label ?? null;
}

/** Why no document tax applies to a line. */
export function notTaxableWords(reason: string | null): string {
  switch (reason) {
    case "supplier_not_charging_gst":
      return "The supplier does not charge GST.";
    case "import_outside_document_tax":
      return "Tax on imports is paid on the bill of entry, not on this document.";
    default:
      return "No tax applies to this line.";
  }
}

/** Why the books could not settle a line. */
export function unresolvedWords(reason: string | null): string {
  if (reason === null) return "The books could not settle this line.";
  if (reason.startsWith("missing_fact:")) {
    switch (reason.slice("missing_fact:".length)) {
      case "item_category":
        return "The item has no tax category.";
      case "place_of_supply":
        return "The place of supply is not known.";
      case "home_state":
        return "Your registration's state is not known.";
      default:
        return "Something the books need is missing.";
    }
  }
  if (reason === "no_candidate")
    return "No tax code is in force for it on the tax date.";
  if (reason.startsWith("ambiguous")) return "More than one tax code fits.";
  return "The books could not settle this line.";
}

/** Whether a Change action belongs on a line: lines taken from an
 * expense claim, and lines of a workspace that does not determine, are not
 * edited here. */
export function canChangeLineTax(line: DraftLineTax): boolean {
  return (
    line.tax_source !== null &&
    line.tax_source !== "NOT_DETERMINED" &&
    (line.outcome === "determined" ||
      line.outcome === "not_taxable" ||
      line.outcome === "unresolved" ||
      line.outcome === "original")
  );
}

// ---------------------------------------------------------------------------
// refusals
// ---------------------------------------------------------------------------

export type TaxRefusalKind =
  | "unresolved"
  | "determination_changed"
  | "override_reason_required"
  | "code_not_applicable"
  | "choice_conflict"
  | "code_unknown"
  | "code_inactive"
  | "code_not_in_force"
  | "original_unreadable"
  | "place_of_supply_invalid"
  | "place_of_supply_reason_required"
  | "reverse_charge_mixed"
  | "reverse_charge_inclusive"
  | "reverse_charge_on_sale"
  /** One of India's rules on credit, reverse charge, withholding or the
   * composition scheme; only the sentence says which. */
  | "india_rule";

export interface TaxRefusal {
  kind: TaxRefusalKind;
  /** The line ordinals the refusal names, in order. */
  ordinals: number[];
  code: string | null;
  before: string | null;
  after: string | null;
  /** The issue date of a changed determination, or the date a code is out of force. */
  date: string | null;
}

export interface RefusalContext {
  /** What was refused; the sentence says what to do before trying again. */
  action?: "issue" | "register";
  /** A code's rates in words, when the screen knows the code. */
  codeWords?: (code: string) => string | null;
}

function ordinalsOf(text: string | undefined): number[] {
  return (text ?? "")
    .split(",")
    .map((part) => Number.parseInt(part, 10))
    .filter((n) => Number.isInteger(n) && n > 0);
}

/** Read one refusal token such as `tax_unresolved:2,3`. `null` for anything
 * that is not a refusal of sections 3 and 4. */
export function parseTaxRefusal(token: string): TaxRefusal | null {
  const parts = token.split(":");
  const name = parts[0] ?? "";
  const blank = {
    ordinals: [],
    code: null,
    before: null,
    after: null,
    date: null,
  };
  if (
    name === "place_of_supply_invalid" ||
    name === "place_of_supply_reason_required" ||
    name === "reverse_charge_mixed" ||
    name === "reverse_charge_inclusive"
  ) {
    return { kind: name, ...blank };
  }
  if (name === "reverse_charge_on_sale") {
    return { kind: name, ...blank, ordinals: ordinalsOf(parts[1]) };
  }
  const ordinals = ordinalsOf(parts[1]);
  if (ordinals.length === 0) return null;
  switch (name) {
    case "tax_unresolved":
      return { kind: "unresolved", ...blank, ordinals };
    case "tax_determination_changed":
      if (parts.length < 5) return null;
      return {
        kind: "determination_changed",
        ordinals,
        code: null,
        before: parts[2] ?? null,
        after: parts[3] ?? null,
        date: parts[4] ?? null,
      };
    case "tax_override_reason_required":
      return {
        kind: "override_reason_required",
        ...blank,
        ordinals,
        before: parts[2] ?? null,
      };
    case "tax_code_not_applicable":
      return {
        kind: "code_not_applicable",
        ...blank,
        ordinals,
        code: parts[2] ?? null,
      };
    case "tax_choice_conflict":
      return { kind: "choice_conflict", ...blank, ordinals };
    case "tax_code_unknown":
      return {
        kind: "code_unknown",
        ...blank,
        ordinals,
        code: parts[2] ?? null,
      };
    case "tax_code_inactive":
      return {
        kind: "code_inactive",
        ...blank,
        ordinals,
        code: parts[2] ?? null,
      };
    case "tax_code_not_in_force":
      return {
        kind: "code_not_in_force",
        ...blank,
        ordinals,
        code: parts[2] ?? null,
        date: parts[3] ?? null,
      };
    case "tax_original_unreadable":
      return {
        kind: "original_unreadable",
        ...blank,
        ordinals,
        code: parts[2] ?? null,
      };
    default:
      return null;
  }
}

const TOKEN_IN_TEXT =
  /\b(?:tax_[a-z_]+:[^\s]+|place_of_supply_(?:invalid|reason_required)|reverse_charge_on_sale:[^\s]+|reverse_charge_(?:mixed|inclusive))/;

/** The refusal inside a failure message, when there is one. A receipt's reason
 * is the bare token; a transport error can wrap it in a longer message. */
export function findTaxRefusal(
  text: string | null | undefined,
): TaxRefusal | null {
  if (!text) return null;
  const found = TOKEN_IN_TEXT.exec(text)?.[0];
  if (!found) return null;
  return parseTaxRefusal(found.replace(/[.,;)]+$/, ""));
}

function lineWords(ordinals: readonly number[]): string {
  if (ordinals.length === 1) return `Line ${ordinals[0]}`;
  const head = ordinals.slice(0, -1).join(", ");
  return `Lines ${head} and ${ordinals[ordinals.length - 1]}`;
}

function outcomeWords(token: string | null, ctx: RefusalContext): string {
  if (token === "not_taxable") return "no tax";
  if (token === null || token === "unresolved" || token === "unknown")
    return "not decided";
  return ctx.codeWords?.(token) ?? token;
}

/** The sentence for a refusal token, naming the line or lines and what to do.
 * `null` when the token is not one of sections 3 and 4. */
export function refusalSentence(
  token: string,
  ctx: RefusalContext = {},
): string | null {
  const refusal = parseTaxRefusal(token);
  return refusal ? sentenceFor(refusal, ctx) : null;
}

function sentenceFor(refusal: TaxRefusal, ctx: RefusalContext): string {
  const doing = ctx.action === "register" ? "registering" : "issuing";
  const line = lineWords(refusal.ordinals);
  const code = refusal.code ?? "that code";
  const date = refusal.date ? taxDateLabel(refusal.date) : "the tax date";
  switch (refusal.kind) {
    case "unresolved":
      return `${line} ${refusal.ordinals.length === 1 ? "needs" : "need"} a tax code before you can ${
        ctx.action === "register" ? "register" : "issue"
      }.`;
    case "determination_changed": {
      const now = outcomeWords(refusal.after, ctx);
      const was = outcomeWords(refusal.before, ctx);
      const known =
        refusal.before !== null &&
        !["unresolved", "unknown"].includes(refusal.before);
      const body =
        refusal.after === "unresolved"
          ? `can no longer be worked out automatically (it was ${was})`
          : known
            ? `is ${now}, not ${was}`
            : `is ${now}`;
      return `${line}'s tax for ${date} ${body}. Review the tax for that date before ${doing}.`;
    }
    case "override_reason_required": {
      const suggested = refusal.before;
      const why =
        suggested === "not_taxable"
          ? "No tax applies to this line"
          : suggested === "unresolved"
            ? "The books could not settle this line"
            : `The books suggest ${outcomeWords(suggested, ctx)}`;
      return `${line} needs a reason. ${why}, so a different choice has to say why.`;
    }
    case "code_not_applicable":
      return `${code} cannot be used on ${line.toLowerCase()} here. Choose one of the codes offered for it.`;
    case "choice_conflict":
      return `${line} has both a tax code and no tax. Choose one of them.`;
    case "code_unknown":
      return `${line} uses tax code ${code}, which is not set up in this workspace. Choose another code.`;
    case "code_inactive":
      return `Tax code ${code} on ${line.toLowerCase()} is no longer active. Choose another code.`;
    case "code_not_in_force":
      return `Tax code ${code} on ${line.toLowerCase()} was not in force on ${date}. Choose another code or change the tax date.`;
    case "original_unreadable":
      return `The original tax of ${line.toLowerCase()} cannot be read, so it cannot mirror it. Choose a tax code for the line.`;
    case "place_of_supply_invalid":
      return "That place of supply is not valid. Choose a state or Outside India.";
    case "place_of_supply_reason_required":
      return "Say why you are changing the place of supply.";
    case "reverse_charge_mixed":
      return "This bill has reverse-charge lines and lines the supplier charges tax on. A supplier bills one way or the other: split it into two bills.";
    case "reverse_charge_inclusive":
      return "A reverse-charge line cannot be priced including tax. Enter the amount the supplier billed.";
    case "reverse_charge_on_sale":
      return `${refusal.ordinals.length > 0 ? line : "A line"} uses a reverse-charge purchase code, which cannot go on a sale. Choose another code.`;
    case "india_rule":
      return "";
  }
}

export type RefusalAction =
  | { kind: "choose_code"; label: "Choose a tax code"; ordinal: number }
  | { kind: "review_date"; label: string; date: string };

export interface DescribedRefusal {
  refusal: TaxRefusal;
  sentence: string;
  action: RefusalAction | null;
}

/** The action that fixes a refusal: pick a code for the first line it names,
 * or review the tax for the issue date. `null` when the person fixes it where
 * they are already (a reason, the place of supply). */
export function refusalAction(refusal: TaxRefusal): RefusalAction | null {
  const first = refusal.ordinals[0];
  switch (refusal.kind) {
    case "determination_changed":
      return refusal.date
        ? {
            kind: "review_date",
            label: `Review tax for ${taxDateLabel(refusal.date)}`,
            date: refusal.date,
          }
        : null;
    case "unresolved":
    case "code_not_applicable":
    case "choice_conflict":
    case "code_unknown":
    case "code_inactive":
    case "code_not_in_force":
    case "original_unreadable":
      return first === undefined
        ? null
        : { kind: "choose_code", label: "Choose a tax code", ordinal: first };
    case "reverse_charge_on_sale":
      return first === undefined
        ? null
        : { kind: "choose_code", label: "Choose a tax code", ordinal: first };
    case "override_reason_required":
    case "place_of_supply_invalid":
    case "place_of_supply_reason_required":
    case "reverse_charge_mixed":
    case "reverse_charge_inclusive":
    case "india_rule":
      return null;
  }
}

/** The sentence and action for a failure message, or `null` when it is not a
 * tax refusal and the caller shows the message as it is. */
export function describeTaxRefusal(
  text: string | null | undefined,
  ctx: RefusalContext = {},
): DescribedRefusal | null {
  const refusal = findTaxRefusal(text);
  if (!refusal) {
    const sentence = indiaTaxRefusal(text);
    return sentence
      ? {
          refusal: {
            kind: "india_rule",
            ordinals: [],
            code: null,
            before: null,
            after: null,
            date: null,
          },
          sentence,
          action: null,
        }
      : null;
  }
  return {
    refusal,
    sentence: sentenceFor(refusal, ctx),
    action: refusalAction(refusal),
  };
}

// ---------------------------------------------------------------------------
// place of supply
// ---------------------------------------------------------------------------

/** India's GST state and union-territory codes, as the books use them. */
export const GST_STATES: readonly { code: string; name: string }[] = [
  { code: "01", name: "Jammu and Kashmir" },
  { code: "02", name: "Himachal Pradesh" },
  { code: "03", name: "Punjab" },
  { code: "04", name: "Chandigarh" },
  { code: "05", name: "Uttarakhand" },
  { code: "06", name: "Haryana" },
  { code: "07", name: "Delhi" },
  { code: "08", name: "Rajasthan" },
  { code: "09", name: "Uttar Pradesh" },
  { code: "10", name: "Bihar" },
  { code: "11", name: "Sikkim" },
  { code: "12", name: "Arunachal Pradesh" },
  { code: "13", name: "Nagaland" },
  { code: "14", name: "Manipur" },
  { code: "15", name: "Mizoram" },
  { code: "16", name: "Tripura" },
  { code: "17", name: "Meghalaya" },
  { code: "18", name: "Assam" },
  { code: "19", name: "West Bengal" },
  { code: "20", name: "Jharkhand" },
  { code: "21", name: "Odisha" },
  { code: "22", name: "Chhattisgarh" },
  { code: "23", name: "Madhya Pradesh" },
  { code: "24", name: "Gujarat" },
  { code: "26", name: "Dadra and Nagar Haveli and Daman and Diu" },
  { code: "27", name: "Maharashtra" },
  { code: "29", name: "Karnataka" },
  { code: "30", name: "Goa" },
  { code: "31", name: "Lakshadweep" },
  { code: "32", name: "Kerala" },
  { code: "33", name: "Tamil Nadu" },
  { code: "34", name: "Puducherry" },
  { code: "35", name: "Andaman and Nicobar Islands" },
  { code: "36", name: "Telangana" },
  { code: "37", name: "Andhra Pradesh" },
  { code: "38", name: "Ladakh" },
  { code: "97", name: "Other Territory" },
  { code: "99", name: "Centre Jurisdiction" },
];

/** `Maharashtra (27)` for a state code; the code alone when it is not listed. */
export function stateLabel(code: string): string {
  const name = GST_STATES.find((s) => s.code === code)?.name;
  return name ? `${name} (${code})` : code;
}

const SOURCE_WORDS: Record<string, string> = {
  override: "set by you",
  shipping_address: "from the shipping address",
  billing_address: "from the billing address",
  registered_address: "from the registered address",
  gstin: "from the GSTIN",
  home_state: "taken as your own state",
};

/** One place of supply in words: `Maharashtra (27)` or `Outside India`. */
export function placeWords(
  place: Pick<DocumentPlaceOfSupply, "country" | "region">,
): string | null {
  if (place.region) return stateLabel(place.region);
  if (place.country && place.country !== "IN") return "Outside India";
  return null;
}

export type HeaderPlace =
  | {
      kind: "known";
      words: string;
      source: string;
      reason: string | null;
      override: boolean;
    }
  | { kind: "varies" }
  | { kind: "unknown" };

/** The draft's place of supply for the header row: the override when there is
 * one, else the one place every line shares. Lines of goods and services can
 * differ; the row then says so and each line shows its own. */
export function headerPlace(
  header: DraftTaxHeader,
  lines: readonly DraftTaxPreviewLine[],
): HeaderPlace {
  const override = header.place_of_supply_override;
  if (override) {
    return {
      kind: "known",
      words:
        override.value === "export"
          ? "Outside India"
          : stateLabel(override.value),
      source: SOURCE_WORDS.override ?? "",
      reason: override.reason,
      override: true,
    };
  }
  const known: { words: string; source: string }[] = [];
  for (const line of lines) {
    const words = line.place_of_supply
      ? placeWords(line.place_of_supply)
      : null;
    if (words && line.place_of_supply)
      known.push({ words, source: line.place_of_supply.source });
  }
  const first = known[0];
  if (!first) return { kind: "unknown" };
  if (known.some((k) => k.words !== first.words)) return { kind: "varies" };
  return {
    kind: "known",
    words: first.words,
    source: SOURCE_WORDS[first.source] ?? "",
    reason: null,
    override: false,
  };
}

// ---------------------------------------------------------------------------
// choices and the update payload
// ---------------------------------------------------------------------------

/** What a person picks for a line: let the books decide again, a code, or no tax. */
export type LineChoice =
  | { kind: "auto" }
  | { kind: "code"; code: string }
  | { kind: "no_tax" };

export const REASON_MAX = 500;

/** The value a Select holds for a choice. */
export function choiceValue(choice: LineChoice): string {
  return choice.kind === "code" ? `code:${choice.code}` : choice.kind;
}

export function parseChoiceValue(value: string): LineChoice {
  if (value.startsWith("code:"))
    return { kind: "code", code: value.slice("code:".length) };
  return value === "no_tax" ? { kind: "no_tax" } : { kind: "auto" };
}

export interface ChoiceOption {
  value: string;
  label: string;
}

export interface ChoiceModel {
  /** The choice that lets the books decide, when determination reached an
   * outcome for this line; `null` for an unresolved line. */
  recommended: LineChoice | null;
  options: ChoiceOption[];
  /** The choice a line already carries, so the dialog opens on it; `null`
   * for an unresolved line, where nothing is picked for the person. */
  current: LineChoice | null;
}

function option(code: DocumentTaxCodeOption, prefix = ""): ChoiceOption {
  return {
    value: `code:${code.code}`,
    label: `${prefix}${codeWithRates(code)}`,
  };
}

/** The dialog's options for one line, the books' own outcome first. A line
 * that mirrors its original offers "keep the original" instead. */
export function choiceModel(line: DraftTaxPreviewLine): ChoiceModel {
  const candidateCodes = new Set(line.candidates.map((c) => c.code));
  const others = line.other_codes.filter((c) => !candidateCodes.has(c.code));
  const options: ChoiceOption[] = [];
  let recommended: LineChoice | null = null;

  if (line.outcome === "determined" && line.candidates[0]) {
    recommended = { kind: "auto" };
    options.push({
      value: "auto",
      label: `Recommended: ${codeWithRates(line.candidates[0])}`,
    });
  } else if (line.outcome === "not_taxable") {
    recommended = { kind: "auto" };
    options.push({ value: "auto", label: "Recommended: no tax" });
  } else if (line.outcome === "original") {
    recommended = { kind: "auto" };
    const original = line.tax_code ?? null;
    options.push({
      value: "auto",
      label: original
        ? `Same as the original: ${original}`
        : "Same as the original: no tax",
    });
  } else {
    line.candidates.forEach((c) => options.push(option(c, "Suggested: ")));
  }
  const listed = new Set(options.map((o) => o.value));
  for (const code of others) {
    if (!listed.has(`code:${code.code}`)) options.push(option(code));
  }
  if (line.outcome !== "not_taxable")
    options.push({ value: "no_tax", label: "No tax" });

  let current: LineChoice | null = recommended;
  if (line.tax_source === "OVERRIDE" || line.tax_source === "MANUAL") {
    current = line.tax_code
      ? { kind: "code", code: line.tax_code }
      : { kind: "no_tax" };
  }
  const offered = new Set(options.map((o) => o.value));
  if (current && !offered.has(choiceValue(current))) current = recommended;
  return { recommended, options, current };
}

/** The reason is asked for exactly when a determined outcome exists and the
 * person picks something other than it (requirement 3.3). */
export function reasonRequired(
  model: ChoiceModel,
  choice: LineChoice,
): boolean {
  return (
    model.recommended !== null &&
    choiceValue(choice) !== choiceValue(model.recommended)
  );
}

/** The problem with a written reason, or `null` when it is fine. `what` names
 * what is being changed, for the sentence. */
export function reasonError(
  reason: string,
  what = "this line's tax",
): string | null {
  const trimmed = reason.trim();
  if (trimmed.length === 0) return `Say why you are changing ${what}.`;
  if (trimmed.length > REASON_MAX)
    return `Keep the reason to ${REASON_MAX} characters or fewer.`;
  return null;
}

const ZERO_PERCENT = /^0+(\.0+)?$/;

/** What a line already carries, as the update payload states it, so saving
 * one line's choice never changes another's: an override or a manual choice
 * keeps its code (or "no tax") and its reason, a line the books settled is
 * settled again, and a line from before determination keeps its code. */
function stored(
  line: StoredDocumentLine,
  tax: DraftLineTax | undefined,
): JsonRecord {
  const source = tax?.tax_source ?? null;
  if (source === "OVERRIDE" || source === "MANUAL") {
    const noTax: JsonRecord =
      line.tax_code === null ? { tax_choice: "NO_TAX" } : {};
    const why: JsonRecord = tax?.tax_reason
      ? { tax_reason: tax.tax_reason }
      : {};
    return { tax_code: line.tax_code, ...noTax, ...why };
  }
  if (source === null || source === "NOT_DETERMINED")
    return { tax_code: line.tax_code };
  return { tax_code: null };
}

function chosen(choice: LineChoice, reason: string): JsonRecord {
  const text = reason.trim();
  const why: JsonRecord = text ? { tax_reason: text } : {};
  switch (choice.kind) {
    case "auto":
      return { tax_code: null };
    case "code":
      return { tax_code: choice.code, ...why };
    case "no_tax":
      return { tax_code: null, tax_choice: "NO_TAX", ...why };
  }
}

/** Everything a stored line carries besides what a form edits (description,
 * quantity, unit price, item, unit): its discount, tax mode, account,
 * dimension set and source reference, and how its tax was settled. A page that
 * rewrites a draft's lines spreads this onto each line it keeps, so a reasoned
 * override or a manual choice survives an edit of something else. */
export function carriedLineFields(
  line: StoredDocumentLine,
  preview: DraftTaxPreview,
): JsonRecord {
  const tax = preview.lines.find((l) => l.line_key === line.line_id);
  return { ...untouched(line), ...stored(line, tax), ...creditOverride(tax) };
}

/** A person's own answer on a line's input credit, as the update payload states
 * it. A line sent without it goes back to what the rules decide, so every
 * payload that keeps a line keeps this too. */
function creditOverride(tax: DraftTaxPreviewLine | undefined): JsonRecord {
  const credit = tax?.input_credit;
  if (!credit?.overridden || credit.eligibility === "UNREVIEWED") return {};
  return {
    itc_override: {
      outcome: credit.eligibility,
      reason: credit.override_reason ?? "",
    },
  };
}

function untouched(line: StoredDocumentLine): JsonRecord {
  return {
    discount_percent: ZERO_PERCENT.test(line.discount_percent)
      ? null
      : line.discount_percent,
    tax_mode: line.tax_mode,
    account_id: line.account_id,
    dimension_set_id: line.dimension_set_id,
    source_line_ref: line.source_line_ref,
  };
}

/** The full line set for `commercial.document.update`, in line order, each
 * line's `source_line_ref` kept, with `change` applied to one line. */
export function lineSetPayload(
  lines: readonly StoredDocumentLine[],
  preview: DraftTaxPreview,
  change?: { ordinal: number; choice: LineChoice; reason: string },
): JsonRecord[] {
  const taxOf = new Map(preview.lines.map((l) => [l.line_key, l]));
  return [...lines]
    .sort((a, b) => a.ordinal - b.ordinal)
    .map((line) => ({
      catalog_item_id: line.catalog_item_id,
      description: line.description,
      quantity: line.quantity,
      unit_price: line.unit_price,
      uom_code: line.uom_code,
      ...untouched(line),
      ...(change && change.ordinal === line.ordinal
        ? chosen(change.choice, change.reason)
        : stored(line, taxOf.get(line.line_id))),
      ...creditOverride(taxOf.get(line.line_id)),
    }));
}

/** The full line set with one line's input credit changed to `override`, or
 * handed back to the rules when it is `null`. */
export function creditPayload(
  lines: readonly StoredDocumentLine[],
  preview: DraftTaxPreview,
  ordinal: number,
  override: ItcOverride | null,
): JsonRecord[] {
  const ordinals = [...lines].map((l) => l.ordinal).sort((a, b) => a - b);
  return lineSetPayload(lines, preview).map((line, index) => {
    if (ordinals[index] !== ordinal) return line;
    const rest: JsonRecord = { ...line };
    delete rest.itc_override;
    if (override)
      rest.itc_override = {
        outcome: override.outcome,
        reason: override.reason.trim(),
      };
    return rest;
  });
}

/** A code's rates in words from everything the preview names, for the
 * sentence of a changed determination. */
export function codeWordsOf(
  preview: DraftTaxPreview,
): (code: string) => string | null {
  const words = new Map<string, string>();
  const add = (option: DocumentTaxCodeOption) => {
    const text = ratesInWords(option.components ?? []);
    if (text && !words.has(option.code)) words.set(option.code, text);
  };
  for (const line of preview.lines) {
    line.candidates.forEach(add);
    line.other_codes.forEach(add);
    if (
      line.tax_code &&
      line.components.length > 0 &&
      !words.has(line.tax_code)
    ) {
      words.set(line.tax_code, ratesInWords(line.components));
    }
  }
  return (code) => words.get(code) ?? null;
}
