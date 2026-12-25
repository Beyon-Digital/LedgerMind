//! One month's GSTR-2B against the books: what matches and can be claimed, what
//! is waiting for the supplier and until when, and what does not agree. The
//! statement is the file a person downloads from the GST portal.

import { useMemo, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  GSTR2B_DOCUMENT_TYPE,
  gstReturnsApi,
  isGstReturnPrepared,
  type GstReturnRef,
  type Gstr2bOutcome,
  type Gstr2bRow,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { FileUp, ListChecks } from "@finops/ui/icons";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  Field,
  FilePicker,
  InlineError,
  Input,
  PaginationLoadMore,
  SectionTitle,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useAttempt } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { useOpener } from "../../lib/opener";
import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { isCalendarDate } from "../money-out/billEntry";
import { useMay } from "../payment-runs/parts";
import { PAGE } from "../setup/api";
import { counted, LoadFailed, Loading } from "../setup/parts";
import {
  dayWords,
  gstinWords,
  gstKeys,
  gstMessage,
  HEADS,
  monthWords,
  noTax,
  OUTCOME_WORDS,
  periodWords,
  returnHref,
} from "./api";
import { keepDocument } from "./EvidenceField";
import { CreditPanel, LIST, money, OpenDocument } from "./Panels";

const PAGE_SIZE = 200;
/** What needs a person first; what agrees comes last and folded away. */
const ORDER: readonly Gstr2bOutcome[] = [
  "CREDIT_TIME_LIMIT_PASSED",
  "WAITING_FOR_SUPPLIER",
  "AMOUNT_MISMATCH",
  "IN_BOOKS_NOT_IN_2B",
  "IN_2B_NOT_IN_BOOKS",
  "ITC_NOT_AVAILABLE",
  "MATCHED",
];
const GSTIN = /^\d{2}[A-Z]{5}\d{4}[A-Z][A-Z0-9]Z[A-Z0-9]$/;

const headsWords = (heads: Gstr2bRow["claimed"]): string =>
  HEADS.filter(({ key }) => !/^-?0*(\.0*)?$/.test(heads[key]))
    .map(({ key, label }) => `${label} ${money(heads[key])}`)
    .join(" · ") || "No tax";

type Asking = { row: Gstr2bRow; kind: "reference" | "note" };

/** Names the supplier's own document: its invoice for a bill of ours that has
 * no number, or its credit note for a vendor credit of ours. */
