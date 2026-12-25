//! Today in Home's header (ADR-0017): a small button with the streak, opening a
//! plain dialog with the ring, the four checks and the week.

import { useState } from "react";
import { Check, ChevronRight, Flame } from "@finops/ui/icons";
import { dayKey, streakWeek, type TodayCheckId } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { Button, Dialog, DialogContent, DialogTrigger, IconChip } from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { Link } from "../../lib/router";
import type { Today, TodayRow } from "./useToday";
import "./home.css";

const ICONS: Record<TodayCheckId, IconName> = {
  inbox: "inbox",
  bank: "bank",
  collect: "money-in",
  pay: "money-out",
};

/** One arc per check, the cleared ones first. The words beside it say the same
 * thing, so colour is never the only signal. */
function Ring({ today }: { today: Today }): React.JSX.Element {
  const { done, total, waiting, failed, allClear } = today;
  const span = 100 / total;
  const label = [
    `${done} of ${total} done`,
    waiting > 0 ? `${waiting} still checking` : null,
    failed > 0 ? `${failed} couldn’t be checked` : null,
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <div role="img" aria-label={label} data-closed={allClear} className="lm-ring">
      <svg viewBox="0 0 120 120" aria-hidden="true">
        <g transform="rotate(-90 60 60)">
          {today.rows.map((row, index) => (
            <circle
              key={row.id}
              cx="60"
              cy="60"
              r="52"
              pathLength={100}
              strokeDasharray={`${span - 6} ${100 - span + 6}`}
              strokeDashoffset={-(index * span + 3)}
              data-filled={index < done}
              className="lm-ring-arc"
            />
          ))}
        </g>
      </svg>
      {allClear ? (
        <span aria-hidden="true" className="lm-ring-middle text-success">
          <Check className="size-8" />
        </span>
      ) : null}
    </div>
  );
}

const ROW = "flex min-h-12 items-center gap-3 rounded-md px-2";

function CheckRow({ row, onChoose }: { row: TodayRow; onChoose: () => void }): React.JSX.Element {
  const { id, name, check } = row;
  if (row.failed) {
    return (
      <li className={ROW}>
        <IconChip icon={ICONS[id]} size="sm" tone="muted" />
        <span className="min-w-0 flex-1 text-sm font-medium text-text">{name}</span>
        <span className="text-sm text-danger">Couldn’t load</span>
        <Button size="compact" aria-label={`Try again: ${name}`} onClick={row.retry}>
          Try again
        </Button>
      </li>
    );
  }
  return (
    <li className="flex">
      <Link
        href={row.href}
        onClick={onChoose}
        data-slot="today-check"
        className={`${ROW} w-full hover:bg-surface-2`}
      >
        <IconChip icon={ICONS[id]} size="sm" tone="muted" />
        <span className="min-w-0 flex-1 text-sm font-medium text-text">{name}</span>
        <span className="text-sm text-text-2">{check ? check.state : "Checking"}</span>
        {check?.done ? (
          <Check aria-hidden="true" className="size-5 shrink-0 text-success" />
        ) : (
          <ChevronRight aria-hidden="true" className="size-5 shrink-0 text-text-3" />
        )}
      </Link>
    </li>
  );
}

const weekday = (day: string, width: "narrow" | "long") =>
  formatDate(day, { weekday: width }) ?? "";

/** The days in a row, over the last seven days. Only the current run is filled:
 * earlier ones are not remembered. */
function StreakWeek({ today }: { today: Today }): React.JSX.Element {
  return (
    <section
      aria-labelledby="today-streak"
      className="flex flex-col gap-3 border-t border-border pt-4"
    >
      <div className="flex items-baseline justify-between gap-3">
        <h3 id="today-streak" className="m-0 text-sm font-semibold text-text">
          Streak
        </h3>
        <p className="m-0 text-sm font-semibold tabular-nums text-text">
          {`${today.days} ${today.days === 1 ? "day" : "days"}`}
        </p>
      </div>
      <ol aria-label="Last seven days" className="flex justify-between">
        {streakWeek(today.record, dayKey(new Date())).map(({ day, clear }) => (
          <li key={day} data-clear={clear} className="flex flex-col items-center gap-1">
            <span
              aria-hidden="true"
              className={`inline-flex size-6 items-center justify-center rounded-full border border-solid ${
                clear ? "border-accent bg-accent text-accent-fg" : "border-border-strong"
              }`}
            >
              {clear ? <Check className="size-4" /> : null}
            </span>
            <span aria-hidden="true" className="text-xs text-text-2">
              {weekday(day, "narrow")}
            </span>
            <span className="sr-only">
              {`${weekday(day, "long")}: ${clear ? "in your streak" : "not in your streak"}`}
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}

export function TodayAction({ today }: { today: Today }): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const { done, total, waiting, failed, allClear, days } = today;
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button
          size="compact"
          aria-label={`Today: ${done} of ${total} done, ${days} day streak`}
          title="Today"
        >
          <Flame aria-hidden="true" className="text-accent" />
          <span className="tabular-nums">{days}</span>
        </Button>
      </DialogTrigger>
      <DialogContent title="Today" size="sm" className="font-spec">
        <div className="flex items-center gap-4">
          <Ring today={today} />
          <div role="status" className="flex min-w-0 flex-col">
            <p className="m-0 text-xl font-semibold tabular-nums text-text">
              {allClear ? "All clear" : `${done} of ${total} done`}
            </p>
            {waiting > 0 ? (
              <p className="m-0 text-sm text-text-2">{`${waiting} still checking`}</p>
            ) : null}
            {failed > 0 ? (
              <p className="m-0 text-sm text-text-2">{`${failed} couldn’t be checked`}</p>
            ) : null}
          </div>
        </div>
        <ul aria-label="Today’s checks" className="flex flex-col gap-1">
          {today.rows.map((row) => (
            <CheckRow key={row.id} row={row} onChoose={() => setOpen(false)} />
          ))}
        </ul>
        <StreakWeek today={today} />
      </DialogContent>
    </Dialog>
  );
}
