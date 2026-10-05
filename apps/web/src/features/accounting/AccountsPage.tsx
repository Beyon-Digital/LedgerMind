import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  DataCard,
  FormField,
  Modal,
  PageHeader,
  RecordRow,
  Select,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { activeTenantId } from "../../lib/active-workspace";
import {
  displayMoney,
  journalTotals,
  listBookAccounts,
  postJournalEntry,
  usePrimaryBook,
  type BookAccount,
} from "../../lib/finance";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";

function NewAccountModal({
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
      description="Adds a live account to the chart of accounts."
      onClose={onClose}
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
        <div className="lm-form-grid">
          <FormField label="Account number" required>
            <TextField
              required
              value={number}
              onChange={(e) => setNumber(e.currentTarget.value)}
              placeholder="1000"
              autoFocus
            />
          </FormField>
          <FormField label="Type">
            <Select value={type} onChange={(e) => setType(e.currentTarget.value)}>
              <option value="ASSET">Asset</option>
              <option value="LIABILITY">Liability</option>
              <option value="EQUITY">Equity</option>
              <option value="REVENUE">Revenue</option>
              <option value="EXPENSE">Expense</option>
            </Select>
          </FormField>
        </div>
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

interface EntryLine {
  account: string;
  debit: string;
  credit: string;
}

export function JournalEntryModal({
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
  const [description, setDescription] = useState("");
  const [valueDate, setValueDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [lines, setLines] = useState<EntryLine[]>([
    { account: "", debit: "", credit: "" },
    { account: "", debit: "", credit: "" },
  ]);
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const post = useMutation({
    // journal.post through the v2 command path — the idempotency key is
    // derived from the canonical payload, so a retry of THIS entry always
    // replays the receipt instead of double-posting.
    mutationFn: (spec: {
      description: string;
      accounting_date: string;
      lines: { account_number: string; debit: string; credit: string }[];
    }) => postJournalEntry(activeTenantId() ?? "default", bookId, spec),
    onSuccess: () => invalidateLedgerWrites(queryClient, activeTenantId() ?? "default"),
  });
  const updateLine = (index: number, patch: Partial<EntryLine>) =>
    setLines((current) =>
      current.map((line, lineIndex) => (lineIndex === index ? { ...line, ...patch } : line)),
    );
  // The exact-decimal balance gate (the retired form's submit contract):
  // posting stays disabled while debits do not equal credits or an amount
  // fails to parse — the server still validates, but an unbalanced entry
  // never leaves the client.
  const totals = journalTotals(lines);
  const canSubmit = totals.balanced && totals.valid && !post.isPending;
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    if (!canSubmit) return;
    try {
      // Money-affecting: no optimistic balances — wait for the server, then
      // invalidate only what a journal post can affect.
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
      setError(reason instanceof Error ? reason.message : "Entry could not be posted.");
    }
  };
  return (
    <Modal
      open={open}
      title="Journal entry"
      description="Posts to the ledger immediately once debits equal credits."
      onClose={onClose}
      width={560}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="submit"
            form="journal-entry-form"
            loading={post.isPending}
            disabled={!canSubmit}
          >
            Post entry
          </Button>
        </>
      }
    >
      <form id="journal-entry-form" className="lm-form" onSubmit={submit}>
        <div className="lm-form-grid">
          <FormField label="Description" required>
            <TextField
              required
              value={description}
              onChange={(e) => setDescription(e.currentTarget.value)}
              placeholder="Client deposit"
              autoFocus
            />
          </FormField>
          <FormField label="Value date" required>
            <TextField
              required
              type="date"
              value={valueDate}
              onChange={(e) => setValueDate(e.currentTarget.value)}
            />
          </FormField>
        </div>
        {lines.map((line, index) => (
          <div className="lm-form-grid" style={{ gridTemplateColumns: "2fr 1fr 1fr" }} key={index}>
            <FormField label={`Account #${index + 1}`}>
              <TextField
                required
                value={line.account}
                onChange={(e) => updateLine(index, { account: e.currentTarget.value })}
                placeholder="1000"
              />
            </FormField>
            <FormField label="Debit">
              <TextField
                value={line.debit}
                onChange={(e) => updateLine(index, { debit: e.currentTarget.value })}
                placeholder="0.0000"
                inputMode="decimal"
              />
            </FormField>
            <FormField label="Credit">
              <TextField
                value={line.credit}
                onChange={(e) => updateLine(index, { credit: e.currentTarget.value })}
                placeholder="0.0000"
                inputMode="decimal"
              />
            </FormField>
          </div>
        ))}
        <button
          type="button"
          className="fu-link fu-reset"
          onClick={() =>
            setLines((current) => [...current, { account: "", debit: "", credit: "" }])
          }
        >
          + Add line
        </button>
        <Text
          variant="small"
          style={{ color: "var(--lm-text-secondary)" }}
          data-testid="journal-totals"
        >
          Debits {totals.debitTotal} · Credits {totals.creditTotal}
          {!totals.balanced ? ` · Difference ${totals.difference}` : ""}
        </Text>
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

/** AccountsPage (chart of accounts) — live balances + new account /
 * journal entry flows behind the same command path as before. */
export function AccountsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accountsQuery = useQuery({
    // Book-scoped key — a different book's chart can never satisfy this query.
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  const [newAccountOpen, setNewAccountOpen] = useState(false);
  const [entryOpen, setEntryOpen] = useState(false);
  const [search, setSearch] = useState("");
  const accounts = (accountsQuery.data ?? []).filter(
    (account) =>
      !search.trim() ||
      `${account.account_number} ${account.account_name} ${account.account_type}`
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
  );
  return (
    <div className="lm-page">
      <PageHeader
        title="Chart of accounts"
        subtitle="Live balances from your ledger."
        actions={
          <>
            <Button variant="secondary" icon="plus" onClick={() => setNewAccountOpen(true)}>
              New account
            </Button>
            <Button
              icon="plus"
              disabled={book.isLoading || bookId == null}
              onClick={() => setEntryOpen(true)}
            >
              Journal entry
            </Button>
          </>
        }
      />
      <DataCard
        title="Accounts"
        filter={{ search, onSearchChange: setSearch, searchPlaceholder: "Search accounts…" }}
        loading={book.isLoading || accountsQuery.isLoading}
        error={
          book.error || accountsQuery.error
            ? { message: queryError(book.error ?? accountsQuery.error) }
            : null
        }
        onRetry={() => void accountsQuery.refetch()}
        empty={{
          title: "Your chart is empty",
          body: "Create an account or post your first journal entry to begin.",
          action: (
            <Button variant="secondary" onClick={() => setNewAccountOpen(true)}>
              New account
            </Button>
          ),
        }}
      >
        {accounts.map((account: BookAccount) => (
          <RecordRow
            key={account.id}
            initials={account.account_number.slice(0, 1)}
            title={`${account.account_number} · ${account.account_name}`}
            subtitle={account.account_type}
            status={{
              label: account.is_active ? "Active" : "Inactive",
              tone: account.is_active ? "success" : "neutral",
            }}
            trailingTop={displayMoney(account.balance)}
            onClick={() =>
              navigate(`/app/accounting/accounts/${encodeURIComponent(account.account_number)}`)
            }
          />
        ))}
      </DataCard>
      <NewAccountModal
        open={newAccountOpen}
        onClose={() => setNewAccountOpen(false)}
        onSaved={() =>
          void queryClient.invalidateQueries({ queryKey: workspaceKeys.accounts(tenant) })
        }
      />
      <JournalEntryModal
        open={entryOpen && bookId != null}
        bookId={bookId ?? ""}
        onClose={() => setEntryOpen(false)}
        onSaved={() =>
          void queryClient.invalidateQueries({ queryKey: workspaceKeys.accounts(tenant) })
        }
      />
    </div>
  );
}
