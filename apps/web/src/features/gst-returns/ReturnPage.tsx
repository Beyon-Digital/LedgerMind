//! One return: what it says, what stands in its way, and the next step. The app
//! prepares the file; a person uploads it, files it and pays on the GST portal,
//! then records each here. One primary action at a time, chosen by where the
//! return stands (`india-gst-returns` 13.2a).

import { useMemo, useState } from "react";
import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import {
  gstNotReadyWords,
  gstReturnsApi,
  isGstReturnPrepared,
  type GstExportFormat,
  type GstPreparedReturn,
  type GstReturnDetail,
  type GstReturnExport,
  type GstReturnRef,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  ClipboardCheck,
  Download,
  FileCheck,
  FileUp,
  Landmark,
  RefreshCw,
  Undo2,
} from "@finops/ui/icons";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  InlineError,
  PaginationLoadMore,
  SectionTitle,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction, HeaderOverflow, type HeaderActionProps } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { useAttempt } from "../../lib/attempt";
import { useOpener } from "../../lib/opener";
import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { saveFile } from "../../lib/save-file";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useMay } from "../payment-runs/parts";
import { PAGE } from "../setup/api";
import { LoadFailed, Loading } from "../setup/parts";
import {
  dayWords,
  FORM_WORDS,
  gstinWords,
  gstKeys,
  gstMessage,
  monthsOf,
  monthWords,
  noTax,
  periodWords,
  statementHref,
} from "./api";
import { FilingDialog } from "./FilingDialog";
import {
  CreditPanel,
  DocumentsPanel,
  Exceptions,
  FileRefusals,
  HeadsTable,
  InterstatePanel,
  LiabilityPanel,
  LIST,
  TieOutPanel,
  TotalsTable,
} from "./Panels";
import { PaymentDialog, UndoPaymentDialog } from "./PaymentDialogs";
import { ReviewDialog } from "./ReviewDialog";

const PAGE_SIZE = 200;

/** What a person settles in the review, of the reasons a return is not ready. */
const REVIEW_REASONS = new Set([
  "sales_not_confirmed",
  "purchases_not_confirmed",
  "rounding_not_accepted",
]);
/** The problems a review resolves. The rest are fixed in the documents. */
const REVIEW_CODES = new Set([
  "no_gst_code",
  "zero_rate_nature_unknown",
  "voided_after_filing",
  "gstr2b_missing",
]);

export type NextStep = "PREPARE" | "REVIEW" | "DOWNLOAD" | "PAY" | null;

/** The one thing to do next, in the order of requirement 13.2a. */
export function nextStep(detail: GstReturnDetail): NextStep {
  if (!isGstReturnPrepared(detail)) return "PREPARE";
  if (detail.filing) return detail.form === "GSTR3B" && !detail.settlement ? "PAY" : null;
  if (detail.conditions.stale) return "PREPARE";
  if (detail.ready_to_export) return "DOWNLOAD";
  const review =
    detail.not_ready.some((reason) => REVIEW_REASONS.has(reason)) ||
    detail.exceptions.some(
      (entry) => entry.severity === "BLOCKING" && REVIEW_CODES.has(entry.code),
    );
  return review ? "REVIEW" : null;
}

type Shown = "review" | "filing" | "payment" | "undo" | null;

function RefusedFile({
  answer,
  onClose,
}: {
  answer: GstReturnExport;
  onClose: () => void;
}): React.JSX.Element {
  const reasons = [
    ...gstNotReadyWords(answer.not_ready),
    ...answer.exceptions.map((entry) =>
      [entry.reference, entry.message].filter(Boolean).join(": "),
    ),
    ...answer.file_refusals.map((entry) => `${entry.reference}: ${entry.reason}`),
  ];
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        title="The file can’t be made yet"
        footer={
          <DialogClose asChild>
            <Button variant="primary">Close</Button>
          </DialogClose>
        }
      >
        <ul className="m-0 flex list-disc flex-col gap-2 pl-5 text-sm text-text">
          {reasons.map((reason, index) => (
            <li key={index} className="break-words">
              {reason}
            </li>
          ))}
        </ul>
      </DialogContent>
    </Dialog>
  );
}

