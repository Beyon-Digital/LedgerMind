//! Payments sent to the bank in a file that no statement line has confirmed yet,
//! oldest first. The bank's own line is what shows a payment was made, so one is
//! recorded only by picking that line and saying yes.

import { useMemo, useState } from "react";
import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { paymentRuns, type WaitingBankLine, type WaitingPayment } from "@finops/api-client";
import { Check } from "@finops/ui/icons";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  InlineError,
  PaginationLoadMore,
  RadioGroup,
  RadioOption,
  SectionTitle,
} from "@finops/ui/primitives";

import { wasRefused } from "../../lib/attempt";
import { useOpener } from "../../lib/opener";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { refusalWords } from "../banking/entryWords";
import { send } from "../banking/send";
import { LoadFailed } from "../setup/parts";
import { runKeys, useMay } from "./parts";
import { money, payDate, runHref } from "./words";

const lineWords = (line: WaitingBankLine): string =>
  line.payee ?? line.description ?? line.reference ?? "Bank line";

function ConfirmDialog({
  payment,
  lines,
  onClose,
  onCloseFocus,
}: {
  payment: WaitingPayment;
  lines: readonly WaitingBankLine[];
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [lineId, setLineId] = useState(lines[0]!.bank_line_id);
  const [attempt, setAttempt] = useState(() => globalThis.crypto.randomUUID());
  const confirm = useMutation({
    mutationFn: () =>
      send(
        "banking.line.categorize",
        {
          bank_line_id: lineId,
          book_id: payment.book_id,
          payment_run_line_id: payment.payment_run_line_id,
        },
        payment.book_id,
        attempt,
      ),
    meta: { success: "Payment recorded" },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) });
      void client.invalidateQueries({
        queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
      });
      void invalidateLedgerWrites(client, tenant);
      onClose();
    },
    onError: (error) => {
      if (wasRefused(error)) setAttempt(globalThis.crypto.randomUUID());
    },
    onSettled: () => client.invalidateQueries({ queryKey: runKeys.all(tenant) }),
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !confirm.isPending && onClose()}>
      <DialogContent
        title={`Record the payment to ${payment.party_name}?`}
        description={`${money(payment.amount, payment.currency)} · ${[payment.bills, payment.bank_account_name].filter(Boolean).join(" · ")}`}
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={confirm.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={confirm.isPending} onClick={() => confirm.mutate()}>
              Record payment
            </Button>
          </>
        }
      >
        <RadioGroup
          aria-label="Statement line"
          value={lineId}
          onValueChange={setLineId}
          disabled={confirm.isPending}
        >
          {lines.map((line) => (
            <RadioOption
              key={line.bank_line_id}
              value={line.bank_line_id}
              title={lineWords(line)}
              description={`${payDate(line.booking_date)} · ${line.by_reference ? "Same reference" : "Same amount"}`}
            />
          ))}
        </RadioGroup>
        {confirm.isError ? <InlineError message={refusalWords(queryError(confirm.error))} /> : null}
      </DialogContent>
    </Dialog>
  );
}

export function WaitingPayments(): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const may = useMay();
  const opener = useOpener();
  const [picked, setPicked] = useState<WaitingPayment | null>(null);
  const waiting = useInfiniteQuery({
    queryKey: runKeys.waiting(tenant),
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      paymentRuns.waiting({ cursor: pageParam, limit: 25 }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = useMemo(
    () => waiting.data?.pages.flatMap((page) => page.items) ?? [],
    [waiting.data],
  );
  if (waiting.isError && rows.length === 0)
    return (
      <LoadFailed
        message={`We couldn’t load the payments waiting for the bank. ${queryError(waiting.error)}`}
        onRetry={() => void waiting.refetch()}
      />
    );
  if (rows.length === 0) return null;
  return (
    <section aria-labelledby="runs-waiting" className="flex flex-col gap-2">
      <SectionTitle icon="clock" id="runs-waiting">
        Sent, not recorded yet
      </SectionTitle>
      <ul
        aria-labelledby="runs-waiting"
        className="m-0 flex list-none flex-col border-t border-border p-0"
      >
        {rows.map((payment) => {
          const found = payment.bank_lines ?? [];
          return (
            <li
              key={payment.payment_run_line_id}
              className="flex flex-wrap items-center gap-3 border-b border-border py-3"
            >
              <span className="flex min-w-0 grow basis-1/2 flex-col gap-1">
                <Link
                  href={runHref(payment.run_id)}
                  className="flex w-fit break-words text-base font-medium text-text no-underline hover:underline"
                >
                  {payment.party_name}
                </Link>
                <span className="break-words text-sm text-text-2">
                  {[payDate(payment.pay_date), payment.bank_account_name, payment.bills]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
                {/* Nothing is said about lines the person may not see. */}
                {payment.bank_lines ? (
                  <span className="text-xs text-text-2">
                    {found.length === 0
                      ? "Not on a statement yet"
                      : found[0]!.by_reference
                        ? "On your statement, with the same reference"
                        : "A line on your statement has the same amount"}
                  </span>
                ) : null}
              </span>
              <span className="ml-auto flex shrink-0 items-center gap-3">
                <span className="text-base font-medium tabular-nums">
                  {money(payment.amount, payment.currency)}
                </span>
                {found.length > 0 && may("payment:record") ? (
                  <Button
                    size="compact"
                    aria-label={`Record the payment to ${payment.party_name}`}
                    onFocus={opener.remember}
                    onClick={() => setPicked(payment)}
                  >
                    <Check aria-hidden="true" />
                    Record
                  </Button>
                ) : null}
              </span>
            </li>
          );
        })}
      </ul>
      {waiting.isError ? (
        <InlineError
          message={`Couldn’t load more. ${queryError(waiting.error)}`}
          action={
            <Button size="compact" onClick={() => void waiting.fetchNextPage()}>
              Try again
            </Button>
          }
        />
      ) : (
        <PaginationLoadMore
          hasMore={waiting.hasNextPage}
          pending={waiting.isFetchingNextPage}
          onLoadMore={() => void waiting.fetchNextPage()}
          label="Show more"
        />
      )}
      {picked ? (
        <ConfirmDialog
          payment={picked}
          lines={picked.bank_lines ?? []}
          onClose={() => setPicked(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </section>
  );
}
