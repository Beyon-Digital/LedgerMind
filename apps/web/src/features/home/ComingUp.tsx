//! Coming up (requirements 4.1 to 4.5): what the books date ahead, for the next
//! 14 days, and anything already overdue. The server derives every item from the
//! books and orders them by date, kind and id; a person never sees a guessed
//! date. They hang on a short timeline, the next date ahead carrying a ring of
//! the days left. Each item opens its record, and offers Copilot the record or,
//! for a document the books expect, why it is expected and the chance to hand it
//! over. Tax filing dates are not in this read yet.

import { formatAmount, groupByDay, type ComingUpItem } from "@finops/api-client";
import {
  Badge,
  Button,
  buttonVariants,
  EmptyState,
  IconChip,
  InlineError,
  Skeleton,
} from "@finops/ui/primitives";

import { useHandToCopilot } from "../../app/copilot-context";
import { isRecordKind, recordLabel } from "../../app/copilot-record";
import { openHref } from "../../app/notifications";
import { COMING_UP_DAYS, useComingUp } from "../../lib/coming-up-hooks";
import { Link } from "../../lib/router";
import { DAY_MS, queryError } from "../../lib/ui-hooks";
import { Card } from "./Card";
import { comingIcon } from "./rowIcons";
import "./home.css";

/** Whole days between the workspace's today and a date, both as the server wrote
 * them. */
const daysUntil = (date: string, today: string) =>
  (Date.parse(`${date}T00:00:00Z`) - Date.parse(`${today}T00:00:00Z`)) / DAY_MS;

function DaysRing({ days }: { days: number }): React.JSX.Element {
  const left = days > COMING_UP_DAYS ? COMING_UP_DAYS : days;
  const words = days === 1 ? "day" : "days";
  return (
    <span role="img" aria-label={`${days} ${words} left`} className="lm-days">
      <svg viewBox="0 0 48 48" aria-hidden="true">
        <g transform="rotate(-90 24 24)">
          <circle cx="24" cy="24" r="21" />
          {left > 0 ? (
            <circle
              cx="24"
              cy="24"
              r="21"
              pathLength={COMING_UP_DAYS}
              strokeDasharray={`${left} ${COMING_UP_DAYS}`}
            />
          ) : null}
        </g>
      </svg>
      <span
        aria-hidden="true"
        className="absolute inset-0 flex flex-col items-center justify-center"
      >
        <span className="text-base font-semibold tabular-nums text-text">{days}</span>
        <span className="text-xs text-text-2">{words}</span>
      </span>
    </span>
  );
}

export function ComingRow({
  item,
  daysLeft,
}: {
  item: ComingUpItem;
  /** Set on the next date ahead only: it leads with the ring. */
  daysLeft?: number;
}): React.JSX.Element {
  const { ask, handDocument } = useHandToCopilot();
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  // The server's sentence quotes the stored figure; show it as the row does.
  const why = amount ? item.why.replace(`${item.amount} ${item.currency}`, amount) : item.why;
  const href = openHref(item.open);
  const record = item.record;
  const kind = record && isRecordKind(record.kind) ? record.kind : null;
  // An expected document says why it is expected (AI-first surface 4.2); the
  // other rows are said by their title, date and amount.
  const expected = item.kind.startsWith("expected_");
  return (
    <li className="flex flex-col gap-2 border-b border-border py-3 last:border-b-0">
      <div className="flex flex-col gap-1 sm:flex-row sm:items-start sm:justify-between sm:gap-3">
        <div className="flex min-w-0 gap-3">
          {daysLeft === undefined ? (
            <IconChip icon={comingIcon(item.kind)} />
          ) : (
            <DaysRing days={daysLeft} />
          )}
          <div className="flex min-w-0 flex-col gap-1">
            <p className="m-0 text-sm font-medium text-text">{item.title}</p>
            {expected ? <p className="m-0 text-sm text-text-2">{why}</p> : null}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-3 sm:flex-col sm:items-end sm:gap-1">
          {amount ? (
            <p className="m-0 text-sm font-medium whitespace-nowrap tabular-nums text-text">
              {amount}
            </p>
          ) : null}
          <span className="flex items-center gap-2 text-xs text-text-3">
            {item.overdue ? <Badge tone="danger">Overdue</Badge> : null}
            {item.when_words}
          </span>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {href ? (
          <Link
            href={href}
            data-slot="button"
            className={buttonVariants({ variant: "ghost", size: "compact" })}
          >
            Open
          </Link>
        ) : null}
        {record && kind ? (
          <Button
            size="compact"
            variant="ghost"
            onClick={() => ask({ kind, id: record.id, label: recordLabel(item.title) })}
          >
            Ask Copilot
          </Button>
        ) : null}
        {item.offer === "hand_copilot_document" ? (
          <Button size="compact" variant="ghost" onClick={handDocument}>
            Hand Copilot the document
          </Button>
        ) : null}
      </div>
    </li>
  );
}

export function ComingUp(): React.JSX.Element {
  const query = useComingUp();
  const items = query.data?.items ?? [];
  const next = items.find((item) => !item.overdue);
  return (
    <Card id="coming-up-title" icon="calendar" title="Coming up">
      {query.isError ? (
        <InlineError
          message={`Couldn’t load what is coming up. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : query.isPending ? (
        <div role="status" aria-label="Loading what is coming up" className="flex flex-col gap-4">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : items.length === 0 ? (
        <EmptyState
          className="py-2"
          icon="calendar"
          message={`Nothing due in ${COMING_UP_DAYS} days.`}
        />
      ) : (
        <div className="flex flex-col gap-4">
          {groupByDay(items).map((group) => (
            <div key={group.heading} className="flex flex-col gap-1">
              <h3 className="m-0 text-sm font-semibold text-text-2">{group.heading}</h3>
              <ul className="lm-timeline flex flex-col pl-4">
                {group.items.map((item) => (
                  <ComingRow
                    key={item.key}
                    item={item}
                    daysLeft={item === next ? daysUntil(item.date, query.data.today) : undefined}
                  />
                ))}
              </ul>
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}
