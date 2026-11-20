//! The AI activity log (AI-first surface, requirements 6.1 to 6.6): every
//! change Copilot tried to make in this workspace, newest first, with when, how
//! it arrived, what it was, the amount and how it ended, in words. One entry is
//! one write attempt; identical refused attempts are shown once, and a tool call
//! that changes the books without review says so. The log is read-only: Undo,
//! Correct and "Looks right" are the same actions Done for you has, on the rows
//! that can have them.

import { useEffect, useRef, useState } from "react";
import { readableView, type AiActivityEntry, type DoneForYouItem } from "@finops/api-client";
import {
  Badge,
  Button,
  buttonVariants,
  EmptyState,
  Field,
  InlineError,
  Input,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { useElementWide } from "../../app/viewport";
import { useHandToCopilot } from "../../app/copilot-context";
import { recordLabel } from "../../app/copilot-record";
import { useAiActivity, type ActivityFilters } from "../../lib/ai-activity-hooks";
import { refusalReason, useAcknowledge, useMembers } from "../../lib/done-for-you-hooks";
import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import {
  compensationLink,
  lacksPermission,
  personName,
  recordHref,
  standing,
} from "../home/doneForYouWords";
import { UndoDialog } from "../home/UndoDialog";
import { formatAmount, relativeWords } from "../tasks/decisions";
import { ReadablePreview } from "./ReadablePreview";
import {
  absoluteWhen,
  ALL,
  asDoneItem,
  CHANNEL_OPTIONS,
  channelFilter,
  channelLabel,
  OUTCOME_OPTIONS,
  outcomeFilter,
  outcomeTone,
  rangeError,
  undoNote,
} from "./activityWords";

/** The room a region needs before the log reads as a table: five columns do not
 * fit in less. Narrower, each entry is a stacked row. */
const TABLE_MIN = 640;

/** The day filters are UTC days (the server counts them so), while every time on
 * the page is in the viewer's own time zone; the page says so rather than let a
 * row near midnight seem to be missing. */
const DAYS_NOTE =
  "From and To are days in UTC. The times in the log are in your time zone, so a change near midnight can fall on a different day here.";

function Amount({ entry }: { entry: AiActivityEntry }): React.JSX.Element {
  if (!entry.amount) {
    return (
      <>
        <span aria-hidden="true">—</span>
        <span className="sr-only">No amount</span>
      </>
    );
  }
  return <>{formatAmount(entry.amount, entry.currency)}</>;
}

/** The outcome in the server's words (a person's name is in them) and, for a
 * decision a person made, when. */
function Outcome({ entry }: { entry: AiActivityEntry }): React.JSX.Element {
  const when = entry.decided ? relativeWords(entry.decided.at) : null;
  return (
    <div className="flex flex-col items-start gap-1">
      <Badge tone={outcomeTone(entry.outcome)}>{entry.outcome_words}</Badge>
      {when ? <p className="m-0 text-xs text-text-3">{`Decided ${when}`}</p> : null}
    </div>
  );
}

/** What the entry is, and what can be done from it: the headline, who started it,
 * the rule, where it stands, what changed, and its actions. */
function Change({
  entry,
  onUndo,
}: {
  entry: AiActivityEntry;
  onUndo: (item: DoneForYouItem) => void;
}): React.JSX.Element {
  const members = useMembers();
  const { ask } = useHandToCopilot();
  const acknowledge = useAcknowledge();
  const done = asDoneItem(entry);
  const readable = readableView(entry.readable);
  const starter = personName(entry.started_by, members.data ?? []);
  const line = done ? standing(done, members.data ?? []) : null;
  const href = recordHref(entry.record, done?.state);
  const reversal = done ? compensationLink(done) : null;
  const note = undoNote(entry);
  const canReview = done?.state === "done" && done.undone === null && done.compensated === null;

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <p className="m-0 text-sm font-medium text-text">{entry.headline}</p>
      <p className="m-0 text-xs text-text-3">
        {starter ? `Started by ${starter}` : `By ${entry.channel_words}`}
      </p>
      {entry.rule ? <p className="m-0 text-sm text-text-2">{entry.rule.text}</p> : null}
      {line ? <p className="m-0 text-sm text-text">{line}</p> : null}
      {entry.note ? <p className="m-0 text-sm text-text-2">{entry.note}</p> : null}
      {note ? <p className="m-0 text-sm text-text-2">{note}</p> : null}
      {readable ? (
        <details className="text-sm text-text-2">
          <summary className="cursor-pointer">What changed</summary>
          <div className="pt-3">
            <ReadablePreview preview={readable} showHeadline={false} />
          </div>
        </details>
      ) : null}
      <div className="flex flex-wrap items-center gap-2">
        {done?.undo.available ? (
          <Button size="compact" onClick={() => onUndo(done)}>
            Undo
          </Button>
        ) : null}
        {done && entry.outcome === "done_on_its_own" ? (
          <Button
            size="compact"
            variant="ghost"
            onClick={() =>
              ask({
                kind: "ai_action",
                id: done.approval_id,
                label: recordLabel(entry.headline),
              })
            }
          >
            Correct
          </Button>
        ) : null}
        {canReview && done ? (
          <Button
            size="compact"
            variant="ghost"
            disabled={acknowledge.isPending}
            onClick={() => acknowledge.mutate(done.approval_id)}
          >
            {acknowledge.isPending ? "Saving" : "Looks right"}
          </Button>
        ) : null}
        {href ? (
          <Link
            href={href}
            data-slot="button"
            className={buttonVariants({ variant: "ghost", size: "compact" })}
          >
            Open
          </Link>
        ) : null}
        {reversal ? (
          <Link
            href={reversal.href}
            data-slot="button"
            className={buttonVariants({ variant: "ghost", size: "compact" })}
          >
            {reversal.label}
          </Link>
        ) : null}
      </div>
      {acknowledge.isError && done ? (
        <InlineError
          message={
            lacksPermission(refusalReason(acknowledge.error))
              ? "You don’t have permission to mark this as reviewed. Ask a workspace owner to change your access."
              : "That did not go through. Nothing was changed."
          }
          action={
            <Button
              size="compact"
              variant="ghost"
              disabled={acknowledge.isPending}
              onClick={() => acknowledge.mutate(done.approval_id)}
            >
              Try again
            </Button>
          }
        />
      ) : null}
    </div>
  );
}

