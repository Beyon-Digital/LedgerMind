//! The "Track stock" part of the item dialog: the three ledger accounts a stock
//! item posts to, prefilled from the workspace's account roles, and the costing
//! method chooser when none is active. A role that is not mapped is left empty
//! for the person to pick: an account is never guessed.

import { EntityPicker, Field, InlineError, Skeleton, type PickerItem } from "@finops/ui/primitives";

import { CostingMethodSetup } from "../inventory/CostingMethodSetup";
import type { StockAccount, StockDefaults } from "../inventory/stockApi";
import { searchAccounts } from "../suite/api";

export interface AccountChoice extends PickerItem {
  number: string;
}

/** The three accounts, as the person left them. `undefined` means untouched, so
 * the role default shows; `null` means the person cleared it. */
export interface StockAccountDraft {
  inventory?: AccountChoice | null;
  cogs?: AccountChoice | null;
  adjustment?: AccountChoice | null;
}

export type StockAccountKey = keyof StockAccountDraft;

export function accountChoice(account: StockAccount | null | undefined): AccountChoice | null {
  return account
    ? {
        id: account.account_id,
        label: `${account.account_number} ${account.account_name}`,
        number: account.account_number,
      }
    : null;
}

/** What each field shows: the person's pick, else the role default. */
export function resolveAccounts(
  draft: StockAccountDraft,
  defaults: StockDefaults | undefined,
): Record<StockAccountKey, AccountChoice | null> {
  const from = defaults?.accounts;
  return {
    inventory: draft.inventory !== undefined ? draft.inventory : accountChoice(from?.inventory),
    cogs: draft.cogs !== undefined ? draft.cogs : accountChoice(from?.cogs),
    adjustment:
      draft.adjustment !== undefined ? draft.adjustment : accountChoice(from?.stock_adjustment),
  };
}

const FIELDS: ReadonlyArray<{
  key: StockAccountKey;
  label: string;
  role: keyof StockDefaults["accounts"];
}> = [
  { key: "inventory", label: "Inventory account", role: "inventory" },
  { key: "cogs", label: "Cost of goods sold account", role: "cogs" },
  { key: "adjustment", label: "Stock adjustment account", role: "stock_adjustment" },
];

export function StockTracking({
  bookId,
  defaults,
  loading,
  error,
  resolved,
  onPick,
  showErrors,
}: {
  bookId: string | null;
  defaults: StockDefaults | undefined;
  loading: boolean;
  error: string | null;
  resolved: Record<StockAccountKey, AccountChoice | null>;
  onPick: (key: StockAccountKey, choice: AccountChoice | null) => void;
  showErrors: boolean;
}): React.JSX.Element {
  const search = async (q: string, signal: AbortSignal): Promise<AccountChoice[]> => {
    const page = await searchAccounts({ q: q || undefined, limit: 20 }, { signal }, bookId);
    return page.items.map((a) => ({
      id: a.id,
      label: `${a.account_number} ${a.account_name}`,
      number: a.account_number,
    }));
  };

  if (loading) {
    return (
      <div role="status" aria-label="Loading account defaults" className="flex flex-col gap-2">
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4">
      {error ? <InlineError message={error} /> : null}
      <p className="m-0 text-sm text-text-2">
        The stock item is created with this item&apos;s code and unit.
      </p>
      {FIELDS.map(({ key, label, role }) => {
        const mapped = defaults?.accounts[role] != null;
        const value = resolved[key];
        return (
          <Field
            key={key}
            label={label}
            required
            help={
              mapped
                ? "Filled in from your account roles. Change it if this item posts elsewhere."
                : "No account is set for this yet. Choose one."
            }
            error={showErrors && !value ? "Choose an account." : null}
          >
            {(c) => (
              <EntityPicker<AccountChoice>
                id={c.id}
                aria-describedby={c["aria-describedby"]}
                value={value}
                onChange={(choice) => onPick(key, choice)}
                search={search}
                placeholder="Choose an account"
                searchPlaceholder="Search by number or name"
                emptyText="No accounts match."
                invalid={c.invalid}
              />
            )}
          </Field>
        );
      })}
      {defaults && defaults.costing_policy === null && bookId ? (
        <CostingMethodSetup bookId={bookId} inline />
      ) : null}
    </div>
  );
}
