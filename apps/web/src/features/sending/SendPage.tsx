//! `/app/money/invoices/:id/send`: send one issued document and see what
//! happened to it: each email with its state and how often it was opened, the
//! links a customer can use, and the reminders sent or passed over. Sending is
//! confirmed, because it reaches someone outside.
//!
//! Expression: a quiet record. The one primary action is Send; what happened is
//! words, newest first.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  documentsOutApi,
  documentsOutReason,
  formatAmount,
  type DocumentDelivery,
  type DocumentLink,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Bell, Copy, Link2, Send } from "@finops/ui/icons";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  InlineError,
  SectionTitle,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  buttonVariants,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction, HeaderOverflow } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  getDocumentHeader,
  getOpenItemByHeader,
  listCommercialContacts,
  type CommercialContact,
  type DocumentHeader,
  type OpenItem,
} from "../money-in/api";
import { useAttempt } from "../setup/api";
import { LoadFailed, Loading } from "../setup/parts";
import { DELIVERY_WORDS, PAGE, TONE_WORDS, sendingKeys, sendingRefusal } from "./api";

const LINK_DAYS = 90;
const WHEN: Intl.DateTimeFormatOptions = {
  month: "short",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
};
const when = (iso: string | null): string => formatDate(iso, WHEN) ?? "—";
const opened = (views: number): string =>
  views === 0 ? "Not opened" : views === 1 ? "Opened once" : `Opened ${views} times`;

/** A number above any used before for "send again", without reading them all. */
const nextSend = (): number => Math.floor(Date.now() / 1000);

type Asking = "send" | "remind" | null;

