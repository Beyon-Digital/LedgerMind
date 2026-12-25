//! Bank accounts on the Banking page: the registered accounts and the dialog
//! that opens one. The server wants a MASKED reference, so the person gives the
//! last four digits and we send `****` plus those digits, never a full number.

import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MoreHorizontal, Plus } from "@finops/ui/icons";
import { formatAmount } from "@finops/api-client";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  EmptyState,
  EntityPicker,
  Field,
  IconChip,
  InlineError,
  Input,
  SectionTitle,
  Select,
  Skeleton,
  type PickerItem,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { Link } from "../../lib/router";
import { useOpener } from "../../lib/opener";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { initialsOf } from "../money-in/shared";
import {
  openBankAccount,
  searchAccounts,
  suiteKeys,
  type AccountOption,
  type BankAccount,
} from "../suite/api";
import type { AccountSummary } from "../lists/api";
import { AccountDetailsDialog } from "../payment-runs/AccountDetailsDialog";

type Connector = "CSV" | "OFX" | "QFX" | "MT940" | "CAMT053" | "MANUAL";

const CONNECTOR_OPTIONS: readonly { value: Connector; label: string }[] = [
  { value: "CSV", label: "CSV file" },
  { value: "OFX", label: "OFX file" },
  { value: "QFX", label: "QFX file" },
  { value: "MT940", label: "MT940 file" },
  { value: "CAMT053", label: "CAMT.053 file" },
  { value: "MANUAL", label: "Manual" },
];

const CURRENCY_OPTIONS = ["INR", "USD", "EUR", "GBP", "AED", "SGD", "AUD", "CAD"].map((code) => ({
  value: code,
  label: code,
}));

const CONNECTOR_LABEL: Record<string, string> = {
  CSV: "CSV import",
  OFX: "OFX import",
  QFX: "QFX import",
  MT940: "MT940 import",
  CAMT053: "CAMT.053 import",
  MANUAL: "Manual entry",
};

/** `****` + the four digits: the only reference we ever send. */
export function maskedReference(lastFour: string): string {
  return `****${lastFour.trim()}`;
}

export function isLastFour(value: string): boolean {
  return /^\d{4}$/.test(value.trim());
}

interface AccountItem extends PickerItem {
  account: AccountOption;
}

