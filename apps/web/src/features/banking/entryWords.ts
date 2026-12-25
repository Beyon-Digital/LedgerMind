//! Plain words for what can refuse a one-step bank or expense entry, and the
//! way forward where there is one.

import { Refused } from "../../lib/attempt";

const RULES: ReadonlyArray<[RegExp, string]> = [
  [
    /RATE_REQUIRED|foreign_currency/,
    "Only your books’ currency can be recorded here. Record a document with an exchange rate.",
  ],
  [/series_requires_approval/, "This needs an approval. Create the bill or invoice instead."],
  [/bill_needs_second_person/, "Someone else has to approve this. Enter it as a bill."],
  [/already_recorded/, "This payment is already in the books."],
  [/entry_cannot_be_matched/, "That entry can no longer be matched. Reload the list."],
  [/capability:/, "You do not have permission to do this."],
  [/(vendor|customer)_required_for_tax/, "Choose a contact to use a tax code."],
  [/session_book_mismatch/, "This line belongs to a reconciliation in other books."],
  [/book_mismatch/, "That entry is in other books."],
  [/line_already_categorised_differently/, "This line was already categorized."],
  [/line_not_in_session/, "This line is not in the open reconciliation yet. Open Reconcile."],
  [/line_(already_resolved|not_awaiting_review)/, "This line was already dealt with."],
  [/tax_code_changes_total/, "That tax code changes the total. Choose another."],
  [/account_is_the_bank_account/, "Choose an account other than the bank account."],
  [/PERIOD_CLOSED|period_closed/, "That period is closed."],
  [
    /confirms_payment_run/,
    "This looks like a payment from a file you exported. Reload the list and confirm it.",
  ],
  [/payment_not_in_file/, "That payment is already paid, returned or no longer in a file."],
  [/payment_amount_differs/, "The amount differs from the payment in the file."],
  // Bank rules (`.kiro/specs/bank-rules/`).
  [/rule_name_taken/, "Another rule has this name."],
  [/rule_name_(required|invalid)/, "Enter a name of up to 120 characters."],
  [/rule_text_(required|invalid)/, "Enter the text to look for, up to 255 characters."],
  [/rule_memo_invalid/, "That memo is too long."],
  [/rule_amount_range_reversed/, "The second amount is less than the first."],
  [/rule_amount_not_positive/, "Enter an amount above zero."],
  [/bank_account_not_active/, "That bank account is closed. Choose another."],
  [/account_not_active/, "That account is not in use. Choose another."],
  [/contact_not_active/, "That contact is not in use. Choose another."],
  [/tax_code_not_active/, "That tax code is not in use. Choose another."],
  [/too_many_rules/, "You have 200 rules, the most there can be. Turn one off first."],
  [/rule_archived/, "This rule was turned off."],
  [
    /auto_apply_needs_a_journal_rule/,
    "A rule that makes a bill or an invoice cannot post on its own.",
  ],
  [/auto_apply_needs_a_person/, "Only a person can let a rule post on its own."],
  [
    /rule_order_must_name_every_active_rule_once/,
    "The rules changed while you were ordering them. Check the order and try again.",
  ],
  [/no_rule_matches/, "No rule matches this line any more."],
  [/rule_no_longer_wins/, "Another rule comes first for this line now. Reload the list."],
  [/rule_changed/, "The rule changed since this list was loaded. Reload the list."],
  [/line_not_found/, "This line is no longer here. Reload the list."],
];

/** The words for a server reason, or `fallback` when it is not known. */
export const refusalWords = (text: string, fallback = text): string =>
  RULES.find(([pattern]) => pattern.test(text))?.[1] ?? fallback;

export class EntryRefused extends Refused {
  /** The entry that already records this payment. */
  readonly journalId: string | null;
  /** It has to go through the bill flow instead. */
  readonly asBill: boolean;
  /** The server's code and reason, for a screen that shows it by a field. */
  readonly reason: string;

  /** `text` is the server's code and reason; `fallback` shows when unknown. */
  constructor(text: string, fallback: string) {
    super(refusalWords(text, fallback));
    this.name = "EntryRefused";
    this.journalId = /already_recorded:([\w-]+)/.exec(text)?.[1] ?? null;
    this.reason = text.trim();
    this.asBill = /bill_needs_second_person/.test(text);
  }
}
