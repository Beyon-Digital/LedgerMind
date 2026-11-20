//! Done for you (requirements 1.1 to 1.8): what the workspace policy let Copilot
//! do on its own in the last 30 days, newest first, with what it changed, the
//! rule that allowed it and where it stands, in words. A person can undo it, send
//! it back to Copilot to correct, or say it looks right.

import { useRef, useState } from "react";
import { readableView, type DoneForYouItem } from "@finops/api-client";
import {
  Badge,
  Button,
  buttonVariants,
  EmptyState,
  InlineError,
  Skeleton,
} from "@finops/ui/primitives";

import { useHandToCopilot } from "../../app/copilot-context";
import { recordLabel } from "../../app/copilot-record";
import {
  refusalReason,
  useAcknowledge,
  useDoneForYou,
  useMembers,
} from "../../lib/done-for-you-hooks";
import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { ReadablePreview } from "../ask/ReadablePreview";
import { formatAmount, relativeWords } from "../tasks/decisions";
import {
  compensationLink,
  itemTitle,
  lacksPermission,
  orderForReview,
  recordHref,
  standing,
} from "./doneForYouWords";
import { UndoDialog } from "./UndoDialog";

/** How many rows show before "Show more". */
const SHOWN = 5;

export function DoneRow({
  item,
  onUndo,
}: {
  item: DoneForYouItem;
  onUndo: () => void;
}): React.JSX.Element {
  const members = useMembers();
  const { ask } = useHandToCopilot();
  const acknowledge = useAcknowledge();
  const title = itemTitle(item);
  const readable = readableView(item.readable);
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  const ran = relativeWords(item.ran_at ?? item.requested_at);
  const line = standing(item, members.data ?? []);
  const href = recordHref(item.record, item.state);
  const reversal = compensationLink(item);
  const compensated = item.undone !== null || item.compensated !== null;
  const settled = item.state === "done" || item.state === "reviewed";
  const note = !item.undo.available && item.undo.reason !== "compensated" ? item.undo.words : null;

  return (
    <li className="flex flex-col gap-3 border-b border-border py-4 last:border-b-0">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="flex min-w-0 flex-col gap-1">
          <p className="m-0 text-sm font-medium text-text">{title}</p>
          <p className="m-0 text-xs text-text-3">
            {[`By ${item.channel_words}`, ran ? `Ran ${ran}` : null].filter(Boolean).join(" · ")}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-3 sm:flex-col sm:items-end sm:gap-1">
          {amount ? (
            <p className="m-0 text-sm font-medium tabular-nums text-text">{amount}</p>
          ) : null}
          <Badge tone={settled ? "success" : "neutral"}>{item.state_words}</Badge>
        </div>
      </div>

      {item.rule ? <p className="m-0 text-sm text-text-2">{item.rule.text}</p> : null}
      {line ? <p className="m-0 text-sm text-text">{line}</p> : null}

      {readable ? (
        <details className="text-sm text-text-2">
          <summary className="cursor-pointer">What changed</summary>
          <div className="pt-3">
            <ReadablePreview preview={readable} showHeadline={false} />
          </div>
        </details>
      ) : null}

      {note ? <p className="m-0 text-sm text-text-2">{note}</p> : null}

      <div className="flex flex-wrap items-center gap-2">
        {item.undo.available ? (
          <Button size="compact" onClick={onUndo}>
            Undo
          </Button>
        ) : null}
        <Button
          size="compact"
          variant="ghost"
          onClick={() =>
            ask({ kind: "ai_action", id: item.approval_id, label: recordLabel(title) })
          }
        >
          Correct
        </Button>
        {item.state === "done" && !compensated ? (
          <Button
            size="compact"
            variant="ghost"
            disabled={acknowledge.isPending}
            onClick={() => acknowledge.mutate(item.approval_id)}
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

      {acknowledge.isError ? (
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
              onClick={() => acknowledge.mutate(item.approval_id)}
            >
              Try again
            </Button>
          }
        />
      ) : null}
    </li>
  );
}

export function DoneForYou(): React.JSX.Element {
  const state = useDoneForYou();
  const { handDocument } = useHandToCopilot();
  const [shown, setShown] = useState(SHOWN);
  // The row being undone is held by id, outside the visible rows: its answer
  // stays up while the list refreshes and reorders behind it.
  const [undoingId, setUndoingId] = useState<string | null>(null);
  const undoing = state.items.find((item) => item.approval_id === undoingId) ?? null;
  const unchecked = useRef(new Map<string, boolean>());
  for (const item of state.items) {
    if (!unchecked.current.has(item.approval_id)) {
      unchecked.current.set(item.approval_id, item.state === "done");
    }
  }
  const ordered = orderForReview(state.items, unchecked.current);
  const rows = ordered.slice(0, shown);
  const more = ordered.length > shown || state.hasMore;

  return (
    <section aria-labelledby="done-for-you-title" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="done-for-you-title" className="m-0 text-xl font-semibold text-text">
          Done for you
        </h2>
        {state.unreviewed > 0 ? (
          <Badge tone="neutral">{`${state.unreviewed} to check`}</Badge>
        ) : null}
      </div>
      {state.failed ? (
        <InlineError
          message={`Couldn’t load what Copilot did. ${queryError(state.error)}`}
          action={
            <Button size="compact" onClick={state.retry}>
              Try again
            </Button>
          }
        />
      ) : state.loading ? (
        <div role="status" aria-label="Loading what Copilot did" className="flex flex-col gap-4">
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : rows.length === 0 ? (
        <EmptyState
          message="When Copilot does routine work on its own, it shows here for you to check."
          action={
            <Button size="compact" onClick={handDocument}>
              Hand Copilot a document
            </Button>
          }
        />
      ) : (
        <div className="flex flex-col gap-3">
          {state.partial ? (
            <InlineError
              message="Some items couldn’t load. The ones that did are shown."
              action={
                <Button size="compact" onClick={state.retry}>
                  Try again
                </Button>
              }
            />
          ) : null}
          <ul className="flex flex-col border-t border-border">
            {rows.map((item) => (
              <DoneRow
                key={item.approval_id}
                item={item}
                onUndo={() => setUndoingId(item.approval_id)}
              />
            ))}
          </ul>
          {more && !state.partial ? (
            <div>
              <Button
                size="compact"
                disabled={state.loadingMore}
                onClick={() => {
                  setShown((n) => n + SHOWN);
                  if (ordered.length <= shown + SHOWN && state.hasMore) state.loadMore();
                }}
              >
                {state.loadingMore ? "Loading" : "Show more"}
              </Button>
            </div>
          ) : null}
        </div>
      )}
      {undoing ? (
        <UndoDialog
          key={undoing.approval_id}
          item={undoing}
          open
          onOpenChange={(open) => {
            if (!open) setUndoingId(null);
          }}
        />
      ) : null}
    </section>
  );
}
