//! The chart of accounts, and what is made from it: an account in a sheet, a
//! journal entry in its wizard.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  DataCard,
  FormField,
  ListRow,
  TextField,
  NavTile,
  TileGrid,
} from "@finops/ui-native";

import {
  listBookAccounts,
  upsertAccount,
  usePrimaryBook,
} from "../../lib/finance";
import { activeTenantId } from "../../lib/workspace";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { CommandSheet } from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import { accountTypeIcon } from "../../lib/row-icons";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatMoney } from "@finops/api-client";
import { useEntryKey } from "../../lib/attempt-key";
import { JournalEntryWizard, useJournalEntry } from "./JournalEntryWizard";

const ACCOUNT_TYPES = [
  { value: "ASSET", label: "Asset" },
  { value: "LIABILITY", label: "Liability" },
  { value: "EQUITY", label: "Equity" },
  { value: "REVENUE", label: "Revenue" },
  { value: "EXPENSE", label: "Expense" },
] as const;

type AccountType = (typeof ACCOUNT_TYPES)[number]["value"];

const typeLabel = (type: string): string =>
  ACCOUNT_TYPES.find((t) => t.value === type.toUpperCase())?.label ?? type;

function NewAccountSheet({
  open,
  onClose,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  onSaved: () => void;
}): React.JSX.Element {
  const [number, setNumber] = useState("");
  const [name, setName] = useState("");
  const [type, setType] = useState<AccountType>("ASSET");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const entry = useEntryKey("account");
  const save = useMutation({
    meta: { success: "Account created" },
    mutationFn: (spec: {
      account_number: string;
      account_name: string;
      account_type: string;
    }) => upsertAccount(spec, entry.key()),
    onSuccess: () => {
      entry.settle();
      return invalidateLedgerWrites(queryClient, activeTenantId() ?? "default");
    },
    onError: (reason) => entry.settle(reason),
  });
  const submit = async () => {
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
      setError(
        reason instanceof Error
          ? reason.message
          : "Account could not be saved.",
      );
    }
  };
  return (
    <CommandSheet
      open={open}
      title="New account"
      confirm="Create account"
      command={{
        start: () => void submit(),
        pending: save.isPending,
        error: error || null,
        unknown: false,
        clear: () => setError(""),
      }}
      onClose={onClose}
    >
      {(locked) => (
        <View>
          <FormField label="Name">
            <TextField
              value={name}
              onChangeText={setName}
              placeholder="Operating cash"
              editable={!locked}
              autoFocus
            />
          </FormField>
          <FormField label="Type">
            <SearchPicker
              label="Type"
              value={type}
              placeholder="Choose a type"
              options={[...ACCOUNT_TYPES]}
              onChange={(next) => setType(next as AccountType)}
              disabled={locked}
            />
          </FormField>
          <FormField label="Account number">
            <TextField
              value={number}
              onChangeText={setNumber}
              placeholder="1000"
              keyboardType="number-pad"
              editable={!locked}
            />
          </FormField>
        </View>
      )}
    </CommandSheet>
  );
}

export function AccountsScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const router = useRouter();
  const [accountOpen, setAccountOpen] = useState(false);
  // "+ New" lands here with `?new=journal` to open the entry form.
  const params = useLocalSearchParams<{ new?: string }>();
  const [entryOpen, setEntryOpen] = useState(params?.new === "journal");
  const [search, setSearch] = useState("");
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useQuery({
    // Book-scoped key — a different book's chart can never satisfy this query.
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  const entry = useJournalEntry(bookId, () => {
    setEntryOpen(false);
    void accounts.refetch();
  });
  const rows = (accounts.data ?? []).filter(
    (a) =>
      !search ||
      a.account_name.toLowerCase().includes(search.toLowerCase()) ||
      a.account_number.includes(search),
  );

  if (entryOpen && bookId != null) {
    return (
      <JournalEntryWizard
        entry={entry}
        accounts={accounts.data}
        accountsFailed={accounts.isError}
        onExit={() => setEntryOpen(false)}
      />
    );
  }

  return (
    <ScreenShell route="/accounting/accounts" title="Chart of accounts">
      <TileGrid>
        <NavTile
          featured
          icon="plus"
          label="Journal entry"
          disabled={book.isLoading || bookId == null}
          onPress={() => setEntryOpen(true)}
        />
        <NavTile
          icon="accounting"
          label="New account"
          onPress={() => setAccountOpen(true)}
        />
        <NavTile
          icon="book"
          label="Journal explorer"
          onPress={() => router.push("/journal" as never)}
        />
      </TileGrid>
      <DataCard
        icon="accounting"
        title="Chart of accounts"
        loading={book.isLoading || accounts.isLoading}
        error={
          book.error || accounts.error
            ? { message: queryError(book.error ?? accounts.error) }
            : null
        }
        onRetry={() => void accounts.refetch()}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: "Search accounts…",
        }}
        empty={{
          title: "No accounts yet",
          body: "Create your first account to start the books.",
        }}
      >
        {rows.map((account) => (
          <ListRow
            key={account.id}
            icon={accountTypeIcon(account.account_type)}
            title={account.account_name}
            subtitle={`${account.account_number} · ${typeLabel(account.account_type)}`}
            status={{
              label: account.is_active ? "Active" : "Inactive",
              tone: account.is_active ? "success" : "neutral",
            }}
            amount={formatMoney(account.balance, base)}
            onPress={() =>
              router.push(
                `/accounting/accounts/${account.account_number}` as never,
              )
            }
          />
        ))}
      </DataCard>
      <NewAccountSheet
        open={accountOpen}
        onClose={() => setAccountOpen(false)}
        onSaved={() => void accounts.refetch()}
      />
    </ScreenShell>
  );
}
