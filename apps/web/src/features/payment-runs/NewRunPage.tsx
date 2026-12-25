//! A new payment run from approved payments of one day, bank account and
//! currency: which ones, what each vendor gets, and the kind of file.

import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { paymentRuns, type PaymentRunFormat, type PaymentRunGroup } from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  Button,
  Checkbox,
  EmptyState,
  Field,
  InlineError,
  SectionTitle,
  Select,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { stale } from "../../lib/query";
import { navigate, useSearch } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { LoadFailed, Loading } from "../setup/parts";
import { PayeeWords, runKeys, VendorTotals } from "./parts";
import {
  FORMAT_WORDS,
  formatsFor,
  groupKey,
  MAX_LINES,
  money,
  payDate,
  payments,
  reasonWords,
  runHref,
  runRefusal,
  RUNS,
  totalsOf,
} from "./words";

function Choose({ group }: { group: PaymentRunGroup }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const ready = useMemo(() => group.intents.filter((i) => i.problem === null), [group]);
  const [left, setLeft] = useState<ReadonlySet<string>>(
    () => new Set(ready.slice(MAX_LINES).map((i) => i.intent_id)),
  );
  const formats = formatsFor(group.currency);
  const [format, setFormat] = useState<PaymentRunFormat>(formats[0]!);
  const chosen = ready.filter((i) => !left.has(i.intent_id));
  const { total, vendors } = totalsOf(chosen);
  const attempt = useAttempt("payments.run.create");
  const create = useMutation({
    mutationFn: () => {
      const input = {
        book_id: group.book_id,
        bank_account_id: group.bank_account_id!,
        pay_date: group.pay_date,
        format,
        intent_ids: chosen.map((i) => i.intent_id),
      };
      return attempt.hold(input, (key) => paymentRuns.create(input, key));
    },
    onSuccess: (run) => {
      client.setQueryData(runKeys.run(tenant, run.run_id), run);
      navigate(runHref(run.run_id));
      void client.invalidateQueries({ queryKey: runKeys.all(tenant) });
    },
  });
  const toggle = (id: string, on: boolean) =>
    setLeft((current) => {
      const next = new Set(current);
      if (on) next.delete(id);
      else next.add(id);
      return next;
    });
  const problem =
    group.bank_account_id === null
      ? reasonWords("no_bank_account")
      : chosen.length > MAX_LINES
        ? `A run holds ${MAX_LINES} payments. Leave out ${chosen.length - MAX_LINES}.`
        : null;

  return (
    <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-2">
      <div className="flex min-w-0 flex-col gap-4">
        <SectionTitle icon="payments" id="run-payments">
          {`${payDate(group.pay_date)} · ${group.bank_account_name ?? "No bank account"}`}
        </SectionTitle>
        <ul
          aria-labelledby="run-payments"
          className="m-0 flex list-none flex-col border-t border-border p-0"
        >
          {group.intents.map((intent) => {
            const id = `run-${intent.intent_id}`;
            return (
              <li
                key={intent.intent_id}
                className="flex items-start gap-3 border-b border-border py-2"
              >
                <Checkbox
                  id={id}
                  checked={intent.problem === null && !left.has(intent.intent_id)}
                  disabled={intent.problem !== null}
                  aria-describedby={`${id}-more`}
                  onCheckedChange={(on) => toggle(intent.intent_id, on === true)}
                />
                <span className="flex min-w-0 flex-1 flex-col">
                  <label htmlFor={id} className="break-words text-base font-medium text-text">
                    {intent.party_name}
                  </label>
                  <span id={`${id}-more`} className="flex flex-col gap-1 text-sm text-text-2">
                    {intent.bills ? <span className="break-words">{intent.bills}</span> : null}
                    <PayeeWords payee={intent} />
                    {intent.problem ? (
                      <span className="break-words font-medium text-text">
                        {reasonWords(intent.problem)}
                      </span>
                    ) : null}
                  </span>
                </span>
                <span className="shrink-0 text-base font-medium tabular-nums text-text">
                  {money(intent.amount, intent.currency)}
                </span>
              </li>
            );
          })}
        </ul>
      </div>
      <div className="flex min-w-0 flex-col gap-4">
        {vendors.length > 0 ? <VendorTotals vendors={vendors} currency={group.currency} /> : null}
        {formats.length > 1 ? (
          <Field label="File">
            {(control) => (
              <Select
                {...control}
                value={format}
                onValueChange={(next) => setFormat(next as PaymentRunFormat)}
                options={formats.map((value) => ({ value, label: FORMAT_WORDS[value] }))}
              />
            )}
          </Field>
        ) : null}
        {problem ? <InlineError message={problem} /> : null}
        {create.isError ? <InlineError message={runRefusal(create.error)} /> : null}
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
          <p role="status" className="m-0 flex flex-col">
            <span className="text-lg font-semibold tabular-nums text-text">
              {money(total, group.currency)}
            </span>
            <span className="text-sm text-text-2">{payments(chosen.length)}</span>
          </p>
          <Button
            variant="primary"
            pending={create.isPending}
            disabled={chosen.length === 0 || problem !== null}
            onClick={() => create.mutate()}
          >
            Create run
          </Button>
        </div>
      </div>
    </div>
  );
}

export function NewRunPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const wanted = new URLSearchParams(useSearch()).get("group");
  const candidates = useQuery({
    queryKey: runKeys.candidates(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => paymentRuns.candidates({ signal }),
  });
  const group = candidates.data?.find((candidate) => groupKey(candidate) === wanted);
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader title="New payment run" />
      {candidates.isError ? (
        <LoadFailed
          message={`We couldn’t load the approved payments. ${queryError(candidates.error)}`}
          onRetry={() => void candidates.refetch()}
        />
      ) : candidates.isPending ? (
        <Loading label="Loading approved payments" />
      ) : group ? (
        <Choose key={groupKey(group)} group={group} />
      ) : (
        <EmptyState
          icon="payments"
          message="These payments are already in a run."
          action={<Button onClick={() => navigate(RUNS)}>Payment runs</Button>}
        />
      )}
    </div>
  );
}
