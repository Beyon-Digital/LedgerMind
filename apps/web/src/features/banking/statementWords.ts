//! A bank statement import in plain words: why a file or a row was refused, and
//! whether its lines add up to the bank's own closing balance. Amounts are the
//! server's exact text.

import { formatAmount } from "@finops/api-client";

const WRONG_FORMAT = "Check the import format.";

const FILE_REFUSALS: ReadonlyArray<[RegExp, string]> = [
  // MT940
  [/mt940_no_statement/, `This is not an MT940 file. ${WRONG_FORMAT}`],
  [
    /mt940_statement_reference_missing/,
    "The start of this MT940 file is missing. Download it again.",
  ],
  [
    /mt940_(opening|closing)_balance_missing/,
    "The $1 balance is missing, so the file is incomplete. Download it again.",
  ],
  [
    /mt940_(opening|closing)_balance_invalid/,
    "The $1 balance could not be read. Download the file again.",
  ],
  [
    /mt940_balance_currencies_differ/,
    "The opening and closing balances are in different currencies.",
  ],
  // CAMT.053
  [
    /camt053_(xml_malformed|not_a_document|namespace_missing)/,
    `This is not a CAMT.053 file. ${WRONG_FORMAT}`,
  ],
  [/camt053_not_a_statement/, "This CAMT file is not a statement. Ask your bank for CAMT.053."],
  [/camt053_no_statement/, "There is no statement in this file."],
  [
    /camt053_unsupported_version/,
    "This kind of CAMT file can’t be read. Ask your bank for CAMT.053, version 2 or later.",
  ],
  [
    /camt053_doctype_forbidden/,
    "This file holds instructions a statement never has, so it was not read.",
  ],
  [
    /camt053_(too_deep|too_large)|too_many_rows|content_too_large/,
    "This file is too large. Split it by date range and import each part.",
  ],
  // OFX and any format
  [/xml_malformed|xml_unclosed_stmttrn/, `This file is not complete OFX. ${WRONG_FORMAT}`],
  [/content_not_utf8/, "This file’s text could not be read. Save it as UTF-8 and try again."],
  [/content_empty/, "That file is empty."],
  [/unknown_parser|parser_kind_mismatch/, "This format can’t be imported here yet."],
  [/account_closed/, "That bank account is closed. Choose another."],
  [/capability:/, "You do not have permission to import statements."],
];

function worded(rules: ReadonlyArray<[RegExp, string]>, text: string): string | null {
  for (const [pattern, words] of rules) {
    const match = pattern.exec(text);
    if (match) return words.replace("$1", match[1] ?? "");
  }
  return null;
}

/** Why a file was refused; text that is not a known reason stays as it is. */
export function fileRefusal(text: string): string {
  const words = worded(FILE_REFUSALS, text);
  if (!words) return text;
  // One file can hold several statements; say which when it is not the first.
  const statement = /:statement(\d+)/.exec(text)?.[1];
  return statement && statement !== "1" ? `Statement ${statement}: ${words}` : words;
}

const ROW_PROBLEMS: ReadonlyArray<[RegExp, string]> = [
  [/^status:not_booked/, "not booked by the bank yet"],
  [/^amount_ambiguous/, "both a debit and a credit"],
  [/^(amount|debit|credit):missing|^(ofx_)?amount_empty|:(ofx_)?amount_empty/, "no amount"],
  [/^(amount|debit|credit):/, "the amount could not be read"],
  [/^booking_date:missing/, "no date"],
  [/^(booking|value)_date:/, "the date could not be read"],
  [/^currency:/, "the currency is missing or unknown"],
  [/^direction:/, "it does not say money in or out"],
];

/** Why one row was skipped. The server joins several reasons with commas. */
export function rowProblem(reason: string): string {
  // Reasons are codes; anything written as a sentence is already words.
  if (!/^[a-z_]+(:|$)/.test(reason)) return reason;
  const words = reason
    .split(",")
    .map((part) => worded(ROW_PROBLEMS, part.trim()))
    .filter((part): part is string => part !== null);
  return words.length > 0 ? [...new Set(words)].join(", ") : "could not be read";
}

export interface BalanceNote {
  tone: "warning" | "neutral";
  text: string;
}

const UNCHECKED: Record<string, string> = {
  malformed_rows: "some rows could not be read",
  no_opening_balance: "the file has no opening balance",
  no_closing_balance: "the file has no closing balance",
  mixed_currencies: "it mixes currencies",
};

/** What the server found when it added the lines up, from the import's
 * `assumptions`. A file that adds up needs no word. */
export function balanceNotes(assumptions: readonly unknown[], currency: string): BalanceNote[] {
  const notes = assumptions.filter((note): note is string => typeof note === "string");
  const several = notes.filter((note) => note.startsWith("balance_")).length > 1;
  return notes.flatMap((note): BalanceNote[] => {
    const mismatch = /^balance_mismatch:statement(\d+):expected:([^:]+):computed:([^:]+)$/.exec(
      note,
    );
    const unchecked = /^balance_unchecked:statement(\d+):(\w+)$/.exec(note);
    const which = (n: string | undefined) => (several ? `Statement ${n}: ` : "");
    if (mismatch) {
      const [, n, expected, computed] = mismatch;
      return [
        {
          tone: "warning",
          text: `${which(n)}The lines come to ${formatAmount(computed, currency)}, but the bank’s closing balance is ${formatAmount(expected, currency)}. Lines may be missing.`,
        },
      ];
    }
    if (unchecked) {
      const why = UNCHECKED[unchecked[2]!];
      return [
        {
          tone: "neutral",
          text: `${which(unchecked[1])}The closing balance was not checked${why ? `: ${why}` : ""}.`,
        },
      ];
    }
    return [];
  });
}
