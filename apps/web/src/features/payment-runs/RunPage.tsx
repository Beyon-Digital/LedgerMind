//! One payment run: what is in it, making its file, and what became of each
//! payment. Exporting releases every payment in the run, so it asks first and
//! only a person who can release payments is offered it. The app sends no money:
//! the file is uploaded at the bank, and a payment is paid when a statement line
//! shows it.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  exportProblems,
  paymentRuns,
  type PaymentRun,
  type PaymentRunLine,
} from "@finops/api-client";
import { Ban, Download, FileCheck } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  SectionTitle,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction, HeaderOverflow } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { useAttempt } from "../../lib/attempt";
import { useOpener } from "../../lib/opener";
import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { saveFile } from "../../lib/save-file";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { Facts } from "../money-in/shared";
import { LoadFailed, Loading } from "../setup/parts";
import { AccountDetailsDialog } from "./AccountDetailsDialog";
import { PayeeWords, runKeys, useMay, VendorTotals } from "./parts";
import {
  FORMAT_WORDS,
  LINE_WORDS,
  money,
  payDate,
  payments,
  reasonWords,
  runRefusal,
  runWords,
  vendorCount,
} from "./words";

type Asking =
  | { kind: "export" }
  | { kind: "cancel" }
  | { kind: "returned"; line: PaymentRunLine }
  | { kind: "details" };

