//! Recurring invoices: `/app/sales/recurring` lists them, `/new` makes one and
//! `/:id` shows one with the drafts it made. Each period it makes a draft; a
//! person issues and sends it. New lines apply from a period on, so what was
//! already made stays as it is.
//!
//! Expression: quiet lists and one form. The state is a word; the one accent is
//! the page's own action.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  documentsOutApi,
  financeV2Api,
  formatAmount,
  type JsonRecord,
  type NewRecurringInvoice,
  type RecurringOccurrence,
  type RecurringTemplate,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Ban, Check, Pause, Pencil, Play, Plus, X } from "@finops/ui/icons";
import {
  Badge,
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Input,
  SectionTitle,
  Select,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  buttonVariants,
  toast,
  type PickerItem,
} from "@finops/ui/primitives";

import { HeaderAction, HeaderOverflow } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatDate } from "../../lib/dates";
import { usePrimaryBook } from "../../lib/finance";
import { useOpener } from "../../lib/opener";
import { Link, navigate, replace } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useTaxCodes } from "../banking/CategorizeDialog";
import { today } from "../inventory/movementData";
import { searchCustomers } from "../sales/salesApi";
import { useAttempt } from "../setup/api";
import { LoadFailed, Loading, counted } from "../setup/parts";
import {
  FREQUENCY_OPTIONS,
  LIFECYCLE_WORDS,
  PAGE,
  RECURRING_HREF,
  frequencyWords,
  recurringHref,
  sendingKeys,
  sendingRefusal,
} from "./api";
import {
  NO_TAX,
  blankLine,
  entriesOf,
  lineProblem,
  linesTotal,
  toLines,
  type LineEntry,
} from "./recurringModel";

const TITLE = "Recurring invoices";
const NEW_HREF = `${RECURRING_HREF}/new`;
const PAGES = 40;
const day = (iso: string | null): string => formatDate(iso, { dateStyle: "medium" }) ?? "—";

/** Every recurring invoice of the workspace: there are few. */
async function readTemplates(signal: AbortSignal): Promise<RecurringTemplate[]> {
  const all: RecurringTemplate[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < PAGES; page += 1) {
    const read = await documentsOutApi.recurringTemplates(
      { kind: "INVOICE", limit: 100, cursor },
      { signal },
    );
    all.push(...read.items);
    if (!read.next_cursor) break;
    cursor = read.next_cursor;
  }
  return all;
}

function useTemplates() {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: sendingKeys.recurring(tenant),
    queryFn: ({ signal }) => readTemplates(signal),
  });
}

function State({ template }: { template: RecurringTemplate }): React.JSX.Element {
  return (
    <Badge tone={template.lifecycle === "ACTIVE" ? "success" : "neutral"}>
      {LIFECYCLE_WORDS[template.lifecycle]}
    </Badge>
  );
}

const nextWords = (template: RecurringTemplate): string =>
  template.lifecycle === "ACTIVE" ? day(template.next_period_start) : "—";