/** Where the return stands, in a sentence or two. */
function Standing({ detail }: { detail: GstPreparedReturn }): React.JSX.Element {
  const { version, conditions, filing, settlement } = detail;
  // A phone's header has no room for the period.
  const { compact } = useViewport();
  // With no policy decision on it, a person approved the preparation.
  const automatic = version.preparer_kind === "AUTOMATION";
  return (
    <div className="flex flex-col gap-1 text-sm text-text-2">
      {compact ? <p className="font-medium text-text">{periodWords(detail)}</p> : null}
      <p>{gstinWords(detail.gstin)}</p>
      {filing ? (
        <p className="font-medium text-text">
          Filed on {dayWords(filing.filed_on)} · ARN{" "}
          <span className="break-all font-mono">{filing.arn}</span>
        </p>
      ) : conditions.due_on ? (
        <p className={conditions.due_date_passed ? "font-medium text-danger" : undefined}>
          {conditions.due_date_passed
            ? `Was due ${dayWords(conditions.due_on)}. Interest or a late fee may apply; the portal works them out.`
            : `Due ${dayWords(conditions.due_on)}`}
        </p>
      ) : null}
      {settlement ? (
        <p className="font-medium text-text">Paid on {dayWords(settlement.payment_date)}</p>
      ) : null}
      <p>
        Version {version.version}, prepared {dayWords(version.prepared_at)}
        {detail.nil ? " · nil return" : ""}
      </p>
      {automatic ? (
        <p>
          {version.policy
            ? "Prepared automatically under your policy"
            : "Prepared automatically, after a person approved it"}
        </p>
      ) : null}
    </div>
  );
}

function NotReady({ detail }: { detail: GstPreparedReturn }): React.JSX.Element | null {
  if (detail.filing) return null;
  if (detail.ready_to_export)
    return (
      <p role="status" className="text-sm text-text">
        Ready. Download the file, upload and file it on the GST portal, then record the filing here.
      </p>
    );
  return (
    <section aria-labelledby="gst-before" className="flex flex-col gap-3">
      <SectionTitle icon="tasks" id="gst-before">
        Before you can file
      </SectionTitle>
      <ul aria-labelledby="gst-before" className={LIST}>
        {gstNotReadyWords(detail.not_ready).map((reason) => (
          <li key={reason} className="border-b border-border py-2 text-sm text-text">
            {reason}
          </li>
        ))}
      </ul>
    </section>
  );
}

