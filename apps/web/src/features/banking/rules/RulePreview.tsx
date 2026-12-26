//! The lines waiting for review that the rule on screen would match, as it is
//! typed. The server walks the waiting lines a hundred at a time, so what has
//! not been looked at yet is said and one tap away.

import { useEffect, useState } from "react";
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import { Button, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { stale } from "../../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../../lib/ui-hooks";
import { inWords } from "../../common/list";
import { whyWords } from "../../india/PurchaseCredit";
import { refusalWords } from "../entryWords";
import { previewRule, ruleKeys } from "./api";

const PAUSE_MS = 300;
const PROBLEM = "Lines filed by this rule would be refused. Check the vendor and the tax code.";

/** `value`, once it has stopped changing. */
function useSettled<T>(value: T): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), PAUSE_MS);
    return () => clearTimeout(timer);
  }, [value]);
  return settled;
}

const lines = (count: number) => `${count} ${count === 1 ? "line" : "lines"}`;

export function RulePreview({
  candidate,
  ruleId,
}: {
  /** The unsaved rule as JSON; null while it says too little to match. */
  candidate: string | null;
  ruleId: string | null;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const settled = useSettled(candidate);
  const preview = useInfiniteQuery({
    queryKey: ruleKeys.preview(tenant, ruleId, settled ?? ""),
    staleTime: stale.feed,
    enabled: settled !== null,
    placeholderData: keepPreviousData,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      previewRule({ candidate: settled!, ruleId, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const pages = preview.data?.pages ?? [];
  const matched = pages.flatMap((page) => page.items);
  const looked = pages.reduce((sum, page) => sum + page.scanned, 0);
  const waiting = candidate !== settled || preview.isPlaceholderData;
  const more = preview.hasNextPage;
  const credit = pages[0]?.input_credit ?? null;

  return (
    <section
      aria-label="Lines this rule matches"
      className="flex min-w-0 flex-col gap-3 rounded-card border border-border bg-surface p-4"
    >
      <SectionTitle icon="bank">Lines it matches</SectionTitle>
      {candidate === null ? (
        <p className="m-0 text-sm text-text-2">Fill in the text to look for.</p>
      ) : preview.isError ? (
        <InlineError
          message={refusalWords(queryError(preview.error), inWords(preview.error))}
          action={
            <Button size="compact" onClick={() => void preview.refetch()}>
              Try again
            </Button>
          }
        />
      ) : preview.isPending ? (
        <div role="status" aria-label="Looking for lines" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      ) : (
        <>
          <p role="status" className="m-0 text-sm text-text-2">
            {waiting
              ? "Looking…"
              : looked === 0
                ? "No lines are waiting for review."
                : `${matched.length === 0 ? "None" : matched.length} of ${
                    more ? `the newest ${lines(looked)}` : lines(looked)
                  } to review`}
          </p>
          {credit ? (
            <p className="m-0 text-sm text-text">
              {"problem" in credit
                ? refusalWords(credit.problem, PROBLEM)
                : `GST: ${whyWords(credit.why, credit.input_credit)}`}
            </p>
          ) : null}
          {matched.length > 0 ? (
            <ul
              aria-label="Matching lines"
              className="m-0 flex list-none flex-col border-t border-border p-0"
            >
              {matched.map((line) => {
                // Only a saved rule can come first; the one on screen is the
                // rule with this id, or with none.
                const first = line.winner.rule_id === ruleId ? null : line.winner.name;
                return (
                  <li
                    key={line.bank_line_id}
                    className="flex items-start justify-between gap-3 border-b border-border py-2"
                  >
                    <span className="flex min-w-0 flex-col">
                      <span className="break-words text-sm font-medium text-text">
                        {line.payee ?? line.description ?? line.reference ?? "Bank line"}
                      </span>
                      <span className="break-words text-xs text-text-3">
                        {[
                          shortDate(line.booking_date),
                          line.payee ? line.description : null,
                          line.bank_account_name,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                      {first ? (
                        <span className="text-xs text-text-2">{`${first} comes first`}</span>
                      ) : null}
                    </span>
                    <span className="shrink-0 text-sm font-medium tabular-nums text-text">
                      {formatAmount(line.amount, line.currency)}
                    </span>
                  </li>
                );
              })}
            </ul>
          ) : null}
          {more ? (
            <Button
              className="self-start"
              size="compact"
              pending={preview.isFetchingNextPage}
              onClick={() => void preview.fetchNextPage()}
            >
              Look at older lines
            </Button>
          ) : null}
        </>
      )}
    </section>
  );
}
