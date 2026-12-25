import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  FormField,
  ListRow,
  NText,
  Segmented,
  TextField,
  useTheme,
  NavTile,
  TileGrid,
} from "@finops/ui-native";

import {
  listBookAccounts,
  postJournalEntry,
  upsertAccount,
  usePrimaryBook,
} from "../../lib/finance";
import { activeTenantId } from "../../lib/workspace";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { accountTypeIcon } from "../../lib/row-icons";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatMoney } from "@finops/api-client";
import { useEntryKey } from "../../lib/attempt-key";

const ACCOUNT_TYPES = [
  { value: "ASSET", label: "Asset" },
  { value: "LIABILITY", label: "Liability" },
  { value: "EQUITY", label: "Equity" },
  { value: "REVENUE", label: "Revenue" },
  { value: "EXPENSE", label: "Expense" },
] as const;

type AccountType = (typeof ACCOUNT_TYPES)[number]["value"];

function NewAccountSheet({
  open,
  onClose,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  onSaved: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [number, setNumber] = useState("");
  const [name, setName] = useState("");
  const [type, setType] = useState<AccountType>("ASSET");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const entry = useEntryKey("account");
  const save = useMutation({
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
    <Sheet
      open={open}
      title="New account"
      subtitle="Adds a live account to the chart of accounts."
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button onPress={() => void submit()} loading={save.isPending}>
            Create account
          </Button>
        </>
      }
    >
      <FormField label="Account number">
        <TextField
          value={number}
          onChangeText={setNumber}
          placeholder="1000"
          autoFocus
          keyboardType="number-pad"
        />
      </FormField>
      <FormField label="Type">
        <Segmented<AccountType>
          value={type}
          onChange={setType}
          options={ACCOUNT_TYPES.map((t) => ({
            value: t.value,
            label: t.label,
            icon: accountTypeIcon(t.value),
          }))}
        />
      </FormField>
      <FormField label="Account name">
        <TextField
          value={name}
          onChangeText={setName}
          placeholder="Operating cash"
        />
      </FormField>
      {error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {error}
        </NText>
      ) : null}
    </Sheet>
  );
}

interface EntryLine {
  account: string;
  debit: string;
  credit: string;
}

function JournalEntrySheet({
  open,
  bookId,
  onClose,
  onSaved,
}: {
  open: boolean;
  bookId: string;
  onClose: () => void;
  onSaved: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [description, setDescription] = useState("");
  const [valueDate, setValueDate] = useState(() =>
    new Date().toISOString().slice(0, 10),
  );
  const [lines, setLines] = useState<EntryLine[]>([
    { account: "", debit: "", credit: "" },
    { account: "", debit: "", credit: "" },
  ]);
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const entry = useEntryKey("journal.post");
  const post = useMutation({
    mutationFn: (spec: {
      description: string;
      accounting_date: string;
      lines: { account_number: string; debit: string; credit: string }[];
    }) => postJournalEntry(bookId, spec, entry.key()),
    onSuccess: () => {
      entry.settle();
      return invalidateLedgerWrites(queryClient, activeTenantId() ?? "default");
    },
    onError: (reason) => entry.settle(reason),
  });
  const updateLine = (index: number, patch: Partial<EntryLine>) =>
    setLines((current) =>
      current.map((line, i) => (i === index ? { ...line, ...patch } : line)),
    );
  const submit = async () => {
    setError("");
    try {
      await post.mutateAsync({
        description: description.trim(),
        accounting_date: valueDate,
        lines: lines
          .filter((line) => line.account.trim())
          .map((line) => ({
            account_number: line.account.trim(),
            debit: line.debit.trim() || "0.0000",
            credit: line.credit.trim() || "0.0000",
          })),
      });
      onSaved();
      onClose();
      setDescription("");
      setLines([
        { account: "", debit: "", credit: "" },
        { account: "", debit: "", credit: "" },
      ]);
    } catch (reason) {
      setError(
        reason instanceof Error ? reason.message : "Entry could not be posted.",
      );
    }
  };
  return (
    <Sheet
      open={open}
      title="Journal entry"
      subtitle="Posts to the ledger immediately once debits equal credits."
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button onPress={() => void submit()} loading={post.isPending}>
            Post entry
          </Button>
        </>
      }
    >
      <FormField label="Description">
        <TextField
          value={description}
          onChangeText={setDescription}
          placeholder="Client deposit"
          autoFocus
        />
      </FormField>
      <FormField label="Value date">
        <TextField
          value={valueDate}
          onChangeText={setValueDate}
          placeholder="2026-09-30"
        />
      </FormField>
      {lines.map((line, index) => (
        <View key={index} style={styles.entryRow}>
          <View style={{ flex: 2 }}>
            <FormField label={`Account #${index + 1}`}>
              <TextField
                value={line.account}
                onChangeText={(v) => updateLine(index, { account: v })}
                placeholder="1000"
                keyboardType="number-pad"
              />
            </FormField>
          </View>
          <View style={{ flex: 1 }}>
            <FormField label="Debit">
              <TextField
                value={line.debit}
                onChangeText={(v) => updateLine(index, { debit: v })}
                placeholder="0.0000"
                keyboardType="decimal-pad"
              />
            </FormField>
          </View>
          <View style={{ flex: 1 }}>
            <FormField label="Credit">
              <TextField
                value={line.credit}
                onChangeText={(v) => updateLine(index, { credit: v })}
                placeholder="0.0000"
                keyboardType="decimal-pad"
              />
            </FormField>
          </View>
        </View>
      ))}
      <Button
        variant="secondary"
        size="sm"
        onPress={() =>
          setLines((ls) => [...ls, { account: "", debit: "", credit: "" }])
        }
      >
        Add line
      </Button>
      {error ? (
        <NText
          variant="small"
          color={colors.dangerDefault}
          style={{ marginTop: 8 }}
        >
          {error}
        </NText>
      ) : null}
    </Sheet>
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
  const rows = (accounts.data ?? []).filter(
    (a) =>
      !search ||
      a.account_name.toLowerCase().includes(search.toLowerCase()) ||
      a.account_number.includes(search),
  );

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
            subtitle={`${account.account_number} · ${account.account_type}`}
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
      <JournalEntrySheet
        open={entryOpen && bookId != null}
        bookId={bookId ?? ""}
        onClose={() => setEntryOpen(false)}
        onSaved={() => void accounts.refetch()}
      />
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  entryRow: { flexDirection: "row", gap: 8 },
});