export function OpenAccountDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.accounts,
    enabled: open,
  });

  const [displayName, setDisplayName] = useState("");
  const [institution, setInstitution] = useState("");
  const [currency, setCurrency] = useState("");
  const [lastFour, setLastFour] = useState("");
  const [connector, setConnector] = useState<Connector>("CSV");
  const [ledger, setLedger] = useState<AccountItem | null>(null);
  const [submitted, setSubmitted] = useState(false);

  // Start on the workspace's own currency when the person has not chosen one.
  const baseCurrency = preferences.data?.base_currency;
  useEffect(() => {
    if (!currency && baseCurrency && CURRENCY_OPTIONS.some((o) => o.value === baseCurrency)) {
      setCurrency(baseCurrency);
    }
  }, [baseCurrency, currency]);

  const reset = () => {
    setDisplayName("");
    setInstitution("");
    setCurrency("");
    setLastFour("");
    setConnector("CSV");
    setLedger(null);
    setSubmitted(false);
    mutation.reset();
  };

  const attempt = useAttempt("banking.account.open");
  const mutation = useMutation({
    mutationFn: () => {
      const account = {
        display_name: displayName.trim(),
        institution: institution.trim() || undefined,
        currency,
        external_ref_masked: maskedReference(lastFour),
        connector,
        ledger_account_id: ledger?.id ?? null,
      };
      return attempt.hold(account, (key) => openBankAccount(account, key));
    },
    onSuccess: async () => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: suiteKeys.bankAccounts() }),
        queryClient.invalidateQueries({ queryKey: workspaceKeys.banking() }),
        queryClient.invalidateQueries({ queryKey: workspaceKeys.cashAccounts() }),
      ]);
      reset();
      onOpenChange(false);
    },
  });

  const errors = {
    name: displayName.trim() ? null : "Enter a name for this account.",
    currency: currency ? null : "Choose a currency.",
    lastFour: isLastFour(lastFour) ? null : "Enter the last four digits of the account.",
    ledger: ledger ? null : "Choose the ledger account this bank account posts to.",
  };
  const valid = !errors.name && !errors.currency && !errors.lastFour && !errors.ledger;

  const searchLedger = async (q: string, signal: AbortSignal): Promise<AccountItem[]> => {
    const page = await searchAccounts({ q, account_type: "ASSET", limit: 20 }, { signal }, bookId);
    return page.items.map((account) => ({
      id: account.id,
      label: `${account.account_number} ${account.account_name}`,
      account,
    }));
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !mutation.isPending) reset();
        onOpenChange(next);
      }}
    >
      <DialogContent
        title="Open a bank account"
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={mutation.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              type="submit"
              form="open-bank-account-form"
              variant="primary"
              disabled={mutation.isPending}
            >
              {mutation.isPending ? "Opening…" : "Open account"}
            </Button>
          </>
        }
      >
        <form
          id="open-bank-account-form"
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            setSubmitted(true);
            if (valid && !mutation.isPending) mutation.mutate();
          }}
        >
          <Field label="Display name" required error={submitted ? errors.name : null}>
            {(c) => (
              <Input
                {...c}
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                autoComplete="off"
              />
            )}
          </Field>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field label="Currency" required error={submitted ? errors.currency : null}>
              {(c) => (
                <Select
                  {...c}
                  value={currency}
                  onValueChange={setCurrency}
                  options={CURRENCY_OPTIONS}
                  placeholder="Choose a currency"
                />
              )}
            </Field>
            <Field
              label="Last four digits of the account"
              required
              error={submitted ? errors.lastFour : null}
            >
              {(c) => (
                <Input
                  {...c}
                  value={lastFour}
                  onChange={(e) => setLastFour(e.target.value.replace(/\D/g, "").slice(0, 4))}
                  inputMode="numeric"
                  maxLength={4}
                  autoComplete="off"
                />
              )}
            </Field>
          </div>
          <Field label="Ledger account" required error={submitted ? errors.ledger : null}>
            {(c) => (
              <EntityPicker<AccountItem>
                {...c}
                value={ledger}
                onChange={setLedger}
                search={searchLedger}
                placeholder="Choose an account"
                searchPlaceholder="Search accounts"
                emptyText="No asset accounts match."
              />
            )}
          </Field>
          <Disclosure summary="More details">
            <Field label="Institution">
              {(c) => (
                <Input
                  {...c}
                  value={institution}
                  onChange={(e) => setInstitution(e.target.value)}
                  autoComplete="off"
                />
              )}
            </Field>
            <Field label="Import format">
              {(c) => (
                <Select
                  {...c}
                  value={connector}
                  onValueChange={(v) => setConnector(v as Connector)}
                  options={CONNECTOR_OPTIONS}
                />
              )}
            </Field>
          </Disclosure>
          {mutation.isError ? (
            <InlineError
              message={
                mutation.error instanceof Error
                  ? mutation.error.message
                  : "The account was not opened. Check the details and try again."
              }
            />
          ) : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

function statusLabel(status: string): string {
  const lower = status.toLowerCase().replace(/_/g, " ");
  return lower.charAt(0).toUpperCase() + lower.slice(1);
}

function AccountRow({ account, summary }: { account: BankAccount; summary?: AccountSummary }) {
  const [details, setDetails] = useState(false);
  const opener = useOpener();
  const meta = [
    account.institution,
    account.external_ref_masked,
    account.currency,
    CONNECTOR_LABEL[account.connector] ?? account.connector,
  ].filter(Boolean);
  return (
    <li className="flex min-h-11 flex-wrap items-center justify-between gap-x-4 gap-y-1 border-b border-border py-2 last:border-b-0">
      <IconChip icon="bank" initials={initialsOf(account.institution)} />
      <div className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-medium text-text">{account.display_name}</span>
        <span className="truncate text-xs text-text-3">{meta.join(" · ")}</span>
      </div>
      {summary ? (
        <div className="flex flex-col items-end">
          <span className="text-sm font-medium whitespace-nowrap tabular-nums text-text">
            {formatAmount(summary.book_balance, summary.currency)}
          </span>
          {summary.to_review_count > 0 ? (
            <Link
              href={`/app/money/bank/review?account=${encodeURIComponent(account.bank_account_id)}`}
              className="text-sm font-medium text-accent"
            >
              {summary.to_review_count} to review
            </Link>
          ) : null}
        </div>
      ) : null}
      <Badge tone={account.status === "ACTIVE" ? "success" : "neutral"}>
        {statusLabel(account.status)}
      </Badge>
      {account.status === "ACTIVE" ? (
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon"
              aria-label={`More for ${account.display_name}`}
              onFocus={opener.remember}
            >
              <MoreHorizontal aria-hidden="true" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onSelect={() => setDetails(true)}>
              {account.bank_details_stored ? "Change account number" : "Add account number"}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
      {details ? (
        <AccountDetailsDialog
          account={{ bank_account_id: account.bank_account_id, name: account.display_name }}
          onClose={() => setDetails(false)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </li>
  );
}

/** The registered accounts, with the one action that opens another. */
export function BankAccountsSection({
  accounts,
  summaries,
  summaryError = null,
  onRetrySummaries,
  loading,
  error,
  onRetry,
  onOpen,
}: {
  accounts: readonly BankAccount[];
  /** Book balance and lines to review, by account. */
  summaries?: readonly AccountSummary[];
  summaryError?: string | null;
  onRetrySummaries?: () => void;
  loading: boolean;
  error: string | null;
  onRetry: () => void;
  onOpen: () => void;
}): React.JSX.Element {
  const hasAccounts = accounts.length > 0;
  return (
    <section aria-label="Bank accounts" className="flex flex-col gap-3">
      {loading || error || hasAccounts ? (
        <SectionTitle
          icon="bank"
          aside={
            hasAccounts ? (
              <Button variant="ghost" onClick={onOpen}>
                <Plus aria-hidden="true" />
                Open account
              </Button>
            ) : null
          }
        >
          Bank accounts
        </SectionTitle>
      ) : null}
      {loading ? (
        <div className="flex flex-col gap-2" role="status" aria-label="Loading bank accounts">
          <Skeleton className="h-11" />
          <Skeleton className="h-11" />
        </div>
      ) : error ? (
        <InlineError
          message={error}
          action={
            <Button size="compact" onClick={onRetry}>
              Try again
            </Button>
          }
        />
      ) : hasAccounts ? (
        <>
          {summaryError ? (
            <InlineError
              message={`Couldn’t load balances. ${summaryError}`}
              action={
                <Button size="compact" onClick={onRetrySummaries}>
                  Try again
                </Button>
              }
            />
          ) : null}
          <ul className="flex flex-col">
            {accounts.map((a) => (
              <AccountRow
                key={a.bank_account_id}
                account={a}
                summary={summaries?.find((s) => s.bank_account_id === a.bank_account_id)}
              />
            ))}
          </ul>
        </>
      ) : (
        <EmptyState
          icon="bank"
          message="No bank accounts yet"
          action={
            <Button variant="primary" onClick={onOpen}>
              <Plus aria-hidden="true" />
              Open account
            </Button>
          }
        />
      )}
    </section>
  );
}
