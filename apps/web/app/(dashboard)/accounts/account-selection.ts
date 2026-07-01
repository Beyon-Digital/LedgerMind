import type { AccountBalance } from "@/lib/graphql/types";

/**
 * An account is renderable iff it carries all three displayed fields:
 * `accountNumber`, `accountName`, and `balance`. The money codec decodes an
 * absent/non-string field to the empty string, so a missing field surfaces here
 * as `""`. A present-but-invalid `balance` is intentionally NOT filtered out —
 * that case is a non-blocking render-time concern owned by `MoneyCell`
 * (Req 2.5); Req 4.4 concerns *missing* fields only.
 */
export function isRenderableAccount(account: AccountBalance): boolean {
  return (
    account.accountNumber !== "" &&
    account.accountName !== "" &&
    account.balance !== ""
  );
}

/**
 * Keep exactly the accounts that have all of `accountNumber`/`accountName`/
 * `balance`; incomplete accounts are omitted rather than placeholdered (Req 4.4).
 */
export function selectRenderableAccounts(
  accounts: readonly AccountBalance[],
): AccountBalance[] {
  return accounts.filter(isRenderableAccount);
}
