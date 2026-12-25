# ADR-0019: Two decimals on customer documents

Status: accepted by the owner, 25 December 2026. Amends the "exactly four fractional
digits" rule for what a customer reads. The books are unchanged.

## Context

Money is exact `Decimal` over `NUMERIC(28,4)` and every wire value has four decimals
(`render::format_money`). A customer expects an invoice to read `1,180.00`. Rounding
each figure on its own can print a page whose lines, tax and total do not add up.

## Decision

Printed documents (invoice, quote, credit note, statement), the page a customer opens
from a link, and emails to customers show amounts with two decimals. Nothing else does:
the API, exports, journals and staff screens keep four.

**Rounding.** An amount is rounded half away from zero to two decimals, on `Decimal`,
only in `render::format_money_printed` (which groups digits: lakh and crore for INR,
thousands otherwise). Two decimals are used for every currency.

**The page adds up.** For exact line amounts `n`, exact tax component totals `t` and the
exact total `g` from the issue snapshot:

1. each line prints `r(n)`, and the subtotal prints the sum of the printed lines;
2. each tax component prints `r(t)`, where `t` is its exact total over all lines;
3. the total prints `r(g)`;
4. `Rounding` prints `r(g) - subtotal - taxes`. The row appears only when it is not zero.

Income tax collected at source (TCS) is owed with an invoice but is not part of its
total in the books. It is printed as one more tax, `r(c)`, and the total is `r(g + c)`:
what the customer owes. On a statement it is a line of its own beside its invoice.

So subtotal + taxes + rounding = total holds exactly on every page. A tax the customer
must account for themselves (reverse charge) is printed but never added.

**A total that differs from the books.** When `r(g) != g`, the page says so under the
total: `Amount in our books: 100.0050`. The four-decimal figure is what the customer's
account carries, so any remainder under one hundredth stays visible to both sides.

**Statements.** A running balance rounds the exact balance, never the printed one. A
line prints the difference between two printed balances, so opening balance + lines =
closing balance on the page. The exact closing balance is shown when it differs.

**Rates are not amounts.** Quantities and unit prices print exactly, with at least two
decimals for a unit price and trailing zeros dropped: `0.0375` is not printed as `0.04`.

**What is asked for.** A payment request (the UPI payload, a reminder) uses the open
amount rounded the same way.

## Consequences

- Printing never writes: no journal, open item or snapshot changes.
- A customer who pays the printed total can leave less than 0.01 open. It is settled
  with the existing allocation and write-off commands, not hidden.
- Cash rounding to a whole rupee is a different decision and is not made here.
- The rule is one pure module (`documents_out/printed.rs`) with a property test, used by
  the PDF and the customer page alike.
