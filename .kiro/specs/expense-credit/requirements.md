# Requirements: input credit on paid expenses and bank lines

`purchases.expense.record`, `banking.line.categorize` and bank rules issue a bill when a tax code is given, but could not say what was bought. The credit rules then lacked a fact and the tax always went to cost (`india-tax-depth` 5.2, 5.3). This spec gives them the facts a bill line has, and says before saving what will be claimed. The rule itself stays the one in `tax/itc.rs`.

## 1. What was bought

1.1 A paid expense and a bank line for money out SHALL accept either a catalog item or an HSN or SAC code, not both. A bill line SHALL accept a code when it names no item.
1.2 A code SHALL be a valid HSN or SAC code (`tax/hsn.rs`). An item SHALL belong to the workspace and be in use.
1.3 An item, a code or an answer on credit SHALL be refused where no bill is made of it: money in, or money out with neither a vendor nor a tax code. Nothing a person states is dropped in silence.
1.4 A typed code SHALL be kept on the draft line and frozen on its tax rows at issue, exactly as an item's code is. A correction that copies the line SHALL carry it.
1.5 A code shorter than the one a credit rule names, and which begins it (9963 for 99633), SHALL leave that rule undecided. An unknown fact never grants credit (`india-tax-depth` 5.2).

## 2. A person's answer

2.1 An expense and a bank line SHALL accept `itc_override` (`ELIGIBLE` or `INELIGIBLE`, with a reason of at least 10 characters), from a person only, under the rules of `india-tax-depth` 5.4. It needs a tax code.
2.2 A bank rule MAY carry an item or a code. It SHALL NOT carry an override: whoever categorises a line decides that line.

## 3. Preview

3.1 Before saving, a read SHALL say for an expense or a bank line: what will be made (a bill, an invoice or a journal), the net, the tax, how much of the tax will be claimed and how much goes to cost, the whole cost, and why.
3.2 The preview and the command SHALL build the same line with the same function and decide it with the same rule, and SHALL refuse the same entry for the same reasons. What depends on the moment and not on the entry (a closed period, a missing capability or number series, a second approver) is checked only on saving.
3.3 `banking/preview_rules` SHALL say what credit the rule under test would lead to.
3.4 The preview writes nothing.

## 4. The default

4.1 Tax whose credit no rule can decide goes to cost. One constant, `tax::itc::UNDECIDED`, holds that default. Posting, the tax report, the GST returns and every preview read the outcome it leads to.

## 5. Reads

5.1 A read SHALL give, for each line of an issued bill or debit note, the credit frozen on it: the outcome, the rule, the reason, a person's reason, and the amounts claimed and sent to cost.
5.2 A read SHALL give the income tax a vendor advance would have withheld, worked out by the code that withholds it.

## 6. Expense claims

6.1 A line of `expenses.claim.register` SHALL accept an item or a code and `itc_override`, under requirements 1.1, 1.2, 1.4, 1.5 and 2.1. They SHALL reach the line of the bill the claim makes, and the credit SHALL be decided by the same rule and never by one of its own.
6.2 The bill's party is the employee or the card provider, who did not supply the purchase. A rule that asks how the supplier is registered SHALL find that unknown, not read it from them.
6.3 `expenses/preview_claim_line` SHALL say for one line what requirement 3.1 says for an expense, built and decided as the bill's line is.
6.4 The amount of a line includes its tax. The bill SHALL owe exactly what was claimed, which is what the approver sees; a claim whose bill comes to another amount is refused.

## Correctness properties

- **Property 1: Preview equals posting.** For any amount, tax code, item, code and override, the claimed and cost amounts previewed equal those on the issued bill's tax rows, and an input the preview refuses the command refuses with the same reason. Validates: Requirements 3.1, 3.2.
- **Property 3: A claim's line is a bill's line.** Property 1 holds for a line of an expense claim, and the bill owes exactly what was claimed. Validates: Requirements 6.1 to 6.4.
- **Property 2: Short codes decide nothing.** For any rules and any code, a prefix of the code never gives credit the whole code does not. Validates: Requirements 1.5.
