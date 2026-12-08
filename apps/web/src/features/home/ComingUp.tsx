//! Coming up (requirements 4.1 to 4.5): what the books date ahead, for the next
//! 14 days, and anything already overdue. The server derives every item from the
//! books and orders them by date, kind and id; a person never sees a guessed
//! date. Each item opens its record, and offers Copilot the record or, for a
//! document the books expect, the chance to hand it over.

import { formatAmount, groupByDay, type ComingUpItem } from "@finops/api-client";
import {
  Badge,
  Button,
  buttonVariants,
  EmptyState,
  IconChip,
  InlineError,
  SectionTitle,
  Skeleton,
} from "@finops/ui/primitives";

import { useHandToCopilot } from "../../app/copilot-context";
import { isRecordKind, recordLabel } from "../../app/copilot-record";
import { openHref } from "../../app/notifications";
import { COMING_UP_DAYS, useComingUp } from "../../lib/coming-up-hooks";
import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { comingIcon } from "./rowIcons";

export function ComingRow({ item }: { item: ComingUpItem }): React.JSX.Element {
  const { ask, handDocument } = useHandToCopilot();
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  // The server's sentence quotes the stored figure; show it as the row does.
  const why = amount ? item.why.replace(`${item.amount} ${item.currency}`, amount) : item.why;
  const href = openHref(item.open);
  const record = item.record;
  const kind = record && isRecordKind(record.kind) ? record.kind : null;
  return (
    <li className="flex flex-col gap-2 border-b border-border py-3 last:border-b-0">
      <div className="flex flex-col gap-1 sm:flex-row sm:items-start sm:justify-between sm:gap-3">
        <div className="flex min-w-0 gap-3">
          <IconChip icon={comingIcon(item.kind)} />
          <div className="flex min-w-0 flex-col gap-1">
            <p className="m-0 text-sm font-medium text-text">{item.title}</p>
            <p className="m-0 text-sm text-text-2">{why}</p>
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
  return (
    <section aria-labelledby="coming-up-title" className="flex flex-col gap-4">
      <SectionTitle icon="calendar" id="coming-up-title">
        Coming up
      </SectionTitle>
      {query.isError ? (
        <InlineError
          message={`Couldn’t load what is coming up. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : query.isLoading ? (
        <div role="status" aria-label="Loading what is coming up" className="flex flex-col gap-4">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : items.length === 0 ? (
        <EmptyState icon="calendar" message={`Nothing due in ${COMING_UP_DAYS} days.`} />
      ) : (
        <div className="flex flex-col gap-4">
          {groupByDay(items).map((group) => (
            <div key={group.heading} className="flex flex-col">
              <h3 className="m-0 border-b border-border pb-2 text-sm font-medium text-text-2">
                {group.heading}
              </h3>
              <ul className="flex flex-col">
                {group.items.map((item) => (
                  <ComingRow key={item.key} item={item} />
                ))}
              </ul>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
