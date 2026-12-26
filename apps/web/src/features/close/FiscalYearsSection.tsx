//! "Fiscal years": what the calendar covers today, and one action to open the
//! next year. The next year starts where the latest period ends; the server
//! rejects a stale start date, so a second tab cannot open a year twice.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CalendarPlus } from "@finops/ui/icons";
import type { FiscalPeriodRead } from "@finops/api-client";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  Disclosure,
  IconChip,
  InlineError,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { workspaceKeys } from "../../lib/query";
import { openNextFiscalYear, suiteKeys } from "../suite/api";
import {
  fiscalYearFailure,
  fiscalYearLabel,
  nextFiscalYearStart,
  plainDate,
  summarizeYears,
} from "./close-messages";

const SHOWN_YEARS = 4;

export function FiscalYearsSection({
  bookId,
  periods,
}: {
  bookId: string;
  periods: readonly FiscalPeriodRead[];
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [opened, setOpened] = useState<string | null>(null);

  const years = summarizeYears(periods);
  const nextStart = nextFiscalYearStart(periods);
  const label = nextStart ? fiscalYearLabel(nextStart) : null;

  function reload() {
    return Promise.all([
      queryClient.invalidateQueries({ queryKey: workspaceKeys.close() }),
      queryClient.invalidateQueries({ queryKey: suiteKeys.periods(bookId) }),
    ]);
  }

  const attempt = useAttempt("close.fiscal_year.open");
  const openYear = useMutation({
    mutationFn: (start: string) =>
      attempt.hold({ bookId, start }, (key) => openNextFiscalYear(bookId, start, key)),
    onSuccess: async (year) => {
      setOpened(`${fiscalYearLabel(year.start_date || nextStart || "")} is open.`);
      setOpen(false);
      await reload();
    },
  });

  function onOpenChange(next: boolean) {
    if (openYear.isPending) return;
    setOpen(next);
    if (next) {
      openYear.reset();
      setOpened(null);
    }
  }

  const failure = openYear.isError ? fiscalYearFailure(openYear.error) : null;

  return (
    <Disclosure summary="Fiscal years" className="mt-4">
      {years.length === 0 ? (
        <p className="text-base text-text-2">No fiscal calendar yet</p>
      ) : (
        <ul className="flex flex-col">
          {years.slice(0, SHOWN_YEARS).map((year) => (
            <li
              key={year.code}
              className="flex min-h-11 flex-wrap items-center justify-between gap-2 border-b border-border py-2 text-sm last:border-b-0"
            >
              <span className="flex items-center gap-3 font-medium text-text">
                <IconChip icon="calendar" size="sm" />
                {year.code}
              </span>
              <span className="text-text-2">
                Starts {plainDate(year.start)} · {year.periods} monthly periods
              </span>
            </li>
          ))}
        </ul>
      )}

      {opened ? (
        <p role="status" className="text-sm text-text">
          {opened}
        </p>
      ) : null}

      {nextStart && label ? (
        <div>
          <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogTrigger asChild>
              <Button variant="secondary">
                <CalendarPlus aria-hidden="true" />
                Open next fiscal year
              </Button>
            </DialogTrigger>
            <DialogContent
              title="Open next fiscal year"
              description={`Opens ${label} with 12 monthly periods starting ${plainDate(nextStart)}.`}
              footer={
                <>
                  <DialogClose asChild>
                    <Button variant="secondary" disabled={openYear.isPending}>
                      Cancel
                    </Button>
                  </DialogClose>
                  <Button
                    variant="primary"
                    disabled={openYear.isPending}
                    onClick={() => openYear.mutate(nextStart)}
                  >
                    {openYear.isPending ? "Opening…" : `Open ${label}`}
                  </Button>
                </>
              }
            >
              {failure ? (
                <InlineError
                  message={failure.text}
                  action={
                    failure.reload ? (
                      <Button
                        size="compact"
                        onClick={() => {
                          openYear.reset();
                          void reload();
                        }}
                      >
                        Reload
                      </Button>
                    ) : undefined
                  }
                />
              ) : null}
            </DialogContent>
          </Dialog>
        </div>
      ) : null}
    </Disclosure>
  );
}
