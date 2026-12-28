//! Which open invoice or bill a bank payment is most likely for. Only what a
//! person could check at a glance counts: the same amount, the document's
//! number in the bank's words, the same name. A suggestion, never a posting.

export interface OpenDocument {
  open_item_id: string;
  /** RECEIVABLE: an invoice you sent. PAYABLE: a bill you got. */
  side: "RECEIVABLE" | "PAYABLE";
  document_number: string;
  party_id: string;
  party_name: string;
  currency: string;
  open_amount: string;
}

export interface BankPayment {
  bank_line_id: string;
  direction: "IN" | "OUT";
  amount: string;
  currency: string;
  description: string | null;
  payee: string | null;
}

export interface PaymentLink {
  document: OpenDocument;
  /** Why, in the order of how much it says. */
  because: "number" | "name" | "amount";
}

const units = (amount: string): bigint | null => {
  const found = /^(\d+)(?:\.(\d{1,4}))?$/.exec(amount.trim());
  return found
    ? BigInt(found[1]!) * 10_000n + BigInt((found[2] ?? "").padEnd(4, "0"))
    : null;
};

const plain = (text: string) => text.toLowerCase().replace(/[^a-z0-9]/g, "");

const COMMON = new Set(
  "the and pvt private ltd limited llp inc co company corp india services service solutions enterprises traders store stores shop bank".split(
    " ",
  ),
);
const words = (text: string) =>
  text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((word) => word.length >= 3 && !COMMON.has(word));

/** Links each payment to at most one document and each document to at most one
 * payment, the surest first. Two documents that fit equally well fit neither. */
export function linkPayments(
  payments: readonly BankPayment[],
  documents: readonly OpenDocument[],
): Map<string, PaymentLink> {
  const fits = payments.flatMap((payment) => {
    const amount = units(payment.amount);
    if (amount === null) return [];
    const said = `${payment.payee ?? ""} ${payment.description ?? ""}`;
    const text = plain(said);
    const heard = new Set(words(said));
    return documents.flatMap((document) => {
      const open = units(document.open_amount);
      if (
        open === null ||
        open === 0n ||
        document.currency !== payment.currency ||
        (document.side === "RECEIVABLE") !== (payment.direction === "IN")
      )
        return [];
      const number = plain(document.document_number);
      const numbered = number.length >= 4 && text.includes(number);
      const named = words(document.party_name).some((word) => heard.has(word));
      const same = open === amount;
      // A part payment is believed only when it names the document.
      if (!same && !(numbered && amount < open)) return [];
      const score = (numbered ? 4 : 0) + (named ? 2 : 0) + (same ? 1 : 0);
      return [{ payment, document, score, numbered, named }];
    });
  });
  const best = (key: (fit: (typeof fits)[number]) => string) => {
    const top = new Map<string, { score: number; count: number }>();
    for (const fit of fits) {
      const seen = top.get(key(fit));
      if (!seen || fit.score > seen.score)
        top.set(key(fit), { score: fit.score, count: 1 });
      else if (fit.score === seen.score) seen.count += 1;
    }
    return top;
  };
  const byPayment = best((fit) => fit.payment.bank_line_id);
  const byDocument = best((fit) => fit.document.open_item_id);
  const links = new Map<string, PaymentLink>();
  for (const fit of fits) {
    const p = byPayment.get(fit.payment.bank_line_id)!;
    const d = byDocument.get(fit.document.open_item_id)!;
    if (
      p.score === fit.score &&
      p.count === 1 &&
      d.score === fit.score &&
      d.count === 1
    )
      links.set(fit.payment.bank_line_id, {
        document: fit.document,
        because: fit.numbered ? "number" : fit.named ? "name" : "amount",
      });
  }
  return links;
}