function Deliveries({
  rows,
  onRetry,
  retrying,
}: {
  rows: readonly DocumentDelivery[];
  onRetry: (row: DocumentDelivery) => void;
  retrying: string | null;
}): React.JSX.Element {
  const { compact } = useViewport();
  if (rows.length === 0) return <EmptyState icon="mail" message="Not sent yet." />;
  return (
    <Table aria-label="Emails">
      <TableHeader>
        <TableRow>
          <TableHead>Email</TableHead>
          {compact ? null : <TableHead>To</TableHead>}
          <TableHead>State</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row) => (
          <TableRow key={row.intent_id}>
            <TableCell className="align-top">
              <div className="flex flex-col gap-1">
                <span className="font-medium">
                  {row.purpose === "REMINDER" ? "Reminder" : "Document"}
                </span>
                <span className="text-xs text-text-2">{when(row.created_at)}</span>
                {compact ? (
                  <span className="break-words text-xs text-text-2">
                    {row.recipient_address ?? "—"}
                  </span>
                ) : null}
              </div>
            </TableCell>
            {compact ? null : (
              <TableCell className="break-words align-top">
                {row.recipient_address ?? "—"}
              </TableCell>
            )}
            <TableCell className="align-top">
              <div className="flex flex-col items-start gap-1">
                <Badge
                  tone={
                    row.status === "DEAD"
                      ? "danger"
                      : row.status === "DELIVERED"
                        ? "success"
                        : "neutral"
                  }
                >
                  {DELIVERY_WORDS[row.status]}
                </Badge>
                {row.status === "DELIVERED" ? (
                  <span className="text-xs text-text-2">{opened(row.link_views)}</span>
                ) : null}
                {row.reason ? (
                  <span className="text-sm text-text-2">{documentsOutReason(row.reason)}</span>
                ) : null}
                {row.status === "DEAD" ? (
                  <Button
                    size="compact"
                    pending={retrying === row.intent_id}
                    disabled={retrying !== null && retrying !== row.intent_id}
                    onClick={() => onRetry(row)}
                  >
                    Try again
                  </Button>
                ) : null}
              </div>
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

function Links({
  rows,
  onCopy,
  onRevoke,
  revoking,
}: {
  rows: readonly DocumentLink[];
  onCopy: (url: string) => void;
  onRevoke: (link: DocumentLink) => void;
  revoking: string | null;
}): React.JSX.Element | null {
  const live = rows.filter((link) => link.state === "LIVE");
  if (live.length === 0) return null;
  return (
    <section aria-label="Customer links" className="flex flex-col gap-2">
      <SectionTitle icon="link">Customer links</SectionTitle>
      <ul className="m-0 flex list-none flex-col p-0">
        {live.map((link) => {
          const made = `Made ${when(link.created_at)}`;
          return (
            <li
              key={link.link_id}
              className="flex flex-wrap items-center justify-between gap-3 border-b border-border py-2 last:border-b-0"
            >
              <span className="flex flex-col">
                <span className="text-sm font-medium text-text">{opened(link.views)}</span>
                <span className="text-xs text-text-2">
                  {`${made} · Until ${formatDate(link.expires_at, { dateStyle: "medium" }) ?? "—"}`}
                </span>
              </span>
              <span className="flex gap-2">
                {link.url ? (
                  <Button
                    size="compact"
                    aria-label={`Copy the link ${made.toLowerCase()}`}
                    onClick={() => onCopy(link.url!)}
                  >
                    <Copy aria-hidden="true" />
                    Copy
                  </Button>
                ) : null}
                <Button
                  size="compact"
                  variant="destructive"
                  aria-label={`Turn off the link ${made.toLowerCase()}`}
                  pending={revoking === link.link_id}
                  disabled={revoking !== null && revoking !== link.link_id}
                  onClick={() => onRevoke(link)}
                >
                  Turn off
                </Button>
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function SendDocument({
  header,
  customer,
  item,
}: {
  header: DocumentHeader;
  customer: CommercialContact | null;
  item: OpenItem | null;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const opener = useOpener();
  const [asking, setAsking] = useState<Asking>(null);
  const id = header.header_id;
  const party = header.party_id ?? "";
  const key = sendingKeys.document(tenant, id);
  const deliveries = useQuery({
    queryKey: [...key, "deliveries"],
    staleTime: 0,
    queryFn: ({ signal }) => documentsOutApi.deliveries(id, { signal }),
  });
  const links = useQuery({
    queryKey: [...key, "links"],
    staleTime: 0,
    queryFn: ({ signal }) => documentsOutApi.links({ header_id: id }, { signal }),
  });
  const notices = useQuery({
    queryKey: [...key, "notices"],
    staleTime: 0,
    enabled: header.kind === "INVOICE",
    queryFn: ({ signal }) => documentsOutApi.dunningNotices({ header_id: id }, { signal }),
  });
  const preferences = useQuery({
    queryKey: sendingKeys.preferences(tenant, party),
    enabled: party !== "",
    queryFn: ({ signal }) => documentsOutApi.emailPreferences(party, { signal }),
  });
  const refresh = () => client.invalidateQueries({ queryKey: key });

  const sendAttempt = useAttempt("document_delivery.dispatch");
  const remindAttempt = useAttempt("receivables.reminder.send");
  const retryAttempt = useAttempt("document_delivery.requeue");
  const linkAttempt = useAttempt("commercial.document_link.create");
  const revokeAttempt = useAttempt("commercial.document_link.revoke");

  const rows = deliveries.data?.items ?? [];
  const sentBefore = rows.some((row) => row.purpose !== "REMINDER" && row.status !== "CANCELLED");
  // Fixed when the question is asked, so a retry of it is the same email.
  const [again, setAgain] = useState<number | undefined>(undefined);

  const send = useMutation({
    mutationFn: () => {
      const input = { headerId: id, again };
      return sendAttempt.hold(input, (k) => documentsOutApi.send(input, k));
    },
    onSuccess: async (done) => {
      setAsking(null);
      toast.success(`Queued for ${done.recipient_address}`);
      await refresh();
    },
  });
  const remind = useMutation({
    mutationFn: () => {
      const input = { open_item_id: item!.open_item_id };
      return remindAttempt.hold(input, (k) => documentsOutApi.sendReminder(input, k));
    },
    onSuccess: async (done) => {
      setAsking(null);
      toast.success(done.deduplicated ? "Already reminded today" : "Reminder queued");
      await refresh();
    },
  });
  const retry = useMutation({
    mutationFn: (row: DocumentDelivery) =>
      retryAttempt.hold(row.intent_id, (k) => documentsOutApi.retryDelivery(row.intent_id, k)),
    onSuccess: refresh,
  });
  const copy = async (url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      toast.success("Link copied");
    } catch {
      toast.info("Copy it from the list below");
    }
  };
  const makeLink = useMutation({
    mutationFn: () =>
      linkAttempt.hold(id, (k) => documentsOutApi.createLink({ header_id: id }, LINK_DAYS, k)),
    onSuccess: async (link) => {
      if (link.url) await copy(link.url);
      await refresh();
    },
  });
  const revoke = useMutation({
    mutationFn: (link: DocumentLink) =>
      revokeAttempt.hold(link.link_id, (k) => documentsOutApi.revokeLink(link.link_id, k)),
    onSuccess: async () => {
      toast.success("Link turned off");
      await refresh();
    },
  });

  const name = customer?.name ?? "the customer";
  const number = header.document_number ?? "this document";
  const owed = item?.lifecycle === "OPEN" ? item : null;
  const blocked = preferences.data?.all_blocked === true;
  const noReminders = blocked || preferences.data?.reminders_blocked === true;
  const ask = (what: Exclude<Asking, null>) => {
    send.reset();
    remind.reset();
    setAgain(sentBefore ? nextSend() : undefined);
    opener.remember();
    setAsking(what);
  };
  const failed = [retry, makeLink, revoke].find((action) => action.isError);
  const skipped = (notices.data?.items ?? []).filter((notice) => notice.status === "SKIPPED");
  const acting = asking === "remind" ? remind : send;

  return (
    <div className={PAGE}>
      <PageHeader
        title="Send"
        subtitle={[number, customer?.name].filter(Boolean).join(" · ")}
        actions={
          <>
            <HeaderOverflow
              actions={[
                {
                  icon: Link2,
                  label: "Copy a customer link",
                  disabled: makeLink.isPending,
                  onClick: () => makeLink.mutate(),
                },
                ...(owed
                  ? [
                      {
                        icon: Bell,
                        label: "Send a reminder",
                        disabled: noReminders || !customer?.email,
                        onClick: () => ask("remind"),
                      },
                    ]
                  : []),
              ]}
            />
            <HeaderAction
              icon={Send}
              label={sentBefore ? "Send again" : "Send"}
              primary
              disabled={blocked || !customer?.email || deliveries.isPending}
              onClick={() => ask("send")}
            />
          </>
        }
      />
      <p className="m-0 text-base text-text">
        {customer?.email ? (
          `To ${customer.email}`
        ) : (
          <Link href={`/app/tools/customers/${encodeURIComponent(party)}`}>
            {`Add an email address for ${name}`}
          </Link>
        )}
      </p>
      {blocked ? (
        <p className="m-0 text-sm text-text-2">{`${name} asked not to receive email.`}</p>
      ) : preferences.data?.reminders_blocked ? (
        <p className="m-0 text-sm text-text-2">{`${name} turned payment reminders off.`}</p>
      ) : null}
      {failed ? (
        <InlineError message={sendingRefusal(failed.error, "That did not work. Try again.")} />
      ) : null}
      {deliveries.isError ? (
        <LoadFailed
          message="We couldn’t load the emails."
          onRetry={() => void deliveries.refetch()}
        />
      ) : deliveries.isPending ? (
        <Loading label="Loading emails" />
      ) : (
        <Deliveries
          rows={rows}
          onRetry={(row) => retry.mutate(row)}
          retrying={retry.isPending ? retry.variables.intent_id : null}
        />
      )}
      <Links
        rows={links.data?.items ?? []}
        onCopy={(url) => void copy(url)}
        onRevoke={(link) => revoke.mutate(link)}
        revoking={revoke.isPending ? revoke.variables.link_id : null}
      />
      {skipped.length > 0 ? (
        <section aria-label="Reminders not sent" className="flex flex-col gap-2">
          <SectionTitle icon="bell">Reminders not sent</SectionTitle>
          <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm">
            {skipped.map((notice) => (
              <li key={notice.notice_id} className="flex flex-col">
                <span className="text-text">
                  {`${formatDate(notice.run_date, { dateStyle: "medium" }) ?? notice.run_date} · ${TONE_WORDS[notice.tone]}`}
                </span>
                <span className="text-text-2">{documentsOutReason(notice.skip_reason)}</span>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
      <Dialog
        open={asking !== null}
        onOpenChange={(open) => {
          if (!open && !acting.isPending) setAsking(null);
        }}
      >
        <DialogContent
          title={
            asking === "remind"
              ? "Send a reminder?"
              : sentBefore
                ? `Send ${number} again?`
                : `Send ${number}?`
          }
          description={[
            customer?.email ? `To ${customer.email}` : null,
            asking === "remind" && owed
              ? `${formatAmount(owed.open_amount, owed.currency)} owed`
              : formatAmount(header.gross_total, header.currency),
          ]
            .filter(Boolean)
            .join(" · ")}
          size="sm"
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={acting.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button variant="primary" pending={acting.isPending} onClick={() => acting.mutate()}>
                Send
              </Button>
            </>
          }
        >
          {acting.isError ? (
            <InlineError message={sendingRefusal(acting.error, "It could not be sent.")} />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function SendPage({ headerId }: { headerId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const header = useQuery({
    queryKey: [...sendingKeys.document(tenant, headerId), "header"],
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const contacts = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });
  const issued = header.data?.status === "ISSUED";
  const item = useQuery({
    queryKey: [...workspaceKeys.moneyIn(tenant), "open-item-of", headerId],
    enabled: issued && header.data?.kind === "INVOICE",
    queryFn: ({ signal }) => getOpenItemByHeader(headerId, { signal }),
  });
  const frame = (body: React.ReactNode) => (
    <div className={PAGE}>
      <PageHeader title="Send" />
      {body}
    </div>
  );
  if (header.isError || contacts.isError) {
    return frame(
      <LoadFailed
        message="We couldn’t load this document."
        onRetry={() => void (header.isError ? header : contacts).refetch()}
      />,
    );
  }
  if (header.isPending || contacts.isPending)
    return frame(<Loading label="Loading the document" />);
  if (!header.data || !issued) {
    const href = `/app/money/invoices/${encodeURIComponent(headerId)}`;
    return frame(
      <EmptyState
        icon="document"
        message={header.data ? "Issue it first." : "We couldn’t find that document."}
        action={
          header.data ? (
            <Link
              href={href}
              data-slot="button"
              className={buttonVariants({ variant: "secondary" })}
            >
              Open it
            </Link>
          ) : undefined
        }
      />,
    );
  }
  const customer =
    contacts.data.find((contact) => contact.party_id === header.data?.party_id) ?? null;
  return <SendDocument header={header.data} customer={customer} item={item.data ?? null} />;
}
