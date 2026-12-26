import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { IconName } from "@finops/icons";
import { BookOpen, ListPlus, Plus } from "@finops/ui/icons";

import { MoneyText } from "@finops/ui";
import {
  Badge,
  Button,
  EmptyState,
  IconChip,
  InlineError,
  Input,
  Skeleton,
} from "@finops/ui/primitives";
import { HeaderAction } from "../../app/HeaderAction";
import { useNewParam } from "../../lib/new-param";
import { listBookAccounts } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";
import { BookScopeSelect, Workbench, titleCase, useBookScope } from "../workbench/Workbench";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";
import { ACCOUNT_TYPES } from "./accountTypes";
import { JournalEntryDialog } from "./JournalEntryDialog";
import { NewAccountDialog } from "./NewAccountDialog";

function accountIcon(type: string): IconName {
  return ACCOUNT_TYPES.find((entry) => entry.value === type)?.icon ?? "accounting";
}

/** AccountsPage — `screen.accounting` (expert-workbench): the book-scoped
 * chart of accounts, one row per account (number and name, type beneath, the
 * balance on the right), plus the two ledger mutations that have v2 commands
 * (accounts.upsert, journal.post). A row opens the routed v2 detail at
 * `/app/tools/accounting/accounts/<number>`. */
export function AccountsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const queryClient = useQueryClient();
  const scope = useBookScope();
  const bookId = scope.bookId;
  const accountsQuery = useQuery({
    // Book-scoped key — a different book's chart can never satisfy this query.
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  const newAccountTrigger = useRef<HTMLElement | null>(null);
  const entryTrigger = useRef<HTMLElement | null>(null);
  const [newAccountOpen, setNewAccountOpen] = useState(false);
  const [entryOpen, setEntryOpen] = useState(false);
  // "+ New → Journal entry" and a plain "new" account both land here.
  useNewParam((what) => (what === "journal" ? setEntryOpen(true) : setNewAccountOpen(true)));
  const [search, setSearch] = useState("");
  // The event is optional so a header action can pass these as its handler; the
  // pressed button is still what focus returns to.
  const openNewAccount = (event?: React.MouseEvent<HTMLElement>) => {
    newAccountTrigger.current = event?.currentTarget ?? null;
    setNewAccountOpen(true);
  };
  const openEntry = (event?: React.MouseEvent<HTMLElement>) => {
    entryTrigger.current = event?.currentTarget ?? null;
    setEntryOpen(true);
  };
  const loadError =
    scope.error || accountsQuery.error ? (scope.error ?? queryError(accountsQuery.error)) : null;
  const accounts = (accountsQuery.data ?? []).filter(
    (account) =>
      !search.trim() ||
      `${account.account_number} ${account.account_name} ${account.account_type}`
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
  );
  return (
    <Workbench
      title="Chart of accounts"
      actions={
        <>
          <HeaderAction icon={BookOpen} label="Journal entries" href="/app/tools/journal" />
          <HeaderAction icon={ListPlus} label="New account" onClick={openNewAccount} />
          <HeaderAction
            icon={Plus}
            label="Journal entry"
            primary
            disabled={scope.loading || bookId == null}
            onClick={openEntry}
          />
        </>
      }
      scope={<BookScopeSelect scope={scope} />}
    >
      <div className="flex max-w-reading flex-col gap-4">
        <Input
          type="search"
          aria-label="Search accounts"
          placeholder="Search accounts"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
        />
        {loadError ? (
          <InlineError
            message={`The accounts could not be loaded. ${loadError}`}
            action={
              <Button size="compact" onClick={() => void accountsQuery.refetch()}>
                Try again
              </Button>
            }
          />
        ) : scope.loading || accountsQuery.isLoading ? (
          <div role="status" aria-label="Loading accounts" className="flex flex-col gap-2">
            <Skeleton className="h-11 w-full" />
            <Skeleton className="h-11 w-full" />
            <Skeleton className="h-11 w-full" />
          </div>
        ) : accounts.length === 0 ? (
          search.trim() ? (
            <EmptyState icon="search" message="No accounts match." />
          ) : (
            <EmptyState
              icon="accounting"
              message="Your chart is empty."
              action={
                <Button variant="secondary" onClick={openNewAccount}>
                  <Plus aria-hidden="true" />
                  New account
                </Button>
              }
            />
          )
        ) : (
          <ul
            aria-label="Accounts"
            className="m-0 flex list-none flex-col border-t border-border p-0"
          >
            {accounts.map((account) => (
              <li key={account.id} className="border-b border-border">
                <Link
                  href={`/app/tools/accounting/accounts/${encodeURIComponent(account.account_number)}`}
                  className="flex min-h-11 items-center gap-3 py-2 text-text"
                >
                  <IconChip icon={accountIcon(account.account_type)} size="sm" />
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="flex min-w-0 items-center gap-2">
                      <span className="min-w-0 break-words text-base font-medium">
                        {account.account_number} {account.account_name}
                      </span>
                      {account.is_active ? null : <Badge>Inactive</Badge>}
                    </span>
                    <span className="text-xs text-text-3">{titleCase(account.account_type)}</span>
                  </span>
                  <MoneyText amount={formatAmount(account.balance, base)} variant="label" />
                </Link>
              </li>
            ))}
          </ul>
        )}
      </div>
      {newAccountOpen ? (
        <NewAccountDialog
          taken={(accountsQuery.data ?? []).map((account) => account.account_number)}
          returnFocusRef={newAccountTrigger}
          onClose={() => setNewAccountOpen(false)}
        />
      ) : null}
      {entryOpen && bookId != null ? (
        <JournalEntryDialog
          returnFocusRef={entryTrigger}
          bookId={bookId}
          onClose={() => setEntryOpen(false)}
          onSaved={() =>
            void queryClient.invalidateQueries({ queryKey: workspaceKeys.accounts(tenant) })
          }
        />
      ) : null}
    </Workbench>
  );
}