function When({ entry }: { entry: AiActivityEntry }): React.JSX.Element {
  return (
    <time dateTime={entry.at} className="flex flex-col gap-1">
      <span className="text-sm text-text">{absoluteWhen(entry.at)}</span>
      <span className="text-xs text-text-3">{relativeWords(entry.at)}</span>
    </time>
  );
}

function Table({
  entries,
  onUndo,
}: {
  entries: readonly AiActivityEntry[];
  onUndo: (item: DoneForYouItem) => void;
}): React.JSX.Element {
  const head = "h-10 border-b border-border-strong pr-4 text-left text-sm font-medium text-text-2";
  const cell = "border-b border-border py-3 pr-4 align-top";
  return (
    <table className="w-full border-collapse text-sm">
      <caption className="sr-only">Changes Copilot tried to make, newest first</caption>
      <thead>
        <tr>
          <th scope="col" className={head}>
            When
          </th>
          <th scope="col" className={head}>
            Change
          </th>
          <th scope="col" className={head}>
            Channel
          </th>
          <th scope="col" className={`${head} text-right`}>
            Amount
          </th>
          <th scope="col" className={head}>
            Outcome
          </th>
        </tr>
      </thead>
      <tbody>
        {entries.map((entry) => (
          <tr key={entry.key}>
            <td className={cell}>
              <When entry={entry} />
            </td>
            <td className={cell}>
              <Change entry={entry} onUndo={onUndo} />
            </td>
            <td className={`${cell} text-text-2`}>{channelLabel(entry)}</td>
            <td className={`${cell} text-right font-medium tabular-nums text-text`}>
              <Amount entry={entry} />
            </td>
            <td className={`${cell} pr-0`}>
              <Outcome entry={entry} />
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Stacked({
  entries,
  onUndo,
}: {
  entries: readonly AiActivityEntry[];
  onUndo: (item: DoneForYouItem) => void;
}): React.JSX.Element {
  return (
    <ul className="m-0 flex list-none flex-col border-t border-border p-0">
      {entries.map((entry) => (
        <li key={entry.key} className="flex flex-col gap-3 border-b border-border py-4">
          <div className="flex items-start justify-between gap-3">
            <Outcome entry={entry} />
            <p className="m-0 text-sm font-medium tabular-nums text-text">
              <Amount entry={entry} />
            </p>
          </div>
          <Change entry={entry} onUndo={onUndo} />
          <p className="m-0 text-xs text-text-3">
            {absoluteWhen(entry.at)} · {channelLabel(entry)}
          </p>
        </li>
      ))}
    </ul>
  );
}

export function AiActivityPage(): React.JSX.Element {
  const [outcome, setOutcome] = useState(ALL);
  const [channel, setChannel] = useState(ALL);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const region = useRef<HTMLDivElement>(null);
  const wide = useElementWide(region, TABLE_MIN);
  // The row being undone is held as it was when Undo was chosen, outside the
  // visible rows: its answer stays up while the log refreshes, or filters it
  // out, behind it.
  const [undoing, setUndoing] = useState<DoneForYouItem | null>(null);

  const rangeProblem = rangeError(from, to);
  const filters: ActivityFilters = {
    ...(outcomeFilter(outcome) ? { outcome: outcomeFilter(outcome) } : {}),
    ...(channelFilter(channel) ? { channel: channelFilter(channel) } : {}),
    ...(from ? { from } : {}),
    ...(to ? { to } : {}),
  };
  const filtered = Object.keys(filters).length > 0;
  const state = useAiActivity(filters, rangeProblem === null);

  // A filter that matches rarely can answer a short or empty page while more
  // history remains; the log keeps looking until it has something or the history
  // ends.
  // The page count is a dependency because a page can arrive and leave every
  // other flag as it was.
  const { entries, pages, loading, loadingMore, hasMore, failed, partial, loadMore } = state;
  useEffect(() => {
    if (!loading && !loadingMore && entries.length === 0 && hasMore && !failed && !partial) {
      loadMore();
    }
  }, [pages, loading, loadingMore, entries.length, hasMore, failed, partial, loadMore]);

  const clear = () => {
    setOutcome(ALL);
    setChannel(ALL);
    setFrom("");
    setTo("");
  };
  const searching = entries.length === 0 && hasMore && !failed && !partial;

  return (
    <div className="lm-page">
      <div ref={region} className="flex w-full flex-col gap-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h1 className="m-0 text-2xl font-semibold text-text">AI activity</h1>
          <Link
            href="/app/ask/settings"
            data-slot="button"
            className={buttonVariants({ variant: "secondary" })}
          >
            AI settings
          </Link>
        </div>
        <p className="m-0 max-w-prose-spec text-base text-text-2">
          Every change Copilot tried to make in this workspace, newest first.
        </p>

        <div role="group" aria-label="Filter the log" className="grid gap-3 sm:grid-cols-2">
          <Field label="Outcome">
            {(control) => (
              <Select
                id={control.id}
                value={outcome}
                options={OUTCOME_OPTIONS}
                onValueChange={setOutcome}
              />
            )}
          </Field>
          <Field label="Channel">
            {(control) => (
              <Select
                id={control.id}
                value={channel}
                options={CHANNEL_OPTIONS}
                onValueChange={setChannel}
              />
            )}
          </Field>
          <Field label="From (UTC)" error={rangeProblem}>
            {(control) => (
              <Input
                {...control}
                type="date"
                value={from}
                max={to || undefined}
                onChange={(event) => setFrom(event.target.value)}
              />
            )}
          </Field>
          <Field label="To (UTC)">
            {(control) => (
              <Input
                {...control}
                type="date"
                value={to}
                min={from || undefined}
                onChange={(event) => setTo(event.target.value)}
              />
            )}
          </Field>
        </div>
        <p className="m-0 max-w-prose-spec text-sm text-text-3">{DAYS_NOTE}</p>
        {filtered ? (
          <div>
            <Button size="compact" variant="ghost" onClick={clear}>
              Clear filters
            </Button>
          </div>
        ) : null}

        {rangeProblem ? null : state.failed ? (
          <InlineError
            message={`Couldn’t load the activity. ${queryError(state.error)}`}
            action={
              <Button size="compact" onClick={state.retry}>
                Try again
              </Button>
            }
          />
        ) : state.loading || searching ? (
          <div
            role="status"
            aria-label={searching ? "Looking through older activity" : "Loading activity"}
            className="flex flex-col gap-4"
          >
            <Skeleton className="h-16 w-full" />
            <Skeleton className="h-16 w-full" />
            <Skeleton className="h-16 w-full" />
          </div>
        ) : entries.length === 0 ? (
          <EmptyState
            message={
              filtered
                ? "Nothing matches these filters."
                : "Nothing yet. When Copilot tries to change something in your books, it is listed here."
            }
            action={
              filtered ? (
                <Button size="compact" onClick={clear}>
                  Clear filters
                </Button>
              ) : (
                <Link
                  href="/app/ask/settings"
                  data-slot="button"
                  className={buttonVariants({ variant: "secondary", size: "compact" })}
                >
                  Review autonomy settings
                </Link>
              )
            }
          />
        ) : (
          <div className="flex flex-col gap-4">
            {state.partial ? (
              <InlineError
                message="Some entries couldn’t load. The ones that did are shown."
                action={
                  <Button size="compact" onClick={state.retry}>
                    Try again
                  </Button>
                }
              />
            ) : null}
            {wide ? (
              <Table entries={entries} onUndo={setUndoing} />
            ) : (
              <Stacked entries={entries} onUndo={setUndoing} />
            )}
            {state.hasMore && !state.partial ? (
              <div>
                <Button size="compact" disabled={state.loadingMore} onClick={state.loadMore}>
                  {state.loadingMore ? "Loading" : "Show more"}
                </Button>
              </div>
            ) : null}
          </div>
        )}
      </div>
      {undoing ? (
        <UndoDialog
          key={undoing.approval_id}
          item={undoing}
          open
          onOpenChange={(open) => {
            if (!open) setUndoing(null);
          }}
        />
      ) : null}
    </div>
  );
}