export function RecurringPage(): React.JSX.Element {
  const templates = useTemplates();
  const { compact } = useViewport();
  const rows = templates.data ?? [];
  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        actions={
          <HeaderAction
            icon={Plus}
            label="New recurring invoice"
            primary
            onClick={() => navigate(NEW_HREF)}
          />
        }
      />
      {templates.isPending ? (
        <Loading label="Loading recurring invoices" />
      ) : templates.isError ? (
        <LoadFailed
          message="We couldn’t load the recurring invoices."
          onRetry={() => void templates.refetch()}
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon="calendar"
          message="No recurring invoices yet."
          action={
            <Link
              href={NEW_HREF}
              data-slot="button"
              className={buttonVariants({ variant: "secondary" })}
            >
              New recurring invoice
            </Link>
          }
        />
      ) : (
        <Table aria-label={TITLE}>
          <TableHeader>
            <TableRow>
              <TableHead>Customer</TableHead>
              {compact ? null : (
                <>
                  <TableHead>How often</TableHead>
                  <TableHead>Next</TableHead>
                  <TableHead>State</TableHead>
                </>
              )}
              <TableHead numeric>Before tax</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((template) => (
              <TableRow key={template.template_id}>
                <TableCell>
                  <div className="flex flex-col items-start gap-1">
                    <Link href={recurringHref(template.template_id)} className="py-1 font-medium">
                      {template.party_name}
                    </Link>
                    {compact ? (
                      <>
                        <span className="text-xs text-text-2">
                          {[
                            frequencyWords(template.frequency),
                            template.lifecycle === "ACTIVE" ? `Next ${nextWords(template)}` : null,
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </span>
                        <State template={template} />
                      </>
                    ) : null}
                  </div>
                </TableCell>
                {compact ? null : (
                  <>
                    <TableCell>{frequencyWords(template.frequency)}</TableCell>
                    <TableCell>{nextWords(template)}</TableCell>
                    <TableCell>
                      <State template={template} />
                    </TableCell>
                  </>
                )}
                <TableCell numeric>{formatAmount(template.amount, template.currency)}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// lines
// ---------------------------------------------------------------------------

function LineEditor({
  lines,
  onChange,
  shown,
  disabled,
  currency,
}: {
  lines: readonly LineEntry[];
  onChange: (lines: LineEntry[]) => void;
  /** Say what is missing: once the person has tried to save. */
  shown: boolean;
  disabled: boolean;
  currency: string | null;
}): React.JSX.Element {
  const codes = useTaxCodes(true);
  const patch = (key: number, over: Partial<LineEntry>) =>
    onChange(lines.map((line) => (line.key === key ? { ...line, ...over } : line)));
  return (
    <div className="flex flex-col gap-3">
      <ol className="m-0 flex list-none flex-col gap-3 p-0">
        {lines.map((line, index) => {
          const problem = shown ? lineProblem(line) : null;
          const options = [{ value: NO_TAX, label: "No tax" }, ...codes];
          // A code that is no longer offered stays on the line that has it.
          if (!options.some((option) => option.value === line.tax_code)) {
            options.push({ value: line.tax_code, label: line.tax_code });
          }
          return (
            <li
              key={line.key}
              aria-label={`Line ${index + 1}`}
              className="flex flex-col gap-3 rounded-card border border-border p-4"
            >
              <Field label="For">
                {({ id, invalid, ...aria }) => (
                  <Input
                    {...aria}
                    id={id}
                    invalid={invalid}
                    value={line.description}
                    maxLength={512}
                    autoComplete="off"
                    disabled={disabled}
                    onChange={(event) => patch(line.key, { description: event.target.value })}
                  />
                )}
              </Field>
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
                {(
                  [
                    ["quantity", "Quantity"],
                    ["unit_price", "Price"],
                  ] as const
                ).map(([name, label]) => (
                  <Field key={name} label={label}>
                    {({ id, invalid, ...aria }) => (
                      <Input
                        {...aria}
                        id={id}
                        invalid={invalid}
                        inputMode="decimal"
                        autoComplete="off"
                        value={line[name]}
                        disabled={disabled}
                        onChange={(event) => patch(line.key, { [name]: event.target.value })}
                        className="text-right tabular-nums"
                      />
                    )}
                  </Field>
                ))}
                <Field label="Tax" className="col-span-2 sm:col-span-1">
                  {({ id, ...aria }) => (
                    <Select
                      {...aria}
                      id={id}
                      value={line.tax_code}
                      onValueChange={(tax_code) => patch(line.key, { tax_code })}
                      options={options}
                      disabled={disabled}
                    />
                  )}
                </Field>
              </div>
              {problem ? <InlineError message={problem} /> : null}
              {lines.length > 1 ? (
                <div className="flex justify-end">
                  <Button
                    variant="ghost"
                    size="compact"
                    aria-label={`Remove line ${index + 1}`}
                    disabled={disabled}
                    onClick={() => onChange(lines.filter((other) => other !== line))}
                  >
                    <X aria-hidden="true" />
                    Remove
                  </Button>
                </div>
              ) : null}
            </li>
          );
        })}
      </ol>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Button
          variant="secondary"
          disabled={disabled}
          onClick={() => onChange([...lines, blankLine()])}
        >
          <Plus aria-hidden="true" />
          Add line
        </Button>
        <span className="text-sm text-text-2">
          {"Before tax "}
          <span className="font-semibold tabular-nums text-text">
            {formatAmount(linesTotal(lines), currency)}
          </span>
        </span>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// new
// ---------------------------------------------------------------------------

const ENDS = [
  { value: "never", label: "Never" },
  { value: "date", label: "On a date" },
  { value: "count", label: "After a number of invoices" },
];

export function RecurringNewPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const currency = useBaseCurrency();
  const attempt = useAttempt("projects.recurring.create");
  // The record needs a code of its own; nobody has to see or choose it.
  const [code] = useState(() => `RI-${crypto.randomUUID().slice(0, 8).toUpperCase()}`);
  const [customer, setCustomer] = useState<PickerItem | null>(null);
  const [frequency, setFrequency] = useState("MONTHLY");
  const [start, setStart] = useState<string | null>(today());
  const [ends, setEnds] = useState("never");
  const [endDate, setEndDate] = useState<string | null>(null);
  const [count, setCount] = useState("12");
  const [lines, setLines] = useState<LineEntry[]>(() => [blankLine()]);
  const [tried, setTried] = useState(false);
  const countProblem = ends === "count" && !/^[1-9]\d{0,3}$/.test(count.trim());
  const dateProblem = ends === "date" && (!endDate || (start !== null && endDate < start));
  const ready =
    customer !== null &&
    start !== null &&
    !countProblem &&
    !dateProblem &&
    lines.every((line) => lineProblem(line) === null);
  const create = useMutation({
    mutationFn: (input: NewRecurringInvoice) =>
      attempt.hold(input, (key) => documentsOutApi.createRecurringInvoice(input, key)),
    onSuccess: async ({ template_id }) => {
      await client.invalidateQueries({ queryKey: sendingKeys.recurring(tenant) });
      toast.success("Recurring invoice saved");
      replace(recurringHref(template_id));
    },
    // It is made in two steps, so the list may already have it.
    onError: () => client.invalidateQueries({ queryKey: sendingKeys.recurring(tenant) }),
  });
  const save = () => {
    setTried(true);
    if (!ready || !customer || !start || !book.data || !currency || create.isPending) return;
    create.mutate({
      code,
      book_id: book.data,
      party_id: customer.id,
      currency,
      frequency: frequency as NewRecurringInvoice["frequency"],
      start_date: start,
      end_date: ends === "date" ? endDate : null,
      cycles_total: ends === "count" ? Number(count) : null,
      lines: toLines(lines),
    });
  };
  const busy = create.isPending;
  return (
    <div className={PAGE}>
      <PageHeader
        title="New recurring"
        actions={
          <HeaderAction
            icon={Check}
            label="Save"
            primary
            disabled={busy || !book.data || !currency}
            onClick={save}
          />
        }
      />
      {create.isError ? (
        <InlineError
          message={sendingRefusal(
            create.error,
            "It could not be saved. Look in the list before trying again.",
          )}
        />
      ) : null}
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="Customer" error={tried && !customer ? "Choose a customer." : null}>
          {(control) => (
            <EntityPicker<PickerItem>
              {...control}
              value={customer}
              onChange={setCustomer}
              search={(query, signal) => searchCustomers(query, { signal })}
              placeholder="Choose a customer"
              disabled={busy}
            />
          )}
        </Field>
        <Field label="How often">
          {({ id, ...aria }) => (
            <Select
              {...aria}
              id={id}
              value={frequency}
              onValueChange={setFrequency}
              options={FREQUENCY_OPTIONS}
              disabled={busy}
            />
          )}
        </Field>
        <Field label="First one" error={tried && !start ? "Choose a date." : null}>
          {({ id, invalid, ...aria }) => (
            <DatePicker
              {...aria}
              id={id}
              invalid={invalid}
              value={start}
              onValueChange={setStart}
              disabled={busy}
            />
          )}
        </Field>
        <Field label="Ends">
          {({ id, ...aria }) => (
            <Select
              {...aria}
              id={id}
              value={ends}
              onValueChange={setEnds}
              options={ENDS}
              disabled={busy}
            />
          )}
        </Field>
        {ends === "date" ? (
          <Field
            label="Last day"
            error={tried && dateProblem ? "Choose a day after the first one." : null}
          >
            {({ id, invalid, ...aria }) => (
              <DatePicker
                {...aria}
                id={id}
                invalid={invalid}
                min={start ?? undefined}
                value={endDate}
                onValueChange={setEndDate}
                disabled={busy}
              />
            )}
          </Field>
        ) : null}
        {ends === "count" ? (
          <Field
            label="Invoices"
            error={tried && countProblem ? "Enter a whole number above zero." : null}
          >
            {({ id, invalid, ...aria }) => (
              <Input
                {...aria}
                id={id}
                invalid={invalid}
                inputMode="numeric"
                value={count}
                disabled={busy}
                onChange={(event) => setCount(event.target.value)}
              />
            )}
          </Field>
        ) : null}
      </div>
      <section aria-label="Lines" className="flex flex-col gap-3">
        <SectionTitle icon="receipt">Lines</SectionTitle>
        <LineEditor
          lines={lines}
          onChange={setLines}
          shown={tried}
          disabled={busy}
          currency={currency}
        />
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// one
// ---------------------------------------------------------------------------

function occurrenceWords(row: RecurringOccurrence): string {
  if (row.state === "FAILED") return "Not made";
  if (row.state === "SKIPPED") return "Skipped";
  if (row.state === "PENDING") return "Waiting";
  if (row.document_status === "ISSUED") return "Issued";
  if (row.document_status === "VOID") return "Cancelled";
  return "Draft";
}

function Occurrences({ template }: { template: RecurringTemplate }): React.JSX.Element {
  const tenant = useActiveTenant();
  const occurrences = useQuery({
    queryKey: sendingKeys.occurrences(tenant, template.template_id),
    staleTime: 0,
    queryFn: ({ signal }) =>
      documentsOutApi.recurringOccurrences(
        { template_id: template.template_id, limit: 50 },
        { signal },
      ),
  });
  const rows = occurrences.data?.items ?? [];
  return (
    <section aria-label="Invoices made" className="flex flex-col gap-3">
      <SectionTitle icon="receipt">Invoices made</SectionTitle>
      {occurrences.isPending ? (
        <Loading label="Loading invoices made" />
      ) : occurrences.isError ? (
        <LoadFailed
          message="We couldn’t load what it made."
          onRetry={() => void occurrences.refetch()}
        />
      ) : rows.length === 0 ? (
        <EmptyState icon="receipt" message="None yet." />
      ) : (
        <Table aria-label="Invoices made">
          <TableHeader>
            <TableRow>
              <TableHead>Period</TableHead>
              <TableHead>State</TableHead>
              <TableHead numeric>Before tax</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((row) => (
              <TableRow key={row.occurrence_id}>
                <TableCell>
                  {row.header_id ? (
                    <Link
                      href={`/app/money/invoices/${encodeURIComponent(row.header_id)}${row.document_status === "DRAFT" ? "/edit" : ""}`}
                      className="inline-block py-1 font-medium"
                    >
                      {row.document_number ?? day(row.period_start)}
                    </Link>
                  ) : (
                    day(row.period_start)
                  )}
                </TableCell>
                <TableCell>
                  <Badge tone={row.state === "FAILED" ? "danger" : "neutral"}>
                    {occurrenceWords(row)}
                  </Badge>
                </TableCell>
                <TableCell numeric>
                  {formatAmount(row.expected_amount, row.currency ?? template.currency)}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
    </section>
  );
}

function ChangeLines({
  template,
  onDone,
}: {
  template: RecurringTemplate;
  onDone: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("projects.recurring.add_version");
  const [lines, setLines] = useState<LineEntry[]>(() => entriesOf(template.lines));
  const [from, setFrom] = useState<string | null>(template.next_period_start);
  const [tried, setTried] = useState(false);
  const save = useMutation({
    mutationFn: (input: Parameters<typeof documentsOutApi.changeRecurringLines>[0]) =>
      attempt.hold(input, (key) => documentsOutApi.changeRecurringLines(input, key)),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: sendingKeys.recurring(tenant) });
      toast.success("Lines changed");
      onDone();
    },
  });
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        setTried(true);
        if (!from || save.isPending || lines.some((line) => lineProblem(line) !== null)) return;
        save.mutate({
          template_id: template.template_id,
          effective_from: from,
          lines: toLines(lines),
        });
      }}
    >
      <Field label="From" error={tried && !from ? "Choose a date." : null}>
        {({ id, invalid, ...aria }) => (
          <DatePicker
            {...aria}
            id={id}
            invalid={invalid}
            value={from}
            min={template.start_date}
            onValueChange={setFrom}
            disabled={save.isPending}
          />
        )}
      </Field>
      <LineEditor
        lines={lines}
        onChange={setLines}
        shown={tried}
        disabled={save.isPending}
        currency={template.currency}
      />
      {save.isError ? (
        <InlineError
          message={sendingRefusal(save.error, "The lines could not be changed. Try again.")}
        />
      ) : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button type="submit" variant="primary" pending={save.isPending}>
          Save
        </Button>
      </div>
    </form>
  );
}

type Move = "SUSPEND" | "RESUME" | "CANCEL";

const MOVES: Record<Move, { title: string; body: string; action: string; done: string }> = {
  SUSPEND: {
    title: "Pause this?",
    body: "No drafts are made until you resume it.",
    action: "Pause",
    done: "Paused",
  },
  RESUME: {
    title: "Resume this?",
    body: "It makes drafts again.",
    action: "Resume",
    done: "Resumed",
  },
  CANCEL: {
    title: "Cancel this recurring invoice?",
    body: "No more drafts are made. It cannot be started again.",
    action: "Cancel it",
    done: "Cancelled",
  },
};

function Recurring({ template }: { template: RecurringTemplate }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const opener = useOpener();
  const attempt = useAttempt("projects.recurring.move");
  const [asking, setAsking] = useState<Move | null>(null);
  const [changing, setChanging] = useState(false);
  const move = useMutation({
    mutationFn: (what: Move) => {
      const base = {
        template_id: template.template_id,
        expected_version: template.row_version,
      };
      const [operation, payload]: [string, JsonRecord] =
        what === "CANCEL"
          ? ["projects.recurring.cancel", { ...base, effective: "IMMEDIATE", as_of: today() }]
          : ["projects.recurring.transition", { ...base, transition: what }];
      return attempt.run({ operation, payload }, (key) =>
        financeV2Api.commandWithRecovery(operation, payload, key),
      );
    },
    onSuccess: async (_done, what) => {
      setAsking(null);
      toast.success(MOVES[what].done);
      await client.invalidateQueries({ queryKey: sendingKeys.recurring(tenant) });
    },
    onError: () => client.invalidateQueries({ queryKey: sendingKeys.recurring(tenant) }),
  });
  const live = template.lifecycle === "ACTIVE" || template.lifecycle === "SUSPENDED";
  const ask = (what: Move) => () => {
    move.reset();
    opener.remember();
    setAsking(what);
  };
  const change = () => {
    opener.remember();
    setChanging(true);
  };
  const words = asking ? MOVES[asking] : null;
  const ends = template.end_date
    ? `Until ${day(template.end_date)}`
    : template.cycles_total
      ? `${template.generated_count} of ${counted(template.cycles_total, "invoice")}`
      : counted(template.generated_count, "invoice");
  return (
    <div className={PAGE}>
      <PageHeader
        title={template.party_name}
        actions={
          live ? (
            <>
              <HeaderOverflow
                actions={[
                  template.lifecycle === "ACTIVE"
                    ? { icon: Pause, label: "Pause", onClick: ask("SUSPEND") }
                    : { icon: Play, label: "Resume", onClick: ask("RESUME") },
                  { icon: Ban, label: "Cancel it", danger: true, onClick: ask("CANCEL") },
                ]}
              />
              <HeaderAction icon={Pencil} label="Change lines" primary onClick={change} />
            </>
          ) : null
        }
      />
      <div className="flex flex-wrap items-center gap-3">
        <State template={template} />
        <span className="text-sm text-text-2">
          {[
            frequencyWords(template.frequency),
            template.lifecycle === "ACTIVE" ? `Next ${day(template.next_period_start)}` : null,
            ends,
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </div>
      <section aria-label="Lines" className="flex flex-col gap-3">
        <SectionTitle icon="receipt">Lines</SectionTitle>
        {template.lines?.length ? (
          <Table aria-label="Lines">
            <TableHeader>
              <TableRow>
                <TableHead>For</TableHead>
                <TableHead numeric>Quantity</TableHead>
                <TableHead numeric>Price</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {template.lines.map((line, index) => (
                <TableRow key={index}>
                  <TableCell>
                    <span className="block">{line.description}</span>
                    {line.tax_code ? (
                      <span className="block text-xs text-text-2">{line.tax_code}</span>
                    ) : null}
                  </TableCell>
                  <TableCell numeric>{entriesOf([line])[0]!.quantity}</TableCell>
                  <TableCell numeric>{formatAmount(line.unit_price, template.currency)}</TableCell>
                </TableRow>
              ))}
              <TableRow className="font-semibold">
                <TableCell>Before tax</TableCell>
                <TableCell />
                <TableCell numeric>{formatAmount(template.amount, template.currency)}</TableCell>
              </TableRow>
            </TableBody>
          </Table>
        ) : (
          <EmptyState
            icon="receipt"
            message="It has no lines yet, so it makes nothing."
            action={live ? <Button onClick={change}>Add lines</Button> : undefined}
          />
        )}
      </section>
      <Occurrences template={template} />
      <Dialog open={changing} onOpenChange={setChanging}>
        <DialogContent title="Change lines" size="lg" onCloseAutoFocus={opener.restore}>
          <ChangeLines template={template} onDone={() => setChanging(false)} />
        </DialogContent>
      </Dialog>
      <Dialog
        open={asking !== null}
        onOpenChange={(open) => {
          if (!open && !move.isPending) setAsking(null);
        }}
      >
        <DialogContent
          title={words?.title ?? ""}
          description={words?.body}
          size="sm"
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={move.isPending}>
                  Not now
                </Button>
              </DialogClose>
              <Button
                variant={asking === "CANCEL" ? "destructive-confirm" : "primary"}
                pending={move.isPending}
                onClick={() => asking && move.mutate(asking)}
              >
                {words?.action}
              </Button>
            </>
          }
        >
          {move.isError ? (
            <InlineError
              message={sendingRefusal(move.error, "That could not be changed. Try again.")}
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function RecurringDetailPage({ id }: { id: string }): React.JSX.Element {
  const templates = useTemplates();
  const template = templates.data?.find((known) => known.template_id === id);
  if (template) return <Recurring template={template} />;
  return (
    <div className={PAGE}>
      <PageHeader title="Recurring invoice" />
      {templates.isPending ? (
        <Loading label="Loading the recurring invoice" />
      ) : templates.isError ? (
        <LoadFailed
          message="We couldn’t load this recurring invoice."
          onRetry={() => void templates.refetch()}
        />
      ) : (
        <EmptyState icon="calendar" message="We couldn’t find that recurring invoice." />
      )}
    </div>
  );
}
