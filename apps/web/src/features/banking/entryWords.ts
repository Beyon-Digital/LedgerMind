//! Plain words for what can refuse a one-step bank or expense entry, and the
//! way forward where there is one.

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
];

export class EntryRefused extends Error {
  /** The entry that already records this payment. */
  readonly journalId: string | null;
  /** It has to go through the bill flow instead. */
  readonly asBill: boolean;

  /** `text` is the server's code and reason; `fallback` shows when unknown. */
  constructor(text: string, fallback: string) {
    super(RULES.find(([pattern]) => pattern.test(text))?.[1] ?? fallback);
    this.name = "EntryRefused";
    this.journalId = /already_recorded:([\w-]+)/.exec(text)?.[1] ?? null;
    this.asBill = /bill_needs_second_person/.test(text);
  }
}
