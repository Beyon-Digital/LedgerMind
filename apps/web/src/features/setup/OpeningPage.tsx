//! `/app/setup/opening`: the balances a company brings to these books. Before
//! they are posted it is one form: a trial balance over the whole chart, and the
//! customer invoices and supplier bills still open behind the two control
//! accounts. The server checks each change and names every problem; nothing is
//! posted until debits equal credits and both lists match. Once posted the page
//! shows the batch, and reversing it is the only change.
//!
//! What is typed stays while the person moves around the app, in memory only: it
//! is gone on a workspace switch, a sign-out or a reload (which asks first).
//!
//! Expression brief
//! - Context: a bookkeeper copying figures from an old system, once a company.
//! - Personality: exact, patient, plain.
//! - Baseline: low. Rows and figures.
//! - Peaks: the running difference, always in view until it says "Balanced".
//! - Quiet zones: every row. Money never moves.
//! - Levers: position (the bar stays at the bottom edge) and words.
//! - Guardrails: every box is labelled with its account and side; the state is
//!   words, never colour alone; posting and reversing are confirmed.

import { useEffect, useMemo, useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CHART_ACCOUNT_TYPES,
  chartTypeLabel,
  formatAmount,
  onboardingApi,
  openingTotals,
  type OpeningBatch,
  type OpeningBatchRecord,
  type OpeningPreview,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Check, Plus, RotateCcw, X } from "@finops/ui/icons";
import {
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Input,
  SectionTitle,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Textarea,
  buttonVariants,
  toast,
  type PickerItem,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { onWorkspaceChange } from "../../lib/active-workspace";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatDate } from "../../lib/dates";
import { listBookAccounts, usePrimaryBook, type BookAccount } from "../../lib/finance";
import { useOpener } from "../../lib/opener";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { today } from "../inventory/movementData";
import { searchVendors } from "../money-out/billEntry";
import { searchCustomers } from "../sales/salesApi";
import { CHART_HREF, PAGE, setupKeys, setupRefusal, useAttempt } from "./api";
import {
  badAmount,
  blankItem,
  emptyEntry,
  gapSide,
  hasEntries,
  isReadable,
  toBatch,
  unsigned,
  withLine,
  yearStart,
  type ItemEntry,
  type ItemSide,
  type LineSide,
  type OpeningEntry,
} from "./openingModel";
import { LoadFailed, Loading, counted } from "./parts";

const TITLE = "Opening balances";
const day = (iso: string | null): string => formatDate(iso, { dateStyle: "medium" }) ?? "—";

/** What each workspace's person has typed and not posted. */
const drafts = new Map<string, OpeningEntry>();
onWorkspaceChange(({ switched, sessionEnded }) => {
  if (switched || sessionEnded) drafts.clear();
});

const SIDES: Record<
  ItemSide,
  {
    title: string;
    icon: "money-in" | "money-out";
    one: string;
    party: string;
    placeholder: string;
    search: (query: string, options: { signal: AbortSignal }) => Promise<PickerItem[]>;
  }
> = {
  receivables: {
    title: "Open invoices",
    icon: "money-in",
    one: "invoice",
    party: "Customer",
    placeholder: "Choose a customer",
    search: searchCustomers,
  },
  payables: {
    title: "Open bills",
    icon: "money-out",
    one: "bill",
    party: "Vendor",
    placeholder: "Choose a vendor",
    search: searchVendors,
  },
};

/** The value once it has stopped changing for a moment. */
function useSettled<T>(value: T, delay = 400): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

// ---------------------------------------------------------------------------
// the trial balance
// ---------------------------------------------------------------------------

function AmountInput({
  label,
  value,
  onChange,
  placeholder,
}: {
  label: string;
  value: string;
  onChange: (text: string) => void;
  placeholder?: string;
}): React.JSX.Element {
  return (
    <Input
      aria-label={label}
      inputMode="decimal"
      autoComplete="off"
      value={value}
      placeholder={placeholder}
      invalid={badAmount(value)}
      onChange={(event) => onChange(event.target.value)}
      className="min-w-0 text-right tabular-nums"
    />
  );
}

