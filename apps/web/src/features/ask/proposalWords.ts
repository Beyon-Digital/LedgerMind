//! A proposed write in words, built from the very arguments that will run when a
//! person approves it. The server sends a readable change with some writes; for
//! the rest this names the accounts, files and codes they touch, so nobody is
//! asked to approve an operation name and an id. Arguments that cannot be read
//! faithfully produce nothing, never a guess.

import { formatScaled, scaledMoney, type ReadableView, formatAmount } from "@finops/api-client";

type Row = Record<string, unknown>;

const isRow = (value: unknown): value is Row =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const text = (value: unknown): string | null =>
  typeof value === "string" && value.trim() !== "" ? value.trim() : null;

/** An amount the display shows digit for digit: unsigned, at most four decimals.
 * Absent means zero, as the server reads it. */
function amount(value: unknown): bigint | null {
  if (value === undefined || value === null || value === "") return 0n;
  return typeof value === "string" && /^\d+(\.\d{1,4})?$/.test(value.trim())
    ? scaledMoney(value)
    : null;
}

/** What the books say about the things a proposal names. */
export interface BookNames {
  /** Account number to name; `null` when the chart could not be read. */
  accounts: ReadonlyMap<string, string> | null;
  currency: string | null;
  /** The name of the stored file a proposal acts on. */
  fileName?: string | null;
}

/** Arguments as stored: an object, or the same object as JSON text. */
export function toolArguments(raw: unknown): Row | null {
  if (isRow(raw)) return raw;
  if (typeof raw !== "string") return null;
  try {
    const parsed: unknown = JSON.parse(raw);
    return isRow(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

const plain = (headline: string, extra: Partial<ReadableView> = {}): ReadableView => ({
  version: 1,
  headline,
  amount: null,
  currency: null,
  changes: [],
  accounts: null,
  tax: null,
  lines: [],
  model_text: [],
  effect: null,
  undo: null,
  ...extra,
});

/** A scaled total as plain exact text: the screen does the grouping. */
const exact = (scaled: bigint): string => formatScaled(scaled).replaceAll(",", "");

function accountName(number: string, names: BookNames): string {
  if (!names.accounts) return "(name unavailable)";
  return names.accounts.get(number) ?? "(not in your chart)";
}

function journal(args: Row, names: BookNames, taxed: boolean): ReadableView | null {
  if (!Array.isArray(args.lines) || args.lines.length === 0) return null;
  let debit = 0n;
  let credit = 0n;
  const lines = [];
  for (const line of args.lines) {
    if (!isRow(line)) return null;
    const number = text(line.account_number);
    if (!number) return null;
    const sided = taxed ? amount(line.amount) : null;
    if (taxed && (sided === null || (line.side !== "debit" && line.side !== "credit"))) return null;
    const owed = taxed ? (line.side === "debit" ? sided : 0n) : amount(line.debit_amount);
    const paid = taxed ? (line.side === "credit" ? sided : 0n) : amount(line.credit_amount);
    if (owed === null || paid === null) return null;
    debit += owed;
    credit += paid;
    const code = taxed ? text(line.tax_code) : null;
    lines.push({
      number,
      name: code ? `${accountName(number, names)} · ${code}` : accountName(number, names),
      debit: exact(owed),
      credit: exact(paid),
      tax_role: null,
    });
  }
  const date = text(args.value_date);
  const description = text(args.description);
  const money = formatAmount(exact(debit), names.currency);
  return plain(
    [
      taxed ? `Post a taxed journal of ${money} before tax` : `Post a journal of ${money}`,
      date ? `dated ${date}` : "",
    ]
      .filter(Boolean)
      .join(" "),
    {
      currency: names.currency,
      accounts: {
        kind: "touched",
        lines,
        total_debit: exact(debit),
        total_credit: exact(credit),
        more: null,
      },
      model_text: description ? [{ label: "Description", text: description }] : [],
    },
  );
}

function newTaxCode(args: Row, names: BookNames): ReadableView | null {
  const code = text(args.code);
  if (!code || !Array.isArray(args.components)) return null;
  const subject = text(args.name) ?? code;
  const changes = [];
  for (const part of args.components) {
    if (!isRow(part)) return null;
    const name = text(part.name);
    const rate = text(part.rate);
    const number = text(part.account_number);
    if (!name || !rate || !number) return null;
    changes.push({
      subject: name,
      field: `${number} ${accountName(number, names)}`,
      before: null,
      after: `${rate}%`,
    });
  }
  const place = text(args.jurisdiction);
  return plain(`Create tax code ${code}: ${subject}`, {
    changes,
    effect: [place, args.inclusive === true ? "Prices include tax" : "Tax added to prices"]
      .filter(Boolean)
      .join(" · "),
  });
}

/** Why a journal cannot post as proposed: the server refuses one with no date,
 * or naming an account that is not in the chart. `null` when nothing is known to
 * be wrong. */
export function postingProblem(tool: string, raw: unknown, names: BookNames): string | null {
  if (tool !== "submit_journal_entry" && tool !== "post_taxed_entry") return null;
  const args = toolArguments(raw);
  const lines = args?.lines;
  if (!args || !Array.isArray(lines)) return null;
  const missing = names.accounts
    ? [
        ...new Set(
          lines.flatMap((line) => {
            const number = isRow(line) ? text(line.account_number) : null;
            return number && !names.accounts?.has(number) ? [number] : [];
          }),
        ),
      ]
    : [];
  const reasons: string[] = [];
  if (!text(args.value_date)) reasons.push("it has no date");
  if (missing.length === 1) reasons.push(`account ${missing[0]} is not in your chart`);
  if (missing.length > 1) {
    const last = missing.pop() as string;
    reasons.push(`accounts ${missing.join(", ")} and ${last} are not in your chart`);
  }
  return reasons.length ? `This can’t post yet: ${reasons.join(", and ")}.` : null;
}

/** The proposal in words, or `null` for a write this cannot describe. */
export function describeProposal(
  tool: string,
  raw: unknown,
  names: BookNames,
): ReadableView | null {
  const args = toolArguments(raw);
  if (!args) return null;
  switch (tool) {
    case "submit_journal_entry":
      return journal(args, names, false);
    case "post_taxed_entry":
      return journal(args, names, true);
    case "create_tax_code":
      return newTaxCode(args, names);
    case "deactivate_tax_code": {
      const code = text(args.code);
      return code ? plain(`Turn off tax code ${code}`) : null;
    }
    case "delete_media":
      return names.fileName ? plain(`Delete the file “${names.fileName}”`) : null;
    default:
      return null;
  }
}
