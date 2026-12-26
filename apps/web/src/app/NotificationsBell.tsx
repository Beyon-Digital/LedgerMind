import { useEffect, useRef, useState } from "react";
import { Bell } from "@finops/ui/icons";
import { formatAmount, type NeedItem } from "@finops/api-client";
import {
  Badge,
  Button,
  buttonVariants,
  EmptyState,
  InlineError,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Skeleton,
} from "@finops/ui/primitives";

import { useReturnNeeds } from "../features/gst-returns/tasks";
import { formatDate } from "../lib/dates";
import { useInboxState, useMarkSeen } from "../lib/inbox-hooks";
import { Link } from "../lib/router";
import { queryError } from "../lib/ui-hooks";
import { announcement, bellName, countLabel, isUnseen, needItemHref } from "./notifications";

function when(iso: string): string {
  return (
    formatDate(iso, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }) ?? ""
  );
}

function Row({
  item,
  unseen,
  onOpen,
}: {
  item: NeedItem;
  unseen: boolean;
  onOpen: () => void;
}): React.JSX.Element {
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  return (
    <li>
      <Link
        href={needItemHref(item)}
        onClick={onOpen}
        className="flex flex-col gap-1 px-4 py-3 text-sm text-text hover:bg-surface-2"
      >
        <span className="flex items-start justify-between gap-3">
          <span className="font-medium">{item.title}</span>
          {unseen ? <Badge tone="neutral">New</Badge> : null}
        </span>
        {item.detail ? <span className="text-text-2">{item.detail}</span> : null}
        <span className="flex flex-wrap gap-x-3 text-xs text-text-3">
          <span>{item.who}</span>
          <span>{when(item.created_at)}</span>
          {amount ? <span className="whitespace-nowrap tabular-nums">{amount}</span> : null}
        </span>
      </Link>
    </li>
  );
}

/**
 * The shell's notifications control (requirements 8.1 to 8.5): the number of
 * Needs-you items that arrived since the person last looked, as a number in text,
 * announced politely when it changes. Opening it lists the newest items, each
 * opening its row or record, and moves the person's seen-through time forward to
 * the newest listed item. Seen state resolves and hides nothing.
 */
export function NotificationsBell(): React.JSX.Element {
  const inbox = useInboxState();
  const newest = useReturnNeeds(inbox.data?.newest ?? []);
  const markSeen = useMarkSeen();
  const [open, setOpen] = useState(false);
  // What was new when the list opened: marking seen must not clear the "New"
  // labels of the list the person is reading.
  const [seenAtOpen, setSeenAtOpen] = useState<string | null>(null);
  const count = inbox.data?.unseen_count ?? 0;
  const spoken = useRef<number | null>(null);
  const [message, setMessage] = useState("");

  useEffect(() => {
    if (inbox.data === undefined) return;
    if (spoken.current !== null && spoken.current !== count) setMessage(announcement(count));
    spoken.current = count;
  }, [count, inbox.data]);

  const choose = (next: boolean) => {
    setOpen(next);
    if (!next || !inbox.data) return;
    setSeenAtOpen(inbox.data.seen_through);
    const newest = inbox.data.newest[0];
    if (newest && inbox.data.unseen_count > 0) markSeen.mutate(newest.created_at);
  };

  return (
    <>
      <Popover open={open} onOpenChange={choose}>
        <PopoverTrigger asChild>
          <Button
            variant="ghost"
            size="compact"
            aria-label={bellName(count)}
            className="gap-1 px-2"
          >
            <Bell />
            {count > 0 ? (
              <span className="text-xs font-medium tabular-nums">{countLabel(count)}</span>
            ) : null}
          </Button>
        </PopoverTrigger>
        <PopoverContent aria-label="Needs you" className="flex max-h-dialog flex-col">
          <div className="flex items-center justify-between border-b border-border px-4 py-3">
            <h2 className="text-sm font-semibold text-text">Needs you</h2>
            <Link
              href="/app/tasks"
              onClick={() => setOpen(false)}
              className={buttonVariants({ variant: "ghost", size: "compact" })}
            >
              See all
            </Link>
          </div>
          <div className="overflow-y-auto">
            {inbox.isLoading ? (
              <div className="flex flex-col gap-2 p-4" role="status" aria-label="Loading">
                <Skeleton className="h-5" />
                <Skeleton className="h-5" />
              </div>
            ) : inbox.error ? (
              <div className="p-4">
                <InlineError
                  message={queryError(inbox.error)}
                  action={
                    <Button variant="secondary" size="compact" onClick={() => void inbox.refetch()}>
                      Try again
                    </Button>
                  }
                />
              </div>
            ) : inbox.data && inbox.data.newest.length > 0 ? (
              <ul className="flex flex-col divide-y divide-border">
                {newest.map((item) => (
                  <Row
                    key={item.key}
                    item={item}
                    unseen={isUnseen(item, seenAtOpen)}
                    onOpen={() => setOpen(false)}
                  />
                ))}
              </ul>
            ) : (
              <EmptyState
                className="px-4 py-6"
                message="No notifications."
                action={
                  <Link
                    href="/app/tasks"
                    onClick={() => setOpen(false)}
                    className={buttonVariants({ variant: "secondary", size: "compact" })}
                  >
                    Open Inbox
                  </Link>
                }
              />
            )}
          </div>
        </PopoverContent>
      </Popover>
      <span role="status" aria-live="polite" className="lm-sr-only">
        {message}
      </span>
    </>
  );
}
