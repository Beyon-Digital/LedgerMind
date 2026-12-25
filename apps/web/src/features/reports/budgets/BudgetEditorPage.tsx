//! `/app/tools/reports/budgets/new` and `/:id`: one budget as a grid of
//! accounts by periods. Boxes hold text; the totals are the server's, asked for
//! as the grid settles. Saving a budget that exists makes a new revision, and
//! every earlier one stays readable. A retired budget only reads.

import { useEffect, useMemo, useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, X } from "@finops/ui/icons";
import {
  MAX_BUDGET_ACCOUNTS,
  budgets,
  formatMoney,
  type Budget,
  type BudgetAccountType,
  type BudgetGrid,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  Skeleton,
  toast,
  type PickerItem,
} from "@finops/ui/primitives";

import { useAttempt } from "../../../lib/attempt";
import { useBaseCurrency } from "../../../lib/base-currency";
import { listFiscalPeriods } from "../../../lib/close";
import { formatDate } from "../../../lib/dates";
import { usePrimaryBook } from "../../../lib/finance";
import { useOpener } from "../../../lib/opener";
import { stale, workspaceKeys } from "../../../lib/query";
import { replace } from "../../../lib/router";
import { useActiveTenant } from "../../../lib/ui-hooks";
import { useMay } from "../../payment-runs/parts";
import { searchAccounts } from "../../suite/api";
import { describeRange, formatMonth, todayIso } from "../period";
import { budgetRefusal, isStale } from "../words";
import {
  BUDGET_STATUS,
  badAmount,
  budgetHref,
  budgetKeys,
  carriedAcross,
  currentYear,
  fiscalYears,
  ordered,
  rowOf,
  toLines,
  type FiscalYear,
  type GridRow,
} from "./model";
import { CsvDialog, LastYearDialog } from "./StartDialogs";

const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";

/** The value once it has stopped changing for a moment. */
function useSettled<T>(value: T, delay = 400): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

interface AccountItem extends PickerItem {
  number: string;
  type: BudgetAccountType;
}

async function searchBudgetable(
  query: string,
  bookId: string | null,
  signal: AbortSignal,
): Promise<AccountItem[]> {
  const pages = await Promise.all(
    (["REVENUE", "EXPENSE"] as const).map((account_type) =>
      searchAccounts({ q: query || undefined, account_type, limit: 25 }, { signal }, bookId),
    ),
  );
  return pages.flatMap((page, index) =>
    page.items
      .filter((account) => account.is_active)
      .map((account) => ({
        id: account.id,
        label: account.account_name,
        detail: account.account_number,
        number: account.account_number,
        type: index === 0 ? ("REVENUE" as const) : ("EXPENSE" as const),
      })),
  );
}

const HEAD = "px-2 py-2 text-right text-sm font-medium whitespace-nowrap text-text-2";
/** The account names stay while the periods scroll under them. */
const NAME = "sticky left-0 z-10 bg-bg px-2 py-2 text-left text-sm";
const FIGURE = "px-2 py-2 text-right text-sm tabular-nums whitespace-nowrap text-text";

