//! Sorting bank payments: what each one is linked to, the rest grouped by whom
//! they were to or from, and the few answers most of them have.

import {
  linkPayments,
  type OpenDocument,
  type PaymentLink,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";

import { listCommercialContacts, listOpenItems } from "../screens/money/api";
import { answered, attemptKey } from "./attempt-key";
import {
  MONEY_SCALE,
  ZERO,
  add,
  compare,
  formatMoney,
  parseDec,
} from "./decimal";
import { bankPlace } from "./bank-place";
import type { BookAccount } from "./finance";
import { listOpenItems as listPayables } from "./payments";
import {
  CommandRefused,
  categorizeLine,
  matchRecordedEntry,
  paymentOf,
  reviewQueue,
  ruleOf,
  runCommand,
  type ReviewLine,
} from "./standard";

const exact = (amount: string) => parseDec(amount, MONEY_SCALE) ?? ZERO;
const sumOf = (amounts: readonly string[]) =>
  formatMoney(amounts.map(exact).reduce(add, ZERO));
const lesser = (a: string, b: string) =>
  compare(exact(a), exact(b)) <= 0 ? a : b;

/** More than a year of a busy account; the rest comes after these. */
const MOST_LINES = 2_000;

export async function everyLine(
  bankAccountId: string | null,
  bookId: string | null,
  options: { signal?: AbortSignal } = {},
): Promise<{ lines: ReviewLine[]; more: boolean }> {
  const lines: ReviewLine[] = [];
  let cursor: string | null = null;
  do {
    const page = await reviewQueue({ bankAccountId, cursor }, bookId, options);
    lines.push(...page.items);
    cursor = page.next_cursor ?? null;
  } while (cursor && lines.length < MOST_LINES);
  return { lines, more: cursor !== null };
}

/** The invoices and bills still open, with whose they are. */
export async function openDocuments(
  bookId: string | null,
  options: { signal?: AbortSignal } = {},
): Promise<OpenDocument[]> {
  const [owed, owing, customers, vendors] = await Promise.all([
    listOpenItems({ lifecycle: "OPEN" }, options),
    listPayables({ lifecycle: "OPEN", bookId }, options),
    listCommercialContacts("CUSTOMER", options),
    listCommercialContacts("VENDOR", options),
  ]);
  const names = new Map(
    [...customers, ...vendors].flatMap((c) =>
      c.party_id ? [[c.party_id, c.name] as const] : [],
    ),
  );
  const of =
    (side: OpenDocument["side"]) =>
    (item: {
      open_item_id: string;
      document_number: string;
      party_id: string;
      currency: string;
      open_amount: string;
    }): OpenDocument => ({
      open_item_id: item.open_item_id,
      side,
      document_number: item.document_number,
      party_id: item.party_id,
      party_name: names.get(item.party_id) ?? "",
      currency: item.currency,
      open_amount: item.open_amount,
    });
  return [...owed.map(of("RECEIVABLE")), ...owing.items.map(of("PAYABLE"))];
}

/** The document in a person's words. */
export const documentName = (document: OpenDocument): string =>
  `${document.side === "RECEIVABLE" ? "Invoice" : "Bill"} ${document.document_number}`;

export interface PayeeGroup {
  /** The same person or shop, the same way. */
  key: string;
  name: string;
  direction: ReviewLine["direction"];
  currency: string;
  lines: ReviewLine[];
  /** Exact total. */
  total: string;
  from: string;
  to: string;
}

const nameOf = (line: ReviewLine) =>
  (line.payee || line.description || line.reference || "Bank payment").trim();

export interface Sorted {
  /** Something in the books, or a rule, already explains these. */
  explained: ReviewLine[];
  /** An open invoice or bill this looks like. */
  linked: { line: ReviewLine; link: PaymentLink }[];
  groups: PayeeGroup[];
}

export function sortLines(
  lines: readonly ReviewLine[],
  documents: readonly OpenDocument[],
  /** Lines the person said are not what was suggested. */
  refused: ReadonlySet<string> = new Set(),
): Sorted {
  const explained = lines.filter(
    (line) =>
      line.recorded_entry ||
      line.suggestion ||
      paymentOf(line) !== null ||
      ruleOf(line) !== null,
  );
  const known = new Set(explained.map((line) => line.bank_line_id));
  const rest = lines.filter((line) => !known.has(line.bank_line_id));
  const links = linkPayments(
    rest.filter((line) => !refused.has(line.bank_line_id)),
    documents,
  );
  const groups = new Map<string, ReviewLine[]>();
  for (const line of rest) {
    if (links.has(line.bank_line_id)) continue;
    const key = [
      line.direction,
      line.currency,
      nameOf(line).toLowerCase().replace(/\s+/g, " "),
    ].join("|");
    groups.set(key, [...(groups.get(key) ?? []), line]);
  }
  return {
    explained,
    linked: rest.flatMap((line) => {
      const link = links.get(line.bank_line_id);
      return link ? [{ line, link }] : [];
    }),
    groups: [...groups]
      .map(([key, members]): PayeeGroup => {
        const days = members.map((line) => line.booking_date).sort();
        return {
          key,
          name: nameOf(members[0]!),
          direction: members[0]!.direction,
          currency: members[0]!.currency,
          lines: members,
          total: sumOf(members.map((line) => line.amount)),
          from: days[0]!,
          to: days.at(-1)!,
        };
      })
      // The answers that clear the most come first.
      .sort(
        (a, b) =>
          b.lines.length - a.lines.length || a.name.localeCompare(b.name),
      ),
  };
}

// ---------------------------------------------------------------------------
// the usual answers
// ---------------------------------------------------------------------------

export interface QuickAnswer {
  account: BookAccount;
  label: string;
  icon: IconName;
}

interface Usual {
  label: string;
  icon: IconName;
  account: RegExp;
  type: RegExp;
  /** Whose payments are most often this. */
  payee?: RegExp;
}

const OUT: readonly Usual[] = [
  {
    label: "Personal, not business",
    icon: "users",
    account: /drawing|owner.*(equity|capital)|^capital/i,
    type: /EQUITY/,
  },
  {
    label: "Travel",
    icon: "send",
    account: /travel/i,
    type: /EXPENSE/,
    payee:
      /\b(uber|ola|rapido|irctc|indian railways|metro|dmrc|bmrc|redbus|makemytrip|indigo|air india|vistara|fuel|petrol|hpcl|bpcl|iocl|fastag)\b/i,
  },
  {
    label: "Phone, internet, power",
    icon: "tool",
    account: /utilit|telephone|electric|internet/i,
    type: /EXPENSE/,
    payee:
      /\b(airtel|jio|vodafone|vi|bsnl|act fibernet|tata power|adani|bescom|bses|msedcl|electricity|gas|broadband)\b/i,
  },
  {
    label: "Rent",
    icon: "workspace",
    account: /^rent\b/i,
    type: /EXPENSE/,
    payee: /\brent\b/i,
  },
  {
    label: "Salary or wages",
    icon: "customers",
    account: /salar|wages/i,
    type: /EXPENSE/,
    payee: /\b(salary|wages|payroll)\b/i,
  },
  {
    label: "Bank charges",
    icon: "bank",
    account: /bank charge/i,
    type: /EXPENSE/,
    payee: /\b(charges?|chrg|fee|annual maintenance|amc|gst on|penalty)\b/i,
  },
  {
    label: "Professional fees",
    icon: "document",
    account: /professional|legal/i,
    type: /EXPENSE/,
  },
  {
    label: "Other business cost",
    icon: "expenses",
    account: /operating expense|general|office/i,
    type: /EXPENSE/,
  },
];

const IN: readonly Usual[] = [
  {
    label: "Sales",
    icon: "money-in",
    account: /^sales|sales revenue|service revenue/i,
    type: /REVENUE|INCOME/,
  },
  {
    label: "My own money",
    icon: "users",
    account: /owner.*(equity|capital)|^capital/i,
    type: /EQUITY/,
  },
  {
    label: "Interest",
    icon: "trend",
    account: /interest income/i,
    type: /REVENUE|INCOME/,
    payee: /\binterest\b/i,
  },
  {
    label: "Loan received",
    icon: "bank",
    account: /borrowing|loan/i,
    type: /LIABILITY/,
  },
  {
    label: "Other income",
    icon: "plus",
    account: /other income/i,
    type: /REVENUE|INCOME/,
  },
];

/** The usual answers this workspace has an account for. */
export function quickAnswers(
  direction: ReviewLine["direction"],
  accounts: readonly BookAccount[],
): (QuickAnswer & { payee?: RegExp })[] {
  const taken = new Set<string>();
  return (direction === "OUT" ? OUT : IN).flatMap((usual) => {
    const account = accounts.find(
      (a) =>
        a.is_active &&
        !taken.has(a.id) &&
        usual.type.test(a.account_type.toUpperCase()) &&
        usual.account.test(a.account_name),
    );
    if (!account) return [];
    taken.add(account.id);
    return [
      {
        account,
        label: usual.label,
        icon: usual.icon,
        ...(usual.payee ? { payee: usual.payee } : {}),
      },
    ];
  });
}

/** What a payee most likely is, when their name says so. Only ever offered. */
export function likelyAnswer(
  name: string,
  answers: ReturnType<typeof quickAnswers>,
): QuickAnswer | null {
  return answers.find((answer) => answer.payee?.test(name)) ?? null;
}

// ---------------------------------------------------------------------------
// doing it
// ---------------------------------------------------------------------------

/** One command takes this many lines. */
const BATCH = 100;

export interface SortedOutcome {
  done: number;
  /** Lines the server would not post, in its words. */
  refused: number;
}

/** Files every line of a group under one account. Remembered, it is a rule of
 * the workspace that this group and the next statement go by; otherwise each
 * line is filed on its own. The keys outlive a lost answer. */
export async function sortGroup(
  input: {
    lines: readonly ReviewLine[];
    name: string;
    account: BookAccount;
    bookId: string;
    /** The bank's own place in the books, when it has one. */
    fundingAccountId: string | null;
    remember: boolean;
  },
  keys: Map<string, string>,
): Promise<SortedOutcome> {
  const { lines, name, account, bookId } = input;
  if (!input.fundingAccountId)
    await bankPlace(lines[0]!.bank_account_id, bookId);
  const keyed = async <T>(
    what: string,
    prefix: string,
    run: (key: string) => Promise<T>,
  ): Promise<T> => {
    const key = keys.get(what) ?? attemptKey(prefix);
    keys.set(what, key);
    try {
      return await run(key);
    } catch (error) {
      // A refusal is final for its key; a lost answer goes again with it.
      if (answered(error)) keys.delete(what);
      throw error;
    }
  };
  if (!input.remember) {
    let done = 0;
    let refused = 0;
    let last: unknown = null;
    for (const line of lines) {
      try {
        await keyed(line.bank_line_id, "banking.line.categorize", (key) =>
          categorizeLine(
            {
              bank_line_id: line.bank_line_id,
              book_id: bookId,
              account_id: account.id,
              memo: (line.description || name).slice(0, 200),
            },
            key,
          ),
        );
        done += 1;
      } catch (error) {
        if (!answered(error)) throw error;
        refused += 1;
        last = error;
      }
    }
    if (done === 0 && last) throw last;
    return { done, refused };
  }
  const payee = lines[0]!.payee?.trim();
  const rule = await keyed("rule", "banking.rule.upsert", (key) =>
    runCommand(
      "banking.rule.upsert",
      {
        rule_id: null,
        expected_version: null,
        name: `${name} · ${account.account_name}`.slice(0, 100),
        direction: lines[0]!.direction,
        // The whole name, so "Asha" never takes "Ashaland" with it.
        text_op: payee ? "EQUALS" : "CONTAINS",
        text_value: payee || name,
        amount_min: null,
        amount_max: null,
        bank_account_id: null,
        account_id: account.id,
        tax_code: null,
        party_id: null,
        memo: null,
        priority: null,
        auto_apply: false,
      },
      key,
      bookId,
    ),
  );
  const ruleId = typeof rule.rule_id === "string" ? rule.rule_id : "";
  const version = typeof rule.row_version === "number" ? rule.row_version : 1;
  if (!ruleId) throw new CommandRefused("That was not saved. Try again.");
  let done = 0;
  let refused = 0;
  for (let at = 0; at < lines.length; at += BATCH) {
    const batch = lines.slice(at, at + BATCH);
    const out = await keyed(
      `apply:${ruleId}:${at}`,
      "banking.rule.apply",
      (key) =>
        runCommand(
          "banking.rule.apply",
          {
            book_id: bookId,
            lines: batch.map((line) => ({
              bank_line_id: line.bank_line_id,
              rule_id: ruleId,
              expected_rule_version: version,
            })),
          },
          key,
          bookId,
        ),
    );
    const answers = (out.lines ?? []) as { outcome?: string }[];
    const no = answers.filter((a) => a.outcome === "REFUSED").length;
    refused += no;
    done += batch.length - no;
  }
  return { done, refused };
}

/** Records the payment against its invoice or bill, then matches the bank's
 * line to it, so the money is in the books once. */
export async function linkLine(
  line: ReviewLine,
  document: OpenDocument,
  bank: { fundingAccountId: string | null; bookId: string },
  keys: Map<string, string>,
): Promise<void> {
  const funding =
    bank.fundingAccountId ??
    (await bankPlace(line.bank_account_id, bank.bookId));
  const target = lesser(line.amount, document.open_amount);
  const recordKey = keys.get("record") ?? attemptKey("bank-link");
  keys.set("record", recordKey);
  let journal: string;
  try {
    const recorded = await runCommand(
      document.side === "RECEIVABLE"
        ? "payments.receipt.record"
        : "payments.payment.record",
      {
        source_ref: `bank-line:${line.bank_line_id}`,
        amount: line.amount,
        currency: line.currency,
        party_id: document.party_id,
        book_id: bank.bookId,
        funding_account_id: funding,
        accounting_date: line.booking_date,
        channel: "MANUAL",
        evidence_id: null,
        provider_source: null,
        beneficiary_id: null,
        targets: [{ open_item_id: document.open_item_id, amount: target }],
      },
      recordKey,
      bank.bookId,
    );
    journal =
      typeof recorded.journal_id === "string" ? recorded.journal_id : "";
  } catch (error) {
    if (answered(error)) keys.delete("record");
    throw error;
  }
  if (!journal)
    throw new CommandRefused(
      "The payment is recorded. Open this again to match it.",
    );
  const matchKey = keys.get("match") ?? attemptKey("banking.line.categorize");
  keys.set("match", matchKey);
  await matchRecordedEntry(
    {
      bank_line_id: line.bank_line_id,
      book_id: bank.bookId,
      match_journal_id: journal,
    },
    matchKey,
  );
}