function StatementLinks({ returnRef }: { returnRef: GstReturnRef }): React.JSX.Element {
  return (
    <section aria-labelledby="gst-2b" className="flex flex-col gap-3">
      <SectionTitle icon="documents" id="gst-2b">
        GSTR-2B
      </SectionTitle>
      <ul aria-labelledby="gst-2b" className="m-0 flex list-none flex-wrap gap-2 p-0">
        {monthsOf(returnRef.period_start, returnRef.period_months).map((month) => (
          <li key={month}>
            <Button asChild>
              <Link href={statementHref(returnRef.registration_id, month)}>
                Purchases against GSTR-2B, {monthWords(month)}
              </Link>
            </Button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Settlement({ detail }: { detail: GstPreparedReturn }): React.JSX.Element | null {
  const settlement = detail.settlement;
  if (!settlement) return null;
  const { amounts } = settlement;
  return (
    <section aria-labelledby="gst-paid" className="flex flex-col gap-3">
      <SectionTitle icon="bank" id="gst-paid">
        Payment recorded
      </SectionTitle>
      <HeadsTable
        label="Payment recorded"
        rows={[
          { label: "Cash paid", heads: amounts.cash_paid, strong: true },
          ...(noTax(amounts.interest) ? [] : [{ label: "Interest", heads: amounts.interest }]),
          ...(noTax(amounts.late_fee) ? [] : [{ label: "Late fee", heads: amounts.late_fee }]),
          ...(noTax(settlement.difference)
            ? []
            : [
                {
                  label: "More or less than worked out",
                  heads: settlement.difference,
                  note: settlement.difference_reason,
                },
              ]),
          { label: "Credit left for the next return", heads: amounts.closing_carry },
        ]}
      />
      {settlement.input_role_fallback ? (
        <p className="text-sm text-text-2">
          The credit came out of the tax payable accounts, because this registration has no accounts
          for input credit.
        </p>
      ) : null}
    </section>
  );
}

export function ReturnPage({ returnRef }: { returnRef: GstReturnRef }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const may = useMay();
  const opener = useOpener();
  const attempt = useAttempt("tax.return.prepare");
  const [shown, setShown] = useState<Shown>(null);
  const [refused, setRefused] = useState<GstReturnExport | null>(null);
  const key = gstKeys.one(tenant, returnRef);
  const read = useInfiniteQuery({
    queryKey: key,
    staleTime: stale.feed,
    initialPageParam: 0,
    queryFn: ({ pageParam, signal }) =>
      gstReturnsApi.detail({ ...returnRef, offset: pageParam, limit: PAGE_SIZE }, { signal }),
    getNextPageParam: (last, _pages, offset) => {
      if (!isGstReturnPrepared(last)) return undefined;
      const { blocking, warnings } = last.exception_counts;
      const next = offset + PAGE_SIZE;
      return next < Math.max(last.document_count, blocking + warnings) ? next : undefined;
    },
  });
  // The pages differ only in the slice of documents and problems they hold.
  const detail = useMemo((): GstReturnDetail | null => {
    const pages = read.data?.pages;
    const first = pages?.[0];
    if (!first || !isGstReturnPrepared(first)) return first ?? null;
    const prepared = pages!.filter(isGstReturnPrepared);
    return {
      ...first,
      documents: prepared.flatMap((page) => page.documents),
      exceptions: prepared.flatMap((page) => page.exceptions),
    };
  }, [read.data]);
  const prepared = detail && isGstReturnPrepared(detail) ? detail : null;

  const prepare = useMutation({
    mutationFn: () => {
      const input = { ...returnRef, expected_version: prepared?.version.version ?? 0 };
      return attempt.hold(input, (idempotency) => gstReturnsApi.prepare(input, idempotency));
    },
    onSuccess: async (done) => {
      toast.success(done.unchanged ? "Nothing has changed since" : "Return prepared");
      await client.invalidateQueries({ queryKey: gstKeys.all(tenant) });
    },
  });
  const download = useMutation({
    mutationFn: (format: GstExportFormat) =>
      gstReturnsApi.exportFiles({
        ...returnRef,
        version: prepared!.version.version,
        format,
      }),
    onSuccess: (answer) => {
      if (!answer.exported) {
        setRefused(answer);
        return;
      }
      for (const file of answer.files)
        saveFile(file.filename, new Blob([file.content], { type: file.media_type }));
      toast.success("Downloaded. Nothing was sent to the portal.");
    },
  });

  const title = `${FORM_WORDS[returnRef.form]} · ${periodWords(returnRef)}`;
  const step = detail ? nextStep(detail) : null;
  const decides = may("entity:manage");
  const show = (what: Shown) => () => {
    opener.remember();
    setShown(what);
  };
  const steps: Record<Exclude<NextStep, null>, HeaderActionProps | null> = {
    PREPARE: may("report:export")
      ? {
          icon: RefreshCw,
          label: prepared ? "Prepare again" : "Prepare",
          disabled: prepare.isPending,
          onClick: () => prepare.mutate(),
        }
      : null,
    REVIEW: decides ? { icon: ClipboardCheck, label: "Review", onClick: show("review") } : null,
    DOWNLOAD: {
      icon: Download,
      label: "Download portal file",
      disabled: download.isPending,
      onClick: () => download.mutate("json"),
    },
    PAY:
      decides && may("journal:post")
        ? { icon: Landmark, label: "Record payment", onClick: show("payment") }
        : null,
  };
  const primary = step ? steps[step] : null;
  const secondary: HeaderActionProps[] = [];
  if (prepared && !prepared.filing) {
    if (step !== "REVIEW" && decides)
      secondary.push({ icon: ClipboardCheck, label: "Review", onClick: show("review") });
    if (prepared.ready_to_export) {
      secondary.push({
        icon: FileUp,
        label: returnRef.form === "GSTR1" ? "Download offline tool files" : "Download worksheet",
        disabled: download.isPending,
        onClick: () => download.mutate(returnRef.form === "GSTR1" ? "csv" : "worksheet"),
      });
      if (decides)
        secondary.push({ icon: FileCheck, label: "Record filing", onClick: show("filing") });
    }
  }
  if (prepared?.settlement && decides && may("journal:post"))
    secondary.push({
      icon: Undo2,
      label: "Undo payment record",
      danger: true,
      onClick: show("undo"),
    });

  const dialog = { onClose: () => setShown(null), onCloseFocus: opener.restore };
  return (
    <div className={PAGE}>
      <PageHeader
        title={title}
        actions={
          <>
            <HeaderOverflow actions={secondary} />
            {primary ? <HeaderAction {...primary} primary /> : null}
          </>
        }
      />
      {read.isPending ? (
        <Loading label="Loading the return" />
      ) : read.isError && !detail ? (
        <LoadFailed
          message={`We couldn’t load this return. ${gstMessage(read.error)}`}
          onRetry={() => void read.refetch()}
        />
      ) : null}
      {prepare.isError ? <InlineError message={gstMessage(prepare.error)} /> : null}
      {download.isError ? <InlineError message={gstMessage(download.error)} /> : null}
      {detail && !prepared ? (
        <>
          <p className="text-sm text-text-2">{gstinWords(detail.gstin)}</p>
          <EmptyState
            icon="tax"
            message="Not prepared yet."
            action={
              steps.PREPARE ? (
                <Button pending={prepare.isPending} onClick={() => prepare.mutate()}>
                  Prepare from the books
                </Button>
              ) : undefined
            }
          />
          {returnRef.form === "GSTR3B" ? <StatementLinks returnRef={returnRef} /> : null}
        </>
      ) : null}
      {prepared ? (
        <div className="flex flex-col gap-8">
          <Standing detail={prepared} />
          {prepared.conditions.stale && !prepared.filing ? (
            <p role="status" className="text-sm font-medium text-text">
              The books or the review changed since this was prepared. The figures below are the
              earlier ones.
            </p>
          ) : null}
          {prepared.credit_claim_by && !prepared.filing ? (
            <p className="text-sm text-text">
              File by {dayWords(prepared.credit_claim_by)} to keep all of the credit it takes.
            </p>
          ) : null}
          <NotReady detail={prepared} />
          <Exceptions detail={prepared} />
          <FileRefusals rows={prepared.file_refusals} />
          <section aria-labelledby="gst-tables" className="flex flex-col gap-3">
            <SectionTitle icon="reports" id="gst-tables">
              {returnRef.form === "GSTR1" ? "Sales by table" : "Supplies by table"}
            </SectionTitle>
            <TotalsTable
              label={returnRef.form === "GSTR1" ? "Sales by table" : "Supplies by table"}
              rows={returnRef.form === "GSTR1" ? prepared.sections : prepared.table_3b}
            />
            <InterstatePanel rows={prepared.interstate} />
          </section>
          {prepared.credit ? <CreditPanel credit={prepared.credit} /> : null}
          {prepared.liability ? <LiabilityPanel liability={prepared.liability} /> : null}
          <Settlement detail={prepared} />
          {returnRef.form === "GSTR3B" ? <StatementLinks returnRef={returnRef} /> : null}
          <TieOutPanel tieOut={prepared.tie_out} />
          <DocumentsPanel
            detail={prepared}
            more={
              <PaginationLoadMore
                hasMore={read.hasNextPage}
                pending={read.isFetchingNextPage}
                onLoadMore={() => void read.fetchNextPage()}
                label="Show more"
              />
            }
          />
        </div>
      ) : null}
      {refused ? <RefusedFile answer={refused} onClose={() => setRefused(null)} /> : null}
      {detail && shown === "review" ? (
        <ReviewDialog
          returnRef={returnRef}
          detail={detail}
          onReload={() => read.refetch()}
          {...dialog}
        />
      ) : null}
      {prepared && shown === "filing" ? (
        <FilingDialog returnRef={returnRef} detail={prepared} {...dialog} />
      ) : null}
      {prepared?.liability && shown === "payment" ? (
        <PaymentDialog returnRef={returnRef} liability={prepared.liability} {...dialog} />
      ) : null}
      {prepared?.settlement && shown === "undo" ? (
        <UndoPaymentDialog returnRef={returnRef} settlement={prepared.settlement} {...dialog} />
      ) : null}
    </div>
  );
}
