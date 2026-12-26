import { ApiError } from "./errors";

/** An account money can be paid from: a declared cash account, or a bank account
 * of the workspace. */
export interface PayingAccount {
  cash_account_id: string;
  cash_key: string;
  /** The ledger account, which is what a payment names as its funding account. */
  account_id: string;
  bank_account_id: string | null;
  role: string;
  currency: string;
  restricted_amount: string;
  status: string;
}

export interface OwnBankAccount {
  bank_account_id: string;
  display_name: string;
  currency: string;
  posting_role: string;
  ledger_account_id: string | null;
  clearing_account_id?: string | null;
  status: string;
}

/** The account a payment from this bank account is posted to, as the server
 * matches it when it looks for payments a file can hold. */
export const bankPostsTo = (
  bank: Pick<
    OwnBankAccount,
    "posting_role" | "ledger_account_id" | "clearing_account_id"
  >,
): string | null =>
  (bank.posting_role === "CLEARING"
    ? (bank.clearing_account_id ?? bank.ledger_account_id)
    : (bank.ledger_account_id ?? bank.clearing_account_id)) ?? null;

/** Declaring cash accounts is for forecasts and no screen does it, so a
 * workspace usually has none. Its open bank accounts can always pay. */
export function payingAccounts<T extends PayingAccount>(
  declared: readonly T[],
  banks: readonly OwnBankAccount[],
): (T | PayingAccount)[] {
  const taken = new Set(
    declared.flatMap((d) => [d.account_id, d.bank_account_id ?? d.account_id]),
  );
  const own = banks.flatMap((bank): PayingAccount[] => {
    const account = bankPostsTo(bank);
    if (bank.status !== "ACTIVE" || !account) return [];
    if (taken.has(account) || taken.has(bank.bank_account_id)) return [];
    return [
      {
        cash_account_id: `bank:${bank.bank_account_id}`,
        cash_key: bank.display_name,
        account_id: account,
        bank_account_id: bank.bank_account_id,
        role: "OPERATING",
        currency: bank.currency,
        restricted_amount: "0.0000",
        status: bank.status,
      },
    ];
  });
  return [...declared, ...own];
}

/** What a list holds, or nothing when this person may not read it. */
async function orNoneIfRefused<L extends object>(
  list: Promise<L>,
): Promise<Partial<L>> {
  try {
    return await list;
  } catch (error) {
    if (error instanceof ApiError && error.status === 403) return {};
    throw error;
  }
}

/** Both lists as one. The declared ones need `audit:read`, which people who enter
 * payments may not hold: a refusal of one list leaves the other. */
export async function loadPayingAccounts<T extends PayingAccount>(
  declared: Promise<{ cash_accounts?: T[] }>,
  banks: Promise<{ items?: OwnBankAccount[] }>,
): Promise<(T | PayingAccount)[]> {
  const [mapped, own] = await Promise.all([
    orNoneIfRefused(declared),
    orNoneIfRefused(banks),
  ]);
  return payingAccounts(mapped.cash_accounts ?? [], own.items ?? []);
}