function ReferenceDialog({
  asking,
  save,
  onClose,
  onCloseFocus,
}: {
  asking: Asking;
  save: (value: { ctin: string; number: string; date: string }) => Promise<unknown>;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const note = asking.kind === "note";
  const [ctin, setCtin] = useState(asking.row.gstin ?? "");
  const [number, setNumber] = useState("");
  const [date, setDate] = useState("");
  const [touched, setTouched] = useState(false);
  const saving = useMutation({
    mutationFn: () => save({ ctin: ctin.trim(), number: number.trim(), date }),
    meta: { success: note ? "Credit note linked" : "Supplier’s number saved" },
    onSuccess: onClose,
  });
  const errors = {
    ctin: note && !GSTIN.test(ctin.trim()) ? "Enter the supplier’s 15-character GSTIN." : null,
    number: number.trim() ? null : "Enter the number on the supplier’s document.",
    date: isCalendarDate(date) ? null : "Enter the date on the supplier’s document.",
  };
  const submit = () => {
    setTouched(true);
    if (!Object.values(errors).some(Boolean)) saving.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && !saving.isPending && onClose()}>
      <DialogContent
        title={note ? "Link the supplier’s credit note" : "Supplier’s invoice"}
        description={`${asking.row.supplier}${asking.row.book_number ? ` · ${asking.row.book_number}` : ""}`}
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={saving.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={saving.isPending} onClick={submit}>
              Save
            </Button>
          </>
        }
      >
        {note ? (
          <Field label="Supplier’s GSTIN" required error={touched ? errors.ctin : null}>
            {(control) => (
              <Input
                {...control}
                value={ctin}
                maxLength={15}
                autoComplete="off"
                disabled={saving.isPending}
                onChange={(event) => setCtin(event.target.value.toUpperCase())}
              />
            )}
          </Field>
        ) : null}
        <Field
          label={note ? "Credit note number" : "Invoice number"}
          required
          error={touched ? errors.number : null}
        >
          {(control) => (
            <Input
              {...control}
              value={number}
              maxLength={100}
              autoComplete="off"
              disabled={saving.isPending}
              onChange={(event) => setNumber(event.target.value)}
            />
          )}
        </Field>
        <Field label="Date" required error={touched ? errors.date : null}>
          {(control) => (
            <Input
              {...control}
              type="date"
              value={date}
              disabled={saving.isPending}
              onChange={(event) => setDate(event.target.value)}
            />
          )}
        </Field>
        {saving.isError ? <InlineError message={gstMessage(saving.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function RowItem({
  row,
  excluded,
  actions,
}: {
  row: Gstr2bRow;
  excluded: boolean;
  actions: React.ReactNode;
}): React.JSX.Element {
  const agree =
    row.books && row.statement && HEADS.every(({ key }) => row.books![key] === row.statement![key]);
  return (
    <li className="flex flex-wrap items-start gap-3 border-b border-border py-3">
      <span className="flex min-w-0 grow basis-1/2 flex-col gap-1">
        <span className="flex flex-wrap items-center gap-2">
          <span className="min-w-0 break-words text-base font-medium text-text">
            {row.supplier}
          </span>
          {excluded ? <Badge>Left out</Badge> : null}
        </span>
        <span className="break-words text-sm text-text-2">
          {[
            row.reference
              ? `${row.reference.number}, ${dayWords(row.reference.date)}`
              : "No supplier number",
            row.book_number && row.book_number !== row.reference?.number
              ? `yours ${row.book_number}`
              : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
        <span className="break-words text-sm text-text-2">
          {agree
            ? headsWords(row.books!)
            : [
                row.books ? `Books: ${headsWords(row.books)}` : null,
                row.statement ? `GSTR-2B: ${headsWords(row.statement)}` : null,
              ]
                .filter(Boolean)
                .join(" · ")}
        </span>
        {row.claim_by ? (
          <span
            className={`text-sm ${
              row.outcome === "CREDIT_TIME_LIMIT_PASSED"
                ? "font-medium text-danger"
                : "font-medium text-text"
            }`}
          >
            {row.outcome === "CREDIT_TIME_LIMIT_PASSED"
              ? `Credit had to be claimed by ${dayWords(row.claim_by)}`
              : `Claim by ${dayWords(row.claim_by)}`}
          </span>
        ) : null}
        {row.reason ? <span className="break-words text-sm text-text-2">{row.reason}</span> : null}
      </span>
      <span className="ml-auto flex shrink-0 flex-wrap items-center justify-end gap-2">
        {actions}
      </span>
    </li>
  );
}

export function StatementPage({
  registrationId,
  month,
}: {
  registrationId: string;
  month: string;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const may = useMay();
  const opener = useOpener();
  const book = usePrimaryBook();
  const evidence = useAttempt("evidence.register");
  const importing = useAttempt("tax.gst.gstr2b.import");
  const reviewing = useAttempt("tax.return.review");
  const [asking, setAsking] = useState<Asking | null>(null);
  const read = useInfiniteQuery({
    queryKey: gstKeys.statement(tenant, registrationId, month),
    staleTime: stale.feed,
    initialPageParam: 0,
    queryFn: ({ pageParam, signal }) =>
      gstReturnsApi.gstr2b(
        { registration_id: registrationId, period: month, offset: pageParam, limit: PAGE_SIZE },
        { signal },
      ),
    getNextPageParam: (last, _pages, offset) =>
      offset + PAGE_SIZE < last.row_count ? offset + PAGE_SIZE : undefined,
  });
  const data = read.data?.pages[0] ?? null;
  const rows = useMemo(() => read.data?.pages.flatMap((page) => page.rows) ?? [], [read.data]);

  // What a person decides about a purchase belongs to the period's review.
  const returnRef: GstReturnRef | null = data
    ? {
        registration_id: registrationId,
        form: "GSTR3B",
        period_start: data.period_start,
        period_months: data.period_months,
      }
    : null;
  const summary = useQuery({
    queryKey: returnRef
      ? [...gstKeys.one(tenant, returnRef), "review"]
      : [...gstKeys.all(tenant), "one", "none"],
    enabled: returnRef !== null,
    staleTime: stale.feed,
    queryFn: ({ signal }) => gstReturnsApi.detail({ ...returnRef!, limit: 1 }, { signal }),
  });
  const review = summary.data?.review ?? null;
  const filed = summary.data && isGstReturnPrepared(summary.data) ? !!summary.data.filing : false;
  const decides = may("entity:manage") && review !== null && !filed;
  const refresh = () => client.invalidateQueries({ queryKey: gstKeys.all(tenant) });

  const decide = async (changes: Parameters<typeof gstReturnsApi.review>[0]["changes"]) => {
    const input = {
      registration_id: registrationId,
      period_start: returnRef!.period_start,
      period_months: returnRef!.period_months,
      expected_version: review!.version,
      changes,
    };
    await reviewing.hold(input, (key) => gstReturnsApi.review(input, key));
    await refresh();
  };
  const leave = useMutation({
    mutationFn: ({ id, out }: { id: string; out: boolean }) =>
      decide({ itc_attestation: { excluded: { [id]: out } } }),
    onSettled: () => refresh(),
  });
  const load = useMutation({
    mutationFn: async (file: File) => {
      const kept = await keepDocument(evidence, file, GSTR2B_DOCUMENT_TYPE, book.data ?? null);
      const input = {
        registration_id: registrationId,
        period: month,
        evidence_id: kept.evidence_id,
        expected_version: data?.statement?.version ?? 0,
      };
      return importing.hold(input, (key) => gstReturnsApi.importGstr2b(input, key));
    },
    onSuccess: async (done) => {
      toast.success(
        done.unchanged ? "That statement is already here" : `${counted(done.rows, "row")} read`,
      );
      await refresh();
    },
  });

  const excluded = review?.decisions.itc_attestation?.excluded ?? {};
  const actionsFor = (row: Gstr2bRow): React.ReactNode => {
    const id = row.header_id;
    if (!id) return null;
    const name = row.book_number ?? row.reference?.number ?? row.supplier;
    const busy = leave.isPending && leave.variables.id === id;
    return (
      <>
        {decides && !row.reference && row.kind !== "CREDIT_NOTE" ? (
          <Button
            size="compact"
            aria-label={`Add the supplier’s number for ${name}`}
            onFocus={opener.remember}
            onClick={() => setAsking({ row, kind: "reference" })}
          >
            Add number
          </Button>
        ) : null}
        {decides && row.kind === "CREDIT_NOTE" && !row.statement ? (
          <Button
            size="compact"
            aria-label={`Link the supplier’s credit note to ${name}`}
            onFocus={opener.remember}
            onClick={() => setAsking({ row, kind: "note" })}
          >
            Link credit note
          </Button>
        ) : null}
        {decides &&
        row.kind !== "CREDIT_NOTE" &&
        (row.outcome === "MATCHED" || row.outcome === "WAITING_FOR_SUPPLIER") ? (
          <Button
            variant="ghost"
            size="compact"
            pending={busy}
            disabled={leave.isPending}
            aria-label={excluded[id] ? `Include ${name} in the claim` : `Leave ${name} out`}
            onClick={() => leave.mutate({ id, out: !excluded[id] })}
          >
            {excluded[id] ? "Include" : "Leave out"}
          </Button>
        ) : null}
        <OpenDocument headerId={id} name={name} />
      </>
    );
  };

  const importer = may("entity:manage") ? (
    <FilePicker
      label={load.isPending ? "Reading…" : data?.statement ? "Import a newer file" : "Import file"}
      icon={FileUp}
      variant={data?.statement ? "secondary" : "primary"}
      accept=".json,application/json"
      disabled={load.isPending || !data}
      onFiles={(files) => files[0] && load.mutate(files[0])}
    />
  ) : null;

  return (
    <div className={PAGE}>
      <PageHeader
        title={`GSTR-2B · ${monthWords(month)}`}
        actions={
          returnRef ? (
            <HeaderAction
              icon={ListChecks}
              label={`Open GSTR-3B for ${periodWords(returnRef)}`}
              href={returnHref(returnRef)}
            />
          ) : undefined
        }
      />
      {read.isPending ? (
        <Loading label="Loading the statement" />
      ) : read.isError && !data ? (
        <LoadFailed
          message={`We couldn’t load this statement. ${gstMessage(read.error)}`}
          onRetry={() => void read.refetch()}
        />
      ) : null}
      {data ? (
        <>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex min-w-0 flex-col gap-1 text-sm text-text-2">
              <p>{gstinWords(data.gstin)}</p>
              {data.statement ? (
                <p>
                  {counted(data.statement.rows, "row")}, imported{" "}
                  {dayWords(data.statement.imported_at)}
                </p>
              ) : (
                <p>Download the GSTR-2B JSON from the GST portal, then import it here.</p>
              )}
            </div>
            {importer}
          </div>
          {load.isError ? <InlineError message={gstMessage(load.error)} /> : null}
          {data.statement && data.statement.unsupported_tables.length > 0 ? (
            <p className="text-sm text-text">
              Not read here: {data.statement.unsupported_tables.join(", ")}. Check these on the
              portal.
            </p>
          ) : null}
          {filed ? (
            <p className="text-sm text-text">
              The return for this period is filed. What arrives now is claimed in the next one.
            </p>
          ) : null}
          {leave.isError ? <InlineError message={gstMessage(leave.error)} /> : null}
          {summary.isError ? (
            <InlineError
              message={`Decisions can’t be changed right now. ${gstMessage(summary.error)}`}
              action={
                <Button size="compact" onClick={() => void summary.refetch()}>
                  Try again
                </Button>
              }
            />
          ) : null}
          {data.row_count === 0 ? (
            <EmptyState icon="documents" message="No purchases to compare." />
          ) : (
            <div className="flex flex-col gap-8">
              {ORDER.map((outcome) => {
                const count = data.counts[outcome] ?? 0;
                const own = rows.filter((row) => row.outcome === outcome);
                if (count === 0) return null;
                const list = (
                  <ul aria-label={OUTCOME_WORDS[outcome]} className={LIST}>
                    {own.map((row, index) => (
                      <RowItem
                        key={`${row.header_id ?? ""}:${row.gstin ?? ""}:${row.reference?.number ?? index}`}
                        row={row}
                        excluded={!!row.header_id && excluded[row.header_id] === true}
                        actions={actionsFor(row)}
                      />
                    ))}
                  </ul>
                );
                const title = `${OUTCOME_WORDS[outcome]} · ${count}`;
                return outcome === "MATCHED" ? (
                  <Disclosure key={outcome} summary={title}>
                    {list}
                  </Disclosure>
                ) : (
                  <section key={outcome} className="flex flex-col gap-3">
                    <SectionTitle icon={outcome === "WAITING_FOR_SUPPLIER" ? "clock" : "warning"}>
                      {title}
                    </SectionTitle>
                    {list}
                  </section>
                );
              })}
              <PaginationLoadMore
                hasMore={read.hasNextPage}
                pending={read.isFetchingNextPage}
                onLoadMore={() => void read.fetchNextPage()}
                label="Show more"
              />
              {data.credit && !noTax(data.credit.other) ? (
                <CreditPanel credit={data.credit} />
              ) : null}
            </div>
          )}
        </>
      ) : null}
      {asking ? (
        <ReferenceDialog
          asking={asking}
          onClose={() => setAsking(null)}
          onCloseFocus={opener.restore}
          save={({ ctin, number, date }) =>
            decide(
              asking.kind === "note"
                ? { note_links: { [asking.row.header_id!]: { ctin, number, date } } }
                : { supplier_refs: { [asking.row.header_id!]: { number, date } } },
            )
          }
        />
      ) : null}
    </div>
  );
}