/** One question about the run, and the command its yes sends. */
function Ask({
  title,
  description,
  confirm,
  danger = false,
  run,
  onClose,
  onCloseFocus,
  children,
}: {
  title: string;
  description?: string;
  confirm: string;
  danger?: boolean;
  /** Resolves when it is done; a refusal is shown here. */
  run: () => Promise<unknown>;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
  children?: React.ReactNode;
}): React.JSX.Element {
  const act = useMutation({ mutationFn: run, onSuccess: onClose });
  return (
    <Dialog open onOpenChange={(open) => !open && !act.isPending && onClose()}>
      <DialogContent
        title={title}
        description={description}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={act.isPending}>{danger ? "Keep it" : "Cancel"}</Button>
            </DialogClose>
            <Button
              variant={danger ? "destructive-confirm" : "primary"}
              pending={act.isPending}
              onClick={() => act.mutate()}
            >
              {confirm}
            </Button>
          </>
        }
      >
        {children}
        {act.isError ? <InlineError message={runRefusal(act.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function ReturnedDialog({
  line,
  currency,
  onDone,
  onClose,
  onCloseFocus,
}: {
  line: PaymentRunLine;
  currency: string;
  onDone: (run: PaymentRun) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttempt("payments.run.mark_returned");
  const mark = useMutation({
    mutationFn: () => {
      const input = { line_id: line.line_id, reason: reason.trim() };
      return attempt.hold(input, (key) => paymentRuns.markReturned(input, key));
    },
    onSuccess: (run) => {
      onDone(run);
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !mark.isPending && onClose()}>
      <DialogContent
        title="Did the bank return this payment?"
        description={`${line.party_name} · ${money(line.amount, currency)}. Its bills can then be paid again.`}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={mark.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={mark.isPending}
              onClick={() => {
                setSubmitted(true);
                if (reason.trim()) mark.mutate();
              }}
            >
              Mark returned
            </Button>
          </>
        }
      >
        <Field
          label="Reason"
          required
          error={submitted && !reason.trim() ? "Say what the bank told you." : null}
        >
          {(control) => (
            <Input
              {...control}
              value={reason}
              maxLength={255}
              autoComplete="off"
              onChange={(event) => setReason(event.target.value)}
            />
          )}
        </Field>
        {mark.isError ? <InlineError message={runRefusal(mark.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function RunView({ run }: { run: PaymentRun }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const may = useMay();
  const { compact } = useViewport();
  const opener = useOpener();
  const [asking, setAsking] = useState<Asking | null>(null);
  /** Why the last export refused a payment, by line. */
  const [refused, setRefused] = useState<ReadonlyMap<string, string>>(new Map());
  const exports = useAttempt("payments.run.export");
  const cancels = useAttempt("payments.run.cancel");
  const removes = useAttempt("payments.run.remove_line");
  const downloads = useAttempt("payments.run.download");

  const ask = (next: Asking) => {
    opener.remember();
    setAsking(next);
  };
  const close = () => setAsking(null);
  const show = (next: PaymentRun) => {
    client.setQueryData(runKeys.run(tenant, run.run_id), next);
    void client.invalidateQueries({ queryKey: runKeys.candidates(tenant) });
    void client.invalidateQueries({ queryKey: runKeys.list(tenant) });
  };

  const draft = run.status === "DRAFT";
  const filed = run.status === "EXPORTED" || run.status === "CLOSED";
  const mayRelease = may("payment:release");
  const live = run.lines.filter((line) => line.state !== "REMOVED");
  const otherNames = live.filter((line) => line.payee_name !== null && line.payee_name_differs);
  const total = money(run.control_total, run.currency);

  const download = useMutation({
    mutationFn: async () => {
      const file = await downloads.hold(run.run_id, (key) => paymentRuns.download(run.run_id, key));
      saveFile(file.file_name, file.blob);
    },
  });
  const takeOut = useMutation({
    mutationFn: async (lines: readonly string[]) => {
      let current = run;
      for (const line_id of lines) {
        const input = { run_id: run.run_id, line_id, expected_version: current.row_version };
        current = await removes.hold(input, (key) => paymentRuns.removeLine(input, key));
        show(current);
      }
    },
    onSuccess: () => setRefused(new Map()),
    onError: () => void client.invalidateQueries({ queryKey: runKeys.run(tenant, run.run_id) }),
  });

  const primary =
    draft && mayRelease && run.bank_details_stored && run.line_count > 0
      ? { icon: FileCheck, label: "Export file", onClick: () => ask({ kind: "export" }) }
      : filed && mayRelease
        ? { icon: Download, label: "Download file", onClick: () => download.mutate() }
        : null;
  const more =
    draft && may("payment:prepare")
      ? [
          {
            icon: Ban,
            label: "Cancel run",
            danger: true,
            onClick: () => ask({ kind: "cancel" }),
          },
        ]
      : [];

  return (
    <>
      <PageHeader
        title="Payment run"
        actions={
          <>
            {more.length > 0 ? <HeaderOverflow actions={more} /> : null}
            {primary && !compact ? (
              <HeaderAction {...primary} primary disabled={download.isPending} />
            ) : null}
          </>
        }
      />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Badge tone={run.status === "CLOSED" ? "success" : "neutral"}>{runWords(run)}</Badge>
        {primary && compact ? (
          <Button variant="primary" pending={download.isPending} onClick={primary.onClick}>
            {primary.label}
          </Button>
        ) : null}
      </div>
      <Facts
        items={[
          ["Pay date", payDate(run.pay_date)],
          ["From", run.bank_account_name],
          [
            "Total",
            <span key="total" className="text-lg font-semibold tabular-nums">
              {total}
            </span>,
          ],
          ["Payments", String(run.line_count)],
          ["File", run.file_name ?? FORMAT_WORDS[run.format]],
          run.exported_at !== null && ["Exported", payDate(run.exported_at)],
        ]}
      />
      {download.isError ? <InlineError message={runRefusal(download.error)} /> : null}
      {run.status === "EXPORTED" ? (
        <p className="m-0 text-sm text-text-2">
          Upload the file at your bank. A payment counts as made when your{" "}
          <Link href="/app/money/bank/review" className="font-medium text-text underline">
            bank statement
          </Link>{" "}
          shows it.
        </p>
      ) : null}
      {draft && !run.bank_details_stored ? (
        <InlineError
          message="Add your own account number before exporting. The bank file names it."
          action={
            <Button size="compact" onClick={() => ask({ kind: "details" })}>
              Add account details
            </Button>
          }
        />
      ) : null}
      {draft && run.bank_details_stored && !mayRelease ? (
        <p className="m-0 text-sm text-text-2">
          Someone who can release payments exports the file.
        </p>
      ) : null}
      {refused.size > 0 ? (
        <InlineError
          message={`${payments(refused.size)} can’t go. Nothing was exported.`}
          action={
            <Button
              size="compact"
              pending={takeOut.isPending}
              onClick={() => takeOut.mutate([...refused.keys()])}
            >
              {refused.size === 1 ? "Take it out" : "Take these out"}
            </Button>
          }
        />
      ) : null}
      {takeOut.isError ? <InlineError message={runRefusal(takeOut.error)} /> : null}

      <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-2">
        <section aria-labelledby="run-lines" className="flex min-w-0 flex-col gap-2">
          <SectionTitle icon="payments" id="run-lines">
            Payments
          </SectionTitle>
          <ul
            aria-labelledby="run-lines"
            className="m-0 flex list-none flex-col border-t border-border p-0"
          >
            {live.map((line) => {
              const problem = refused.get(line.line_id);
              const act =
                draft && may("payment:prepare")
                  ? { label: "Take out", go: () => takeOut.mutate([line.line_id]) }
                  : line.state === "IN_FILE" && may("payment:record")
                    ? { label: "Mark returned", go: () => ask({ kind: "returned", line }) }
                    : null;
              return (
                <li
                  key={line.line_id}
                  className="flex items-start justify-between gap-3 border-b border-border py-3"
                >
                  <span className="flex min-w-0 flex-1 flex-col gap-1">
                    <span className="break-words text-base font-medium text-text">
                      {line.party_name}
                    </span>
                    <span className="break-words text-sm text-text-2">
                      {[line.bills, line.payment_reference].filter(Boolean).join(" · ")}
                    </span>
                    <PayeeWords payee={line} />
                    {problem ? (
                      <span className="text-sm text-danger">{reasonWords(problem)}</span>
                    ) : null}
                    {draft ? null : (
                      <span className="text-sm text-text-2">
                        {[LINE_WORDS[line.state], line.return_reason].filter(Boolean).join(": ")}
                      </span>
                    )}
                  </span>
                  <span className="flex shrink-0 flex-col items-end gap-1">
                    <span className="text-base font-medium tabular-nums text-text">
                      {money(line.amount, run.currency)}
                    </span>
                    {act ? (
                      <Button
                        variant="ghost"
                        size="compact"
                        aria-label={`${act.label}: ${line.party_name} ${money(line.amount, run.currency)}`}
                        disabled={takeOut.isPending}
                        onClick={act.go}
                      >
                        {act.label}
                      </Button>
                    ) : null}
                  </span>
                </li>
              );
            })}
          </ul>
        </section>
        <VendorTotals vendors={run.vendors} currency={run.currency} />
      </div>

      {asking?.kind === "export" ? (
        <Ask
          title={`Export ${payments(run.line_count)}?`}
          description={`${total} to ${vendorCount(run.vendors.length)} on ${payDate(run.pay_date)}, from ${run.bank_account_name}.`}
          confirm="Export file"
          onClose={close}
          onCloseFocus={opener.restore}
          run={async () => {
            const input = { run_id: run.run_id, expected_version: run.row_version };
            try {
              show(await exports.hold(input, (key) => paymentRuns.export(input, key)));
              setRefused(new Map());
              toast.success("File ready to download");
            } catch (error) {
              const lines = exportProblems(error);
              if (lines.length === 0) {
                void client.invalidateQueries({ queryKey: runKeys.run(tenant, run.run_id) });
                throw error;
              }
              // The page marks each payment, so the question can close.
              setRefused(new Map(lines.map((line) => [line.line_id, line.reason])));
            }
          }}
        >
          <ul className="m-0 flex list-disc flex-col gap-2 pl-5 text-sm text-text">
            {otherNames.map((line) => (
              <li key={line.line_id} className="font-medium">
                {`${line.party_name} is paid as “${line.payee_name}”${line.payee_account ? `, ${line.payee_account}` : ""}. Check that this is their account.`}
              </li>
            ))}
            <li>This makes a file for you to upload at your bank. LedgerMind sends no money.</li>
            <li>The file holds full account numbers. Keep it private.</li>
            <li>Its payments can’t be changed or paid another way afterwards.</li>
          </ul>
        </Ask>
      ) : asking?.kind === "cancel" ? (
        <Ask
          title="Cancel this run?"
          description="Its payments stay approved and can go in another run."
          confirm="Cancel run"
          danger
          onClose={close}
          onCloseFocus={opener.restore}
          run={async () => {
            const input = { run_id: run.run_id, expected_version: run.row_version };
            show(await cancels.hold(input, (key) => paymentRuns.cancel(input, key)));
          }}
        />
      ) : asking?.kind === "returned" ? (
        <ReturnedDialog
          line={asking.line}
          currency={run.currency}
          onDone={show}
          onClose={close}
          onCloseFocus={opener.restore}
        />
      ) : asking?.kind === "details" ? (
        <AccountDetailsDialog
          account={{ bank_account_id: run.bank_account_id, name: run.bank_account_name }}
          onClose={close}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </>
  );
}

export function RunPage({ runId }: { runId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const run = useQuery({
    queryKey: runKeys.run(tenant, runId),
    staleTime: stale.feed,
    queryFn: ({ signal }) => paymentRuns.get(runId, { signal }),
  });
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      {run.data ? (
        <RunView run={run.data} />
      ) : (
        <>
          <PageHeader title="Payment run" />
          {run.isError ? (
            <LoadFailed
              message={`We couldn’t load this run. ${queryError(run.error)}`}
              onRetry={() => void run.refetch()}
            />
          ) : (
            <Loading label="Loading the run" />
          )}
        </>
      )}
    </div>
  );
}