function TrialBalance({
  accounts,
  entry,
  onLine,
}: {
  accounts: readonly BookAccount[];
  entry: OpeningEntry;
  onLine: (account: string, side: LineSide, text: string) => void;
}): React.JSX.Element {
  const { compact } = useViewport();
  const [search, setSearch] = useState("");
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const found = accounts.filter((account) => {
    const text = `${account.account_number} ${account.account_name}`.toLowerCase();
    return words.every((word) => text.includes(word));
  });
  const known: readonly string[] = CHART_ACCOUNT_TYPES;
  const types = [
    ...known,
    ...new Set(
      accounts.map((account) => account.account_type).filter((type) => !known.includes(type)),
    ),
  ];
  const boxes = (account: BookAccount) => {
    const line = entry.lines[account.account_number];
    const name = `${account.account_number} ${account.account_name}`;
    return (["debit", "credit"] as const).map((side) => {
      const word = side === "debit" ? "Debit" : "Credit";
      return (
        <AmountInput
          key={side}
          label={`${word}, ${name}`}
          value={line?.[side] ?? ""}
          // A phone has no columns to head.
          placeholder={compact ? word : undefined}
          onChange={(text) => onLine(account.account_number, side, text)}
        />
      );
    });
  };
  return (
    <section aria-label="Trial balance" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionTitle icon="accounting">Trial balance</SectionTitle>
        <Input
          type="search"
          aria-label="Search accounts"
          placeholder="Search accounts"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          className="sm:max-w-sm"
        />
      </div>
      {found.length === 0 ? <EmptyState icon="search" message="No matches." /> : null}
      {types.map((type) => {
        const rows = found.filter((account) => account.account_type === type);
        if (rows.length === 0) return null;
        const label = chartTypeLabel(type);
        return (
          <Table key={type} aria-label={label}>
            <TableHeader>
              <TableRow>
                <TableHead>{label}</TableHead>
                {compact ? null : (
                  <>
                    <TableHead numeric className="w-1/4">
                      Debit
                    </TableHead>
                    <TableHead numeric className="w-1/4">
                      Credit
                    </TableHead>
                  </>
                )}
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((account) => {
                const [debit, credit] = boxes(account);
                return (
                  <TableRow key={account.id}>
                    <TableCell>
                      <div className="flex flex-col gap-2">
                        <span>
                          <span className="tabular-nums text-text-3">{account.account_number}</span>{" "}
                          {account.account_name}
                        </span>
                        {compact ? (
                          <div className="grid grid-cols-2 gap-2">
                            {debit}
                            {credit}
                          </div>
                        ) : null}
                      </div>
                    </TableCell>
                    {compact ? null : (
                      <>
                        <TableCell>{debit}</TableCell>
                        <TableCell>{credit}</TableCell>
                      </>
                    )}
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        );
      })}
    </section>
  );
}

// ---------------------------------------------------------------------------
// open invoices and bills
// ---------------------------------------------------------------------------

function OpenItems({
  side,
  rows,
  asOf,
  control,
  entered,
  currency,
  onChange,
}: {
  side: ItemSide;
  rows: readonly ItemEntry[];
  asOf: string | null;
  /** The control account's balance in the trial balance, once it is known. */
  control: { account: string; balance: string } | null;
  entered: string;
  currency: string | null;
  onChange: (rows: ItemEntry[]) => void;
}): React.JSX.Element {
  const words = SIDES[side];
  const patch = (key: string, over: Partial<ItemEntry>) =>
    onChange(rows.map((row) => (row.key === key ? { ...row, ...over } : row)));
  const matches = control !== null && openingGap(control.balance, entered) === null;
  const idle = control === null && rows.length === 0;
  return (
    <section aria-label={words.title} className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col">
          <SectionTitle icon={words.icon}>{words.title}</SectionTitle>
          {idle || control === null ? null : (
            <span className="text-sm text-text-2">
              {matches
                ? `Matches account ${control.account}`
                : `${formatAmount(entered, currency)} of ${formatAmount(control.balance, currency)} in account ${control.account}`}
            </span>
          )}
        </div>
        <Button variant="secondary" onClick={() => onChange([...rows, blankItem()])}>
          <Plus aria-hidden="true" />
          {`Add ${words.one}`}
        </Button>
      </div>
      <ol className="m-0 flex list-none flex-col gap-3 p-0">
        {rows.map((row, index) => {
          const which = `${words.one} ${index + 1}`;
          return (
            <li
              key={row.key}
              aria-label={which.charAt(0).toUpperCase() + which.slice(1)}
              className="flex flex-col gap-3 rounded-card border border-border p-4"
            >
              <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-5">
                <Field label={words.party}>
                  {({ id, ...aria }) => (
                    <EntityPicker<PickerItem>
                      {...aria}
                      id={id}
                      value={row.party}
                      onChange={(party) => patch(row.key, { party })}
                      search={(query, signal) => words.search(query, { signal })}
                      placeholder={words.placeholder}
                    />
                  )}
                </Field>
                <Field label="Number">
                  {({ id, invalid, ...aria }) => (
                    <Input
                      {...aria}
                      id={id}
                      invalid={invalid}
                      autoComplete="off"
                      value={row.reference}
                      onChange={(event) => patch(row.key, { reference: event.target.value })}
                    />
                  )}
                </Field>
                <Field label="Date">
                  {({ id, invalid, ...aria }) => (
                    <DatePicker
                      {...aria}
                      id={id}
                      invalid={invalid}
                      max={asOf ?? undefined}
                      value={row.document_date}
                      onValueChange={(document_date) => patch(row.key, { document_date })}
                    />
                  )}
                </Field>
                <Field label="Due">
                  {({ id, invalid, ...aria }) => (
                    <DatePicker
                      {...aria}
                      id={id}
                      invalid={invalid}
                      min={row.document_date ?? undefined}
                      value={row.due_date}
                      onValueChange={(due_date) => patch(row.key, { due_date })}
                    />
                  )}
                </Field>
                <Field label="Still owed" error={badAmount(row.amount) ? "Enter an amount." : null}>
                  {({ id, invalid, ...aria }) => (
                    <Input
                      {...aria}
                      id={id}
                      invalid={invalid}
                      inputMode="decimal"
                      autoComplete="off"
                      value={row.amount}
                      onChange={(event) => patch(row.key, { amount: event.target.value })}
                      className="text-right tabular-nums"
                    />
                  )}
                </Field>
              </div>
              <div className="flex justify-end">
                <Button
                  variant="ghost"
                  size="compact"
                  aria-label={`Remove ${which}`}
                  onClick={() => onChange(rows.filter((other) => other.key !== row.key))}
                >
                  <X aria-hidden="true" />
                  Remove
                </Button>
              </div>
            </li>
          );
        })}
      </ol>
    </section>
  );
}

/** What is left between a control balance and its documents; `null` at zero. */
function openingGap(control: string, entered: string): string | null {
  const { difference } = openingTotals({
    as_of_date: "",
    lines: [
      { account_number: "control", debit: control },
      { account_number: "entered", credit: entered },
    ],
  });
  return gapSide(difference) === "balanced" ? null : difference;
}

// ---------------------------------------------------------------------------
// the form
// ---------------------------------------------------------------------------

function TotalsBar({
  batch,
  currency,
}: {
  batch: OpeningBatch;
  currency: string | null;
}): React.JSX.Element {
  const totals = openingTotals(batch);
  const side = gapSide(totals.difference);
  const figure = (label: string, amount: string) => (
    <div className="flex flex-col">
      <dt className="text-xs text-text-3">{label}</dt>
      <dd className="m-0 whitespace-nowrap text-sm font-medium tabular-nums text-text">
        {formatAmount(amount, currency)}
      </dd>
    </div>
  );
  return (
    <div className="sticky bottom-0 z-10 flex flex-wrap items-center justify-between gap-3 border-t border-border-strong bg-bg py-3">
      <dl className="m-0 flex flex-wrap gap-6">
        {figure("Debit", totals.debit)}
        {figure("Credit", totals.credit)}
      </dl>
      <p role="status" className="m-0 text-base font-semibold tabular-nums text-text">
        {batch.lines.length === 0
          ? "Nothing entered"
          : side === "balanced"
            ? "Balanced"
            : `${formatAmount(unsigned(totals.difference), currency)} more ${side}`}
      </p>
    </div>
  );
}

function Problems({ problems }: { problems: readonly string[] }): React.JSX.Element | null {
  if (problems.length === 0) return null;
  return (
    <section aria-label="Before you can post" className="flex flex-col gap-2">
      <SectionTitle icon="tasks">Before you can post</SectionTitle>
      <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm text-text-2">
        {problems.map((problem) => (
          <li key={problem}>{problem}</li>
        ))}
      </ul>
    </section>
  );
}

function OpeningForm({
  accounts,
  asOf,
  earlier,
}: {
  accounts: readonly BookAccount[];
  asOf: string;
  earlier: readonly OpeningBatchRecord[];
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const currency = useBaseCurrency();
  const attempt = useAttempt("setup.opening.post");
  const opener = useOpener();
  const [entry, setEntryState] = useState(() => drafts.get(tenant) ?? emptyEntry(asOf));
  const [confirming, setConfirming] = useState(false);
  const setEntry = (next: OpeningEntry) => {
    drafts.set(tenant, next);
    setEntryState(next);
  };
  const dirty = hasEntries(entry);
  useEffect(() => {
    if (!dirty) return;
    const ask = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener("beforeunload", ask);
    return () => window.removeEventListener("beforeunload", ask);
  }, [dirty]);

  const batch = useMemo(() => toBatch(entry), [entry]);
  const settled = useSettled(batch);
  const readable = isReadable(entry);
  const preview = useQuery({
    queryKey: setupKeys.openingPreview(tenant, settled),
    // Both must hold: what is typed now, and what is about to be sent.
    enabled: readable && settled === batch,
    placeholderData: keepPreviousData,
    retry: false,
    queryFn: ({ signal }) => onboardingApi.previewOpening(settled, { signal }),
  });
  const checked: OpeningPreview | null =
    readable && settled === batch && preview.isSuccess && !preview.isPlaceholderData
      ? preview.data
      : null;
  const known = readable ? (checked ?? preview.data ?? null) : null;

  const post = useMutation({
    mutationFn: () => attempt.run(batch, (key) => onboardingApi.postOpening(batch, key)),
    onSuccess: async () => {
      drafts.delete(tenant);
      setConfirming(false);
      toast.success("Opening balances posted");
      // Balances, invoices, bills, reports and the checklist all moved.
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant(tenant) });
    },
  });
  const totals = openingTotals(batch);
  const setItems = (side: ItemSide) => (rows: ItemEntry[]) => setEntry({ ...entry, [side]: rows });
  const control = (side: ItemSide) => {
    if (!known) return null;
    const account = side === "receivables" ? known.receivable_control : known.payable_control;
    const balance =
      side === "receivables" ? known.totals.receivable_control : known.totals.payable_control;
    return account && (openingGap(balance, "0") !== null || entry[side].length > 0)
      ? { account, balance }
      : null;
  };

  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        actions={
          <HeaderAction
            icon={Check}
            label="Post"
            primary
            disabled={!checked?.can_post || post.isPending}
            onClick={() => {
              post.reset();
              opener.remember();
              setConfirming(true);
            }}
          />
        }
      />
      <Field label="As of" className="sm:max-w-sm">
        {({ id, invalid, ...aria }) => (
          <DatePicker
            {...aria}
            id={id}
            invalid={invalid}
            value={entry.as_of_date}
            onValueChange={(as_of_date) => setEntry({ ...entry, as_of_date })}
          />
        )}
      </Field>
      <TrialBalance
        accounts={accounts}
        entry={entry}
        onLine={(account, side, text) => setEntry(withLine(entry, account, side, text))}
      />
      {(["receivables", "payables"] as const).map((side) => (
        <OpenItems
          key={side}
          side={side}
          rows={entry[side]}
          asOf={entry.as_of_date}
          control={control(side)}
          entered={totals[side]}
          currency={currency}
          onChange={setItems(side)}
        />
      ))}
      {preview.isError && readable ? (
        <LoadFailed
          message={setupRefusal(preview.error, "We couldn’t check these balances.")}
          onRetry={() => void preview.refetch()}
        />
      ) : null}
      <Problems problems={known?.problems ?? []} />
      <Earlier batches={earlier} />
      <TotalsBar batch={batch} currency={currency} />
      <Dialog
        open={confirming}
        onOpenChange={(open) => {
          if (!post.isPending) setConfirming(open);
        }}
      >
        <DialogContent
          title="Post opening balances?"
          description={[
            `As of ${day(batch.as_of_date)}`,
            formatAmount(totals.debit, currency),
            checked?.documents ? `${counted(checked.documents, "open document")}` : null,
          ]
            .filter(Boolean)
            .join(" · ")}
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={post.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button variant="primary" pending={post.isPending} onClick={() => post.mutate()}>
                Post
              </Button>
            </>
          }
        >
          {post.isError ? (
            <InlineError
              message={setupRefusal(post.error, "The balances could not be posted. Try again.")}
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

// ---------------------------------------------------------------------------
// a posted batch
// ---------------------------------------------------------------------------

function ReverseDialog({
  batch,
  open,
  onOpenChange,
  onCloseAutoFocus,
}: {
  batch: OpeningBatchRecord;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCloseAutoFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("setup.opening.reverse");
  const [reason, setReason] = useState("");
  const reverse = useMutation({
    mutationFn: () => {
      const input = { batch_id: batch.batch_id, reason: reason.trim() };
      return attempt.run(input, (key) => onboardingApi.reverseOpening(input, key));
    },
    onSuccess: async () => {
      onOpenChange(false);
      toast.success("Opening balances reversed");
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant(tenant) });
    },
  });
  const documents = batch.items.length;
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!reverse.isPending) onOpenChange(next);
      }}
    >
      <DialogContent
        title="Reverse opening balances?"
        description={
          documents > 0
            ? `The journal is reversed and ${counted(documents, "open document")} cancelled.`
            : "The journal is reversed."
        }
        onCloseAutoFocus={onCloseAutoFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button variant="secondary" disabled={reverse.isPending}>
                Cancel
              </Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              pending={reverse.isPending}
              disabled={!reason.trim()}
              onClick={() => reverse.mutate()}
            >
              Reverse
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Field label="Reason">
            {({ id, invalid, ...aria }) => (
              <Textarea
                {...aria}
                id={id}
                invalid={invalid}
                value={reason}
                disabled={reverse.isPending}
                onChange={(event) => setReason(event.target.value)}
              />
            )}
          </Field>
          {reverse.isError ? (
            <InlineError
              message={setupRefusal(
                reverse.error,
                "The balances could not be reversed. Try again.",
              )}
            />
          ) : null}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function BatchItems({ batch }: { batch: OpeningBatchRecord }): React.JSX.Element | null {
  const { compact } = useViewport();
  if (batch.items.length === 0) return null;
  return (
    <>
      {(["RECEIVABLE", "PAYABLE"] as const).map((side) => {
        const rows = batch.items.filter((item) => item.side === side);
        if (rows.length === 0) return null;
        const words = SIDES[side === "RECEIVABLE" ? "receivables" : "payables"];
        return (
          <section key={side} aria-label={words.title} className="flex flex-col gap-2">
            <SectionTitle icon={words.icon}>{words.title}</SectionTitle>
            <Table aria-label={words.title}>
              <TableHeader>
                <TableRow>
                  <TableHead>{words.party}</TableHead>
                  {compact ? null : <TableHead>Number</TableHead>}
                  {compact ? null : <TableHead>Due</TableHead>}
                  <TableHead numeric>Still owed</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((item) => (
                  <TableRow key={item.item_id}>
                    <TableCell>
                      <div className="flex flex-col items-start">
                        <Link
                          href={
                            side === "RECEIVABLE"
                              ? `/app/money/invoices/${encodeURIComponent(item.header_id)}`
                              : "/app/money/bills"
                          }
                          className="py-1 font-medium"
                        >
                          {item.party_name}
                        </Link>
                        {compact ? (
                          <span className="text-xs text-text-2">
                            {`${item.reference} · Due ${day(item.due_date)}`}
                          </span>
                        ) : null}
                      </div>
                    </TableCell>
                    {compact ? null : <TableCell>{item.reference}</TableCell>}
                    {compact ? null : <TableCell>{day(item.due_date)}</TableCell>}
                    <TableCell numeric>{formatAmount(item.amount, batch.currency)}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </section>
        );
      })}
    </>
  );
}

/** Batches that were reversed: a quiet record, closed at first. */
function Earlier({
  batches,
}: {
  batches: readonly OpeningBatchRecord[];
}): React.JSX.Element | null {
  if (batches.length === 0) return null;
  return (
    <Disclosure summary="Reversed before">
      <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm">
        {batches.map((batch) => (
          <li key={batch.batch_id} className="flex flex-col">
            <span className="text-text">
              {`${day(batch.as_of_date)} · ${formatAmount(batch.total_debit, batch.currency)}`}
            </span>
            {batch.reversal_reason ? (
              <span className="text-text-2">{batch.reversal_reason}</span>
            ) : null}
          </li>
        ))}
      </ul>
    </Disclosure>
  );
}

function PostedOpening({
  batch,
  earlier,
}: {
  batch: OpeningBatchRecord;
  earlier: readonly OpeningBatchRecord[];
}): React.JSX.Element {
  const [reversing, setReversing] = useState(false);
  const opener = useOpener();
  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        subtitle={`Posted as of ${day(batch.as_of_date)}`}
        actions={
          <HeaderAction
            icon={RotateCcw}
            label="Reverse"
            danger
            onClick={() => {
              opener.remember();
              setReversing(true);
            }}
          />
        }
      />
      <Table aria-label="Trial balance">
        <TableHeader>
          <TableRow>
            <TableHead>Account</TableHead>
            <TableHead numeric>Debit</TableHead>
            <TableHead numeric>Credit</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {batch.lines.map((line) => (
            <TableRow key={line.account_number}>
              <TableCell>
                <span className="tabular-nums text-text-3">{line.account_number}</span>{" "}
                {line.account_name}
              </TableCell>
              <TableCell numeric>
                {gapSide(line.debit) === "balanced" ? "" : formatAmount(line.debit, batch.currency)}
              </TableCell>
              <TableCell numeric>
                {gapSide(line.credit) === "balanced"
                  ? ""
                  : formatAmount(line.credit, batch.currency)}
              </TableCell>
            </TableRow>
          ))}
          <TableRow className="font-semibold">
            <TableCell>Total</TableCell>
            <TableCell numeric>{formatAmount(batch.total_debit, batch.currency)}</TableCell>
            <TableCell numeric>{formatAmount(batch.total_credit, batch.currency)}</TableCell>
          </TableRow>
        </TableBody>
      </Table>
      <BatchItems batch={batch} />
      <Earlier batches={earlier} />
      <ReverseDialog
        batch={batch}
        open={reversing}
        onOpenChange={setReversing}
        onCloseAutoFocus={opener.restore}
      />
    </div>
  );
}

// ---------------------------------------------------------------------------

export function OpeningPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const opening = useQuery({
    queryKey: setupKeys.opening(tenant),
    queryFn: ({ signal }) => onboardingApi.opening({ signal }),
  });
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const entering = opening.isSuccess && opening.data.posted === null;
  const accounts = useQuery({
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: entering && bookId !== null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    enabled: entering,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });

  const frame = (body: React.ReactNode) => (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {body}
    </div>
  );
  if (opening.isError) {
    return frame(
      <LoadFailed
        message="We couldn’t load the opening balances."
        onRetry={() => void opening.refetch()}
      />,
    );
  }
  if (opening.isPending) return frame(<Loading label="Loading opening balances" />);
  const { posted, batches } = opening.data;
  const earlier = batches.filter((batch) => batch.status === "REVERSED");
  if (posted) return <PostedOpening batch={posted} earlier={earlier} />;
  if (accounts.isError || book.isError) {
    return frame(
      <LoadFailed
        message="We couldn’t load the chart of accounts."
        onRetry={() => void (book.isError ? book : accounts).refetch()}
      />,
    );
  }
  if (accounts.isPending || preferences.isPending) {
    return frame(<Loading label="Loading the chart of accounts" />);
  }
  const active = accounts.data.filter((account) => account.is_active);
  if (active.length === 0) {
    return frame(
      <EmptyState
        icon="accounting"
        message="There are no accounts yet."
        action={
          <Link
            href={CHART_HREF}
            data-slot="button"
            className={buttonVariants({ variant: "primary" })}
          >
            Set up accounts
          </Link>
        }
      />,
    );
  }
  return (
    <OpeningForm
      key={tenant}
      accounts={active}
      asOf={yearStart(today(), preferences.data?.fiscal_year_start_month ?? 1)}
      earlier={earlier}
    />
  );
}