function Grid({
  rows,
  periods,
  totals,
  currency,
  refreshing,
  onChange,
}: {
  rows: readonly GridRow[];
  periods: readonly { start: string; end: string }[];
  totals: BudgetGrid | null;
  currency: string | null;
  refreshing: boolean;
  /** Absent for a budget that only reads. */
  onChange?: (rows: GridRow[]) => void;
}): React.JSX.Element {
  const set = (id: string, change: (row: GridRow) => GridRow) =>
    onChange?.(rows.map((row) => (row.account_id === id ? change(row) : row)));
  const totalOf = new Map(totals?.lines.map((line) => [line.account_id, line.total]));
  const money = (value: string | undefined) => (value ? formatMoney(value, currency) : "—");
  const months = periods.map((period) => formatMonth(period.start, period.end));
  const total = (label: string, key: "revenue" | "expense" | "net") => (
    <tr key={key} className="border-b border-border-strong font-semibold">
      <th scope="row" className={`${NAME} font-semibold text-text`}>
        {label}
      </th>
      {months.map((month, index) => (
        <td key={month} className={FIGURE}>
          {money(totals?.totals[key].amounts[index])}
        </td>
      ))}
      <td className={FIGURE}>{money(totals?.totals[key].total)}</td>
      {onChange ? <td /> : null}
    </tr>
  );
  return (
    // Its own box: the page never scrolls sideways.
    <div
      className="w-full overflow-x-auto"
      role="region"
      aria-label="Budget amounts"
      aria-busy={refreshing}
      tabIndex={0}
    >
      <table className="border-collapse text-sm">
        <thead>
          <tr className="border-b border-border-strong">
            <th scope="col" className={`${NAME} font-medium text-text-2`}>
              Account
            </th>
            {months.map((month) => (
              <th key={month} scope="col" className={HEAD}>
                {month}
              </th>
            ))}
            <th scope="col" className={HEAD}>
              Year
            </th>
            {onChange ? (
              <th scope="col">
                <span className="sr-only">Actions</span>
              </th>
            ) : null}
          </tr>
        </thead>
        <tbody>
          {(["REVENUE", "EXPENSE"] as const).map((type) => {
            const own = rows.filter((row) => row.account_type === type);
            if (own.length === 0) return null;
            return [
              ...own.map((row) => {
                const name = `${row.account_number} ${row.account_name}`;
                return (
                  <tr key={row.account_id} className="border-b border-border">
                    <th scope="row" className={`${NAME} font-normal text-text`}>
                      <span className="block break-words sm:w-max sm:max-w-sm">
                        <span className="tabular-nums text-text-3">{row.account_number}</span>{" "}
                        {row.account_name}
                      </span>
                    </th>
                    {row.amounts.map((amount, index) => (
                      <td key={months[index]} className={onChange ? "px-1 py-1" : FIGURE}>
                        {onChange ? (
                          <Input
                            aria-label={`${name}, ${months[index]}`}
                            inputMode="decimal"
                            autoComplete="off"
                            invalid={badAmount(amount)}
                            value={amount}
                            size={12}
                            className="w-auto text-right tabular-nums"
                            onChange={(event) =>
                              set(row.account_id, (held) => ({
                                ...held,
                                amounts: held.amounts.map((old, at) =>
                                  at === index ? event.target.value : old,
                                ),
                              }))
                            }
                          />
                        ) : (
                          money(amount || "0.0000")
                        )}
                      </td>
                    ))}
                    <td className={FIGURE}>{money(totalOf.get(row.account_id))}</td>
                    {onChange ? (
                      <td className="whitespace-nowrap">
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={`Copy the first amount across, ${name}`}
                          title="Copy the first amount across"
                          disabled={row.amounts.every((amount) => amount.trim() === "")}
                          onClick={() => set(row.account_id, carriedAcross)}
                        >
                          <ArrowRight aria-hidden="true" />
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={`Remove ${name}`}
                          title="Remove"
                          onClick={() =>
                            onChange(rows.filter((other) => other.account_id !== row.account_id))
                          }
                        >
                          <X aria-hidden="true" />
                        </Button>
                      </td>
                    ) : null}
                  </tr>
                );
              }),
              total(
                type === "REVENUE" ? "Total income" : "Total spending",
                type === "REVENUE" ? "revenue" : "expense",
              ),
            ];
          })}
          {total("Net", "net")}
        </tbody>
      </table>
    </div>
  );
}

