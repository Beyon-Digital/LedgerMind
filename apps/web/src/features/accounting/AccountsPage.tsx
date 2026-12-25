import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { IconName } from "@finops/icons";
import { BookOpen, ListPlus, Plus } from "@finops/ui/icons";

import { Button, FormField, Modal, MoneyText, Surface, Text, TextField } from "@finops/ui";
import {
  Badge,
  Button as QuietButton,
  ChoiceTiles,
  EmptyState,
  IconChip,
  InlineError,
  Input,
  Skeleton,
} from "@finops/ui/primitives";
import { HeaderAction } from "../../app/HeaderAction";
import { useNewParam } from "../../lib/new-param";
import { accountingApi } from "../../lib/accounting-api";
import { activeTenantId } from "../../lib/active-workspace";
import { listBookAccounts } from "../../lib/finance";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";
import { BookScopeSelect, Workbench, titleCase, useBookScope } from "../workbench/Workbench";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";
import { JournalEntryDialog } from "./JournalEntryDialog";

const ACCOUNT_TYPES = [
  { value: "ASSET", label: "Asset", icon: "wallet" },
  { value: "LIABILITY", label: "Liability", icon: "payments" },
  { value: "EQUITY", label: "Equity", icon: "users" },
  { value: "REVENUE", label: "Revenue", icon: "money-in" },
  { value: "EXPENSE", label: "Expense", icon: "money-out" },
] as const satisfies ReadonlyArray<{ value: string; label: string; icon: IconName }>;

function accountIcon(type: string): IconName {
  return ACCOUNT_TYPES.find((entry) => entry.value === type)?.icon ?? "accounting";
}

function NewAccountModal({
  open,
  onClose,
  onSaved,
  returnFocusRef,
}: {
  open: boolean;
  onClose: () => void;
  onSaved: () => void;
  returnFocusRef?: React.RefObject<HTMLElement | null>;
}): React.JSX.Element {
  const [number, setNumber] = useState("");
  const [name, setName] = useState("");
  const [type, setType] = useState("ASSET");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const save = useMutation({
    mutationFn: (spec: { account_number: string; account_name: string; account_type: string }) =>
      accountingApi.upsertAccount(spec),
    onSuccess: () => invalidateLedgerWrites(queryClient, activeTenantId() ?? "default"),
  });
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    try {
      await save.mutateAsync({
        account_number: number.trim(),
        account_name: name.trim(),
        account_type: type,
      });
      onSaved();
      onClose();
      setNumber("");
      setName("");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Account could not be saved.");
    }
  };
  return (
    <Modal
      open={open}
      title="New account"
      onClose={onClose}
      returnFocusRef={returnFocusRef}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="new-account-form" loading={save.isPending}>
            Create account
          </Button>
        </>
      }
    >
      <form id="new-account-form" className="lm-form" onSubmit={submit}>
        <div className="flex flex-col gap-2">
          <span className="text-sm font-medium text-text">Type</span>
          <ChoiceTiles<string>
            label="Type"
            value={type}
            options={ACCOUNT_TYPES}
            onChange={setType}
            className="md:grid-cols-3 lg:grid-cols-3"
          />
        </div>
        <FormField label="Account number" required>
          <TextField
            required
            value={number}
            onChange={(e) => setNumber(e.currentTarget.value)}
            placeholder="1000"
            autoFocus
          />
        </FormField>
        <FormField label="Account name" required>
          <TextField
            required
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
            placeholder="Operating cash"
          />
        </FormField>
        {error ? (
          <Surface tone="secondary" radius="md" style={{ padding: 10 }} role="alert">
            <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
              {error}
            </Text>
          </Surface>
        ) : null}
      </form>
    </Modal>
  );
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
              <QuietButton size="compact" onClick={() => void accountsQuery.refetch()}>
                Try again
              </QuietButton>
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
                <QuietButton variant="secondary" onClick={openNewAccount}>
                  <Plus aria-hidden="true" />
                  New account
                </QuietButton>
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
      <NewAccountModal
        returnFocusRef={newAccountTrigger}
        open={newAccountOpen}
        onClose={() => setNewAccountOpen(false)}
        onSaved={() =>
          void queryClient.invalidateQueries({ queryKey: workspaceKeys.accounts(tenant) })
        }
      />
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