function StatusDialog({
  budget,
  next,
  onClose,
  onCloseFocus,
}: {
  budget: Budget;
  next: "ACTIVE" | "RETIRED";
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("reporting.budget.set_status");
  const activate = next === "ACTIVE";
  const change = useMutation({
    meta: { success: activate ? "Budget active" : "Budget retired" },
    mutationFn: async () => {
      const input = {
        budget_id: budget.budget_id,
        expected_revision: budget.latest_revision,
        status: next,
      };
      await attempt.hold(input, (key) => budgets.setStatus(input, key));
      await client.invalidateQueries({ queryKey: budgetKeys.all(tenant) });
    },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !change.isPending && onClose()}>
      <DialogContent
        title={activate ? `Activate ${budget.name}?` : `Retire ${budget.name}?`}
        description={
          activate
            ? "It can’t go back to a draft. Its amounts can still change."
            : "It can still be read, but never changed again."
        }
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={change.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant={activate ? "primary" : "destructive-confirm"}
              pending={change.isPending}
              onClick={() => change.mutate()}
            >
              {activate ? "Activate" : "Retire"}
            </Button>
          </>
        }
      >
        {change.error ? <InlineError message={budgetRefusal(change.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function Editor({
  budget,
  years,
  bookId,
  onReload,
}: {
  /** `null` for a new one. */
  budget: Budget | null;
  years: readonly FiscalYear[];
  bookId: string | null;
  onReload: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const base = useBaseCurrency();
  const may = useMay()("period:close");
  const opener = useOpener();
  const latest = budget === null || budget.revision === budget.latest_revision;
  const editable = may && latest && budget?.status !== "RETIRED";
  const [name, setName] = useState("");
  const [yearId, setYearId] = useState(
    () => budget?.fiscal_year_id ?? currentYear(years, todayIso())?.id ?? null,
  );
  const [rows, setRows] = useState<GridRow[]>(() => budget?.lines.map(rowOf) ?? []);
  const [changed, setChanged] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [open, setOpen] = useState<"last-year" | "csv" | "ACTIVE" | "RETIRED" | null>(null);
  const year = years.find((candidate) => candidate.id === yearId) ?? null;
  const periods = budget?.periods ?? year?.periods ?? [];
  const change = (next: GridRow[]) => {
    setRows(ordered(next));
    setChanged(true);
  };
  const show = (next: NonNullable<typeof open>) => {
    opener.remember();
    setOpen(next);
  };

  // Held still between renders, or "settled" would never come.
  const lines = useMemo(() => toLines(rows), [rows]);
  const settled = useSettled(lines);
  const totals = useQuery({
    queryKey: [...budgetKeys.all(tenant), "preview", yearId, settled],
    enabled: changed && yearId !== null && settled !== null && settled.length > 0,
    staleTime: stale.reports,
    placeholderData: keepPreviousData,
    queryFn: ({ signal }) =>
      budgets.preview({ fiscal_year_id: yearId!, lines: settled! }, { signal }),
  });

  const attempt = useAttempt("reporting.budget.save");
  const save = useMutation({
    mutationFn: async () => {
      if (!lines) throw new Error("budget_amount_invalid");
      if (budget) {
        const input = {
          budget_id: budget.budget_id,
          expected_revision: budget.latest_revision,
          lines,
        };
        return attempt.hold(input, (key) => budgets.revise(input, key));
      }
      const input = { name: name.trim(), fiscal_year_id: yearId ?? "", lines };
      return attempt.hold(input, (key) => budgets.create(input, key));
    },
    onSuccess: async (saved) => {
      await client.invalidateQueries({ queryKey: budgetKeys.all(tenant) });
      toast.success(budget ? `Saved as revision ${saved.revision}` : "Budget saved");
      if (!budget) replace(budgetHref(saved.budget_id));
    },
  });

  const problems = [
    rows.length === 0 ? "Add at least one account." : null,
    rows.length > MAX_BUDGET_ACCOUNTS
      ? `A budget holds at most ${MAX_BUDGET_ACCOUNTS} accounts. Remove some.`
      : null,
    lines === null ? "Some amounts are not numbers. They are marked in the grid." : null,
  ].filter((problem): problem is string => problem !== null);
  const submit = () => {
    setSubmitted(true);
    // A missing name is said at its own field.
    if (problems.length === 0 && yearId && (budget || name.trim())) save.mutate();
  };

  const currency = budget?.currency ?? base;
  return (
    <>
      {budget ? (
        <div className="flex flex-wrap items-end justify-between gap-4">
          <p className="m-0 flex flex-wrap items-center gap-2 text-sm text-text-2">
            <Badge tone={BUDGET_STATUS[budget.status].tone}>
              {BUDGET_STATUS[budget.status].label}
            </Badge>
            {budget.fiscal_year} ·{" "}
            {describeRange({ start: budget.start_date, end: budget.end_date })}
          </p>
          {may && latest && budget.status !== "RETIRED" ? (
            <Button
              disabled={changed}
              onClick={() => show(budget.status === "DRAFT" ? "ACTIVE" : "RETIRED")}
            >
              {budget.status === "DRAFT" ? "Activate" : "Retire"}
            </Button>
          ) : null}
        </div>
      ) : (
        <div className="grid max-w-reading grid-cols-1 gap-4 sm:grid-cols-2">
          <Field label="Name" required error={submitted && !name.trim() ? "Enter a name." : null}>
            {(control) => (
              <Input
                {...control}
                value={name}
                maxLength={120}
                autoComplete="off"
                onChange={(event) => setName(event.target.value)}
              />
            )}
          </Field>
          <Field label="Year" required>
            {(control) => (
              <Select
                id={control.id}
                value={yearId}
                onValueChange={(next) => {
                  setYearId(next);
                  // Another year can have another number of periods.
                  const count = years.find((y) => y.id === next)?.periods.length ?? 0;
                  if (rows.some((row) => row.amounts.length !== count))
                    change(
                      rows.map((row) => ({
                        ...row,
                        amounts: Array.from({ length: count }, (_, i) => row.amounts[i] ?? ""),
                      })),
                    );
                }}
                options={years.map((y) => ({
                  value: y.id,
                  label: `${y.code} · ${describeRange(y)}`,
                }))}
              />
            )}
          </Field>
        </div>
      )}

      {editable && year ? (
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-full sm:max-w-sm">
            <EntityPicker<AccountItem>
              aria-label="Add an account"
              value={null}
              onChange={(account) => {
                if (!account || rows.some((row) => row.account_id === account.id)) return;
                change([
                  ...rows,
                  {
                    account_id: account.id,
                    account_number: account.number,
                    account_name: account.label,
                    account_type: account.type,
                    amounts: periods.map(() => ""),
                  },
                ]);
              }}
              search={async (query, signal) =>
                (await searchBudgetable(query, bookId, signal)).filter(
                  (account) => !rows.some((row) => row.account_id === account.id),
                )
              }
              placeholder="Add an account"
              searchPlaceholder="Search income and expense accounts"
              emptyText="No accounts to add"
            />
          </div>
          <Button onClick={() => show("last-year")}>Start from last year</Button>
          <Button onClick={() => show("csv")}>Fill from a CSV</Button>
        </div>
      ) : null}

      {rows.length === 0 ? (
        <EmptyState icon="chart" message="No accounts in this budget yet." />
      ) : (
        <Grid
          rows={rows}
          periods={periods}
          totals={changed ? (totals.data ?? null) : budget}
          currency={currency}
          refreshing={totals.isFetching}
          onChange={editable ? change : undefined}
        />
      )}
      {changed && totals.error ? <InlineError message={budgetRefusal(totals.error)} /> : null}

      {editable ? (
        <div className="flex flex-col gap-3">
          {submitted && problems.length > 0 ? <InlineError message={problems.join(" ")} /> : null}
          {save.error ? (
            <InlineError
              message={budgetRefusal(save.error)}
              action={
                isStale(save.error) ? (
                  <Button size="compact" onClick={onReload}>
                    Reload
                  </Button>
                ) : undefined
              }
            />
          ) : null}
          <div>
            <Button
              variant="primary"
              pending={save.isPending}
              disabled={budget !== null && !changed}
              onClick={submit}
            >
              {budget ? "Save changes" : "Save budget"}
            </Button>
          </div>
        </div>
      ) : null}

      {open === "last-year" && year ? (
        <LastYearDialog
          year={year}
          replaces={rows.length > 0}
          onRows={change}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : open === "csv" && year ? (
        <CsvDialog
          year={year}
          replaces={rows.length > 0}
          onRows={change}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : (open === "ACTIVE" || open === "RETIRED") && budget ? (
        <StatusDialog
          budget={budget}
          next={open}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </>
  );
}

export function BudgetEditorPage({ budgetId }: { budgetId: string | null }): React.JSX.Element {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [revision, setRevision] = useState<number | undefined>(undefined);
  /** Counts reloads, so the grid starts again from what the server has. */
  const [round, setRound] = useState(0);
  const periods = useQuery({
    queryKey: workspaceKeys.closePeriods(bookId ?? "none"),
    queryFn: ({ signal }) => listFiscalPeriods(bookId!, { signal }),
    enabled: bookId !== null,
    staleTime: stale.accounts,
  });
  const budget = useQuery({
    queryKey: budgetKeys.one(tenant, budgetId ?? "new", revision),
    queryFn: ({ signal }) => budgets.get(budgetId!, revision, { signal }),
    enabled: budgetId !== null,
    placeholderData: keepPreviousData,
  });
  const title = budgetId === null ? "New budget" : (budget.data?.name ?? "Budget");
  const failed = budget.error ?? book.error ?? periods.error;
  const loading =
    book.isPending ||
    (bookId !== null && periods.isPending) ||
    (budgetId !== null && budget.isPending);
  const years = fiscalYears(periods.data ?? []);
  const data = budget.data ?? null;
  const revisions = data?.revisions ?? [];
  return (
    <div className={PAGE}>
      <PageHeader title={title} />
      {loading ? (
        <div role="status" aria-label="Loading the budget" className="flex flex-col gap-3">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : failed ? (
        <InlineError
          message={
            budget.error ? "Couldn’t load this budget." : "Couldn’t load the accounting periods."
          }
          action={
            <Button
              size="compact"
              onClick={() => {
                if (budget.error) void budget.refetch();
                if (book.error) void book.refetch();
                if (periods.error) void periods.refetch();
              }}
            >
              Try again
            </Button>
          }
        />
      ) : years.length === 0 ? (
        <EmptyState icon="calendar" message="These books have no accounting periods yet." />
      ) : (
        <>
          {data && revisions.length > 1 ? (
            <div className="flex flex-wrap items-end gap-3">
              <Field label="Revision" className="w-full sm:max-w-sm">
                {(control) => (
                  <Select
                    id={control.id}
                    value={String(data.revision)}
                    onValueChange={(next) => setRevision(Number(next))}
                    options={[...revisions]
                      .sort((a, b) => b.revision - a.revision)
                      .map((r) => ({
                        value: String(r.revision),
                        label: `${r.revision}${r.revision === data.latest_revision ? " (latest)" : ""} · ${formatDate(r.created_at, { dateStyle: "medium" }) ?? ""}`,
                      }))}
                  />
                )}
              </Field>
              {data.revision !== data.latest_revision ? (
                <p role="status" className="text-sm text-text-2">
                  An earlier revision. Open the latest to change it.
                </p>
              ) : null}
            </div>
          ) : null}
          <Editor
            key={`${data?.budget_id ?? "new"}:${data?.revision ?? 0}:${data?.latest_revision ?? 0}:${round}`}
            budget={data}
            years={years}
            bookId={bookId}
            onReload={() => {
              setRevision(undefined);
              void budget.refetch().then(() => setRound((n) => n + 1));
            }}
          />
        </>
      )}
    </div>
  );
}
