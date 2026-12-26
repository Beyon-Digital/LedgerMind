//! Settings → AI → Requests: every call to an AI model, for the owner and
//! external auditors, and a member's own for a member. The list holds no text;
//! opening one reads it, and the server notes who opened somebody else's. From
//! here a record can be reported, the records exported, and the owner sets how
//! long they are kept.

import { useRef, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AI_RECORD_PURPOSES,
  aiRecords,
  type AiRecord,
  type AiRecordFilters,
  type AiRecordPurpose,
  type AiRecordRetention,
} from "@finops/api-client";
import { Download, History } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  Field,
  InlineError,
  Input,
  PaginationLoadMore,
  Select,
  Skeleton,
  Switch,
  Label,
  Textarea,
} from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { useMembers } from "../../lib/done-for-you-hooks";
import { useOpener } from "../../lib/opener";
import { getCapabilityScope } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";
import { saveFile } from "../../lib/save-file";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import type { Member } from "../suite/api";
import { AccessLog } from "./AccessLog";
import {
  answerOf,
  conversationOf,
  dayEnd,
  dayStart,
  instructionsOf,
  PURPOSE_WORDS,
  purposeWords,
  statusWords,
  type Said,
} from "./words";

const ANY = "any";
const PAGE_SIZE = 50;
const REASON_MAX = 500;
const MAX_DAYS = 36_500;

const when = (iso: string): string =>
  formatDate(iso, { dateStyle: "medium", timeStyle: "short" }) ?? iso;

/** Whose a record is. An id is never shown in place of a name. */
function whoseOf(members: readonly Member[], userId: string | null): string {
  if (!userId) return "LedgerMind";
  const member = members.find((candidate) => candidate.user_id === userId);
  return member?.is_you ? "You" : (member?.label ?? "Someone no longer here");
}

const WHO_WORDS: Record<Said["who"], string> = {
  person: "Asked",
  copilot: "Copilot",
  tool: "From the books",
};

function Passage({ label, text }: { label: string; text: string }): React.JSX.Element {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <span className="text-xs font-medium text-text-3">{label}</span>
      <p className="m-0 whitespace-pre-wrap break-words text-sm text-text">{text}</p>
    </div>
  );
}

function RecordDialog({
  record,
  whose,
  onReport,
  onClose,
  onCloseFocus,
}: {
  record: AiRecord;
  whose: string;
  onReport: () => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const text = useQuery({
    queryKey: [...workspaceKeys.aiRecords(tenant), "text", record.id],
    // Read once while it is open and dropped after: each read is logged.
    staleTime: Infinity,
    gcTime: 0,
    refetchOnWindowFocus: false,
    queryFn: ({ signal }) => aiRecords.get(record.id, { signal }),
  });
  const said = text.data ? conversationOf(text.data.request) : [];
  const last = said.map((piece) => piece.who).lastIndexOf("person");
  const asked = last >= 0 ? said[last]! : null;
  const rest = said.filter((_, index) => index !== last);
  const instructions = text.data ? instructionsOf(text.data.request) : "";
  const answer = text.data ? answerOf(text.data.answer) : null;
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        title={`${purposeWords(record)} · ${whose}`}
        description={`${when(record.at)} · ${record.model}`}
        size="lg"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            {isLocalRuntime() ? null : (
              <Button disabled={!text.data} onClick={onReport}>
                Report
              </Button>
            )}
            <DialogClose asChild>
              <Button variant="primary">Close</Button>
            </DialogClose>
          </>
        }
      >
        {text.isError ? (
          <InlineError
            message={`Couldn’t open this request. ${queryError(text.error)}`}
            action={
              <Button size="compact" onClick={() => void text.refetch()}>
                Try again
              </Button>
            }
          />
        ) : text.isPending ? (
          <div role="status" aria-label="Opening the request" className="flex flex-col gap-2">
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-16 w-full" />
          </div>
        ) : (
          <div className="flex flex-col gap-4">
            {asked ? <Passage label="Asked" text={asked.text} /> : null}
            <Passage label={statusWords(record)} text={answer ?? "Nothing was recorded."} />
            {rest.length > 0 ? (
              <Disclosure summary={`Rest of the conversation (${rest.length})`}>
                {rest.map((piece, index) => (
                  <Passage key={index} label={WHO_WORDS[piece.who]} text={piece.text} />
                ))}
              </Disclosure>
            ) : null}
            {instructions ? (
              <Disclosure summary="Instructions sent with it">
                <Passage label="LedgerMind" text={instructions} />
              </Disclosure>
            ) : null}
            <Disclosure summary="Exactly as recorded">
              <pre className="m-0 overflow-x-auto rounded-md bg-surface-2 p-3 text-xs text-text">
                {JSON.stringify({ request: text.data.request, answer: text.data.answer }, null, 2)}
              </pre>
            </Disclosure>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

function ReportDialog({
  record,
  onClose,
  onCloseFocus,
}: {
  record: AiRecord;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const report = useMutation({
    mutationFn: () => aiRecords.report(record.id, reason.trim()),
    meta: { success: "Reported" },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !report.isPending && onClose()}>
      <DialogContent
        title="Report this answer?"
        description="LedgerMind’s operators see your reason and can open the text."
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={report.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={report.isPending}
              onClick={() => {
                setSubmitted(true);
                if (reason.trim()) report.mutate();
              }}
            >
              Report
            </Button>
          </>
        }
      >
        <Field
          label="What is wrong"
          required
          error={submitted && !reason.trim() ? "Say what is wrong." : null}
        >
          {(control) => (
            <Textarea
              {...control}
              value={reason}
              maxLength={REASON_MAX}
              onChange={(event) => setReason(event.target.value)}
            />
          )}
        </Field>
        {report.isError ? <InlineError message={queryError(report.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

const counted = (count: number) => `${count} ${count === 1 ? "request" : "requests"}`;

/** Every part of the export in one file. The server gives 500 at a time. */
function ExportDialog({
  filters,
  scope,
  onClose,
}: {
  filters: AiRecordFilters;
  /** Which requests, in words. */
  scope: string;
  onClose: () => void;
}): React.JSX.Element {
  const [read, setRead] = useState(0);
  const stop = useRef<AbortController | null>(null);
  const run = useMutation({
    mutationFn: async () => {
      const controller = new AbortController();
      stop.current = controller;
      const parts: string[] = [];
      let cursor: string | undefined;
      let count = 0;
      setRead(0);
      do {
        const part = await aiRecords.exportPart(
          { from: filters.from, to: filters.to, user_id: filters.user_id, cursor },
          { signal: controller.signal },
        );
        parts.push(part.text);
        count += part.text.split("\n").filter(Boolean).length;
        setRead(count);
        cursor = part.next_cursor ?? undefined;
      } while (cursor);
      if (count > 0)
        saveFile("ai-requests.ndjson", new Blob(parts, { type: "application/x-ndjson" }));
      return count;
    },
    onSuccess: (count) => count > 0 && onClose(),
  });
  const close = () => {
    stop.current?.abort();
    onClose();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent
        title="Export AI requests?"
        description={`${scope} The file holds everything that was asked and answered, and the export is logged.`}
        footer={
          <>
            <Button onClick={close}>{run.isPending ? "Stop" : "Cancel"}</Button>
            <Button variant="primary" pending={run.isPending} onClick={() => run.mutate()}>
              Export
            </Button>
          </>
        }
      >
        {run.isPending ? (
          <p role="status" className="m-0 text-sm tabular-nums text-text-2">
            {counted(read)}
          </p>
        ) : run.isError ? (
          <InlineError message={`Nothing was saved. ${queryError(run.error)}`} />
        ) : run.isSuccess ? (
          <p role="status" className="m-0 text-sm text-text-2">
            There are no requests to export.
          </p>
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

function RetentionDialog({
  kept,
  onClose,
  onCloseFocus,
}: {
  kept: AiRecordRetention;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [own, setOwn] = useState(kept.own_days !== null);
  const [text, setText] = useState(String(kept.own_days ?? kept.days));
  const [submitted, setSubmitted] = useState(false);
  const days = /^\d{1,5}$/.test(text.trim()) ? Number(text.trim()) : null;
  const error =
    own && (days === null || days < kept.min_days || days > MAX_DAYS)
      ? `Enter ${kept.min_days} to ${MAX_DAYS} days.`
      : null;
  const next = own ? days : kept.platform_days;
  const save = useMutation({
    mutationFn: () => aiRecords.setRetention(own ? days : null),
    meta: { success: "Saved" },
    onSuccess: (saved) => {
      client.setQueryData([...workspaceKeys.aiRecords(tenant), "retention"], saved);
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title="How long requests are kept"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={save.isPending}
              onClick={() => {
                setSubmitted(true);
                if (!error) save.mutate();
              }}
            >
              Save
            </Button>
          </>
        }
      >
        <div className="flex items-center justify-between gap-3">
          <Label htmlFor="own-retention">Set our own period</Label>
          <Switch id="own-retention" checked={own} onCheckedChange={setOwn} />
        </div>
        {own ? (
          <Field label="Days" required error={submitted ? error : null}>
            {(control) => (
              <Input
                {...control}
                inputMode="numeric"
                value={text}
                autoComplete="off"
                onChange={(event) => setText(event.target.value)}
              />
            )}
          </Field>
        ) : (
          <p className="m-0 text-sm text-text-2">{`LedgerMind’s period is ${kept.platform_days} days.`}</p>
        )}
        {next !== null && !error && next < kept.days ? (
          <p role="status" className="m-0 text-sm font-medium text-text">
            {`Requests older than ${next} days are deleted for good.`}
          </p>
        ) : null}
        {save.isError ? <InlineError message={queryError(save.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

type Open =
  | { kind: "record"; record: AiRecord }
  | { kind: "report"; record: AiRecord }
  | { kind: "export" }
  | { kind: "access" }
  | { kind: "retention" };

export function AiRecordsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const opener = useOpener();
  const [person, setPerson] = useState(ANY);
  const [purpose, setPurpose] = useState(ANY);
  const [from, setFrom] = useState<string | null>(null);
  const [to, setTo] = useState<string | null>(null);
  const [open, setOpen] = useState<Open | null>(null);
  const show = (next: Open) => {
    if (next.kind !== "report") opener.remember();
    setOpen(next);
  };

  const filters: AiRecordFilters = {
    ...(person === ANY ? {} : { user_id: person }),
    ...(purpose === ANY ? {} : { purpose: purpose as AiRecordPurpose }),
    ...(from ? { from: dayStart(from) } : {}),
    ...(to ? { to: dayEnd(to) } : {}),
  };
  const filtered = Object.keys(filters).length > 0;
  const backwards = from !== null && to !== null && from > to;
  const list = useInfiniteQuery({
    queryKey: [...workspaceKeys.aiRecords(tenant), "list", filters],
    staleTime: stale.feed,
    enabled: !backwards,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      aiRecords.list({ ...filters, limit: PAGE_SIZE, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const members = useMembers();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
    staleTime: stale.tenants,
  });
  const retention = useQuery({
    queryKey: [...workspaceKeys.aiRecords(tenant), "retention"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => aiRecords.retention({ signal }),
  });
  const people = members.data ?? [];
  const records = list.data?.pages.flatMap((page) => page.items) ?? [];
  const everyone = list.data?.pages[0]?.everyone ?? false;
  const owner = isLocalRuntime() || scope.data?.role === "COMPANY_OWNER";
  const purposes = AI_RECORD_PURPOSES.filter((value) => value !== "copilot_chat");
  const clear = () => {
    setPerson(ANY);
    setPurpose(ANY);
    setFrom(null);
    setTo(null);
  };
  const exportScope = [
    person !== ANY
      ? `${whoseOf(people, person)}.`
      : everyone
        ? "Everybody’s requests."
        : "Your requests.",
    from || to
      ? `${[from && `From ${formatDate(from, { dateStyle: "medium" })}`, to && `to ${formatDate(to, { dateStyle: "medium" })}`].filter(Boolean).join(" ")}.`
      : null,
    // The export takes no purpose, so it must not look as if it did.
    purpose !== ANY ? "Every kind is included." : null,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className="flex w-full max-w-app flex-col gap-4">
      <PageHeader title="AI requests" />
      <div className="flex flex-wrap items-center justify-between gap-3">
        {retention.data ? (
          <p className="m-0 flex flex-wrap items-center gap-2 text-sm text-text-2">
            {`Kept for ${retention.data.days} days`}
            {owner ? (
              <Button size="compact" variant="ghost" onClick={() => show({ kind: "retention" })}>
                Change
              </Button>
            ) : null}
          </p>
        ) : (
          <span />
        )}
        <div className="flex flex-wrap gap-2">
          {owner || scope.data?.role === "EXTERNAL_AUDITOR" ? (
            <Button size="compact" onClick={() => show({ kind: "access" })}>
              <History aria-hidden="true" />
              Who opened them
            </Button>
          ) : null}
          <Button size="compact" disabled={backwards} onClick={() => show({ kind: "export" })}>
            <Download aria-hidden="true" />
            Export
          </Button>
        </div>
      </div>
      <div
        role="group"
        aria-label="Filter the requests"
        className="grid grid-cols-2 gap-3 lg:grid-cols-4"
      >
        {everyone || person !== ANY ? (
          <Field label="Person">
            {(control) => (
              <Select
                {...control}
                value={person}
                onValueChange={setPerson}
                options={[
                  { value: ANY, label: "Everybody" },
                  ...people.map((member) => ({
                    value: member.user_id,
                    label: whoseOf(people, member.user_id),
                  })),
                ]}
              />
            )}
          </Field>
        ) : null}
        <Field label="Kind">
          {(control) => (
            <Select
              {...control}
              value={purpose}
              onValueChange={setPurpose}
              options={[
                { value: ANY, label: "Any" },
                ...purposes.map((value) => ({ value, label: PURPOSE_WORDS[value] })),
              ]}
            />
          )}
        </Field>
        <Field label="From" error={backwards ? "This is after the last day." : null}>
          {(control) => <DatePicker {...control} value={from} onValueChange={setFrom} />}
        </Field>
        <Field label="To">
          {(control) => <DatePicker {...control} value={to} onValueChange={setTo} />}
        </Field>
      </div>
      {backwards ? null : list.isError && records.length === 0 ? (
        <InlineError
          message={`Couldn’t load the AI requests. ${queryError(list.error)}`}
          action={
            <Button size="compact" onClick={() => void list.refetch()}>
              Try again
            </Button>
          }
        />
      ) : list.isPending ? (
        <div role="status" aria-label="Loading AI requests" className="flex flex-col gap-2">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : records.length === 0 ? (
        <EmptyState
          icon={filtered ? "filter" : "ask"}
          message={filtered ? "Nothing matches these filters." : "No AI requests yet."}
          action={
            filtered ? (
              <Button size="compact" onClick={clear}>
                Clear filters
              </Button>
            ) : undefined
          }
        />
      ) : (
        <ul
          aria-label="AI requests"
          className="m-0 flex list-none flex-col border-t border-border p-0"
        >
          {records.map((record) => {
            const whose = whoseOf(people, record.user_id);
            return (
              <li key={record.id} className="border-b border-border">
                <button
                  type="button"
                  aria-label={`${purposeWords(record)}, ${whose}, ${when(record.at)}`}
                  className="flex min-h-11 w-full cursor-pointer items-center justify-between gap-3 border-0 bg-transparent px-0 py-3 text-left text-text"
                  onClick={() => show({ kind: "record", record })}
                >
                  <span className="flex min-w-0 flex-col gap-1">
                    <span className="break-words text-base font-medium">
                      {everyone ? `${purposeWords(record)} · ${whose}` : purposeWords(record)}
                    </span>
                    <span className="break-words text-sm text-text-2">
                      {`${when(record.at)} · ${record.model}`}
                    </span>
                  </span>
                  <Badge
                    className="shrink-0"
                    tone={
                      record.status === "failed" || record.status === "blocked"
                        ? "danger"
                        : "neutral"
                    }
                  >
                    {statusWords(record)}
                  </Badge>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {list.isError && records.length > 0 ? (
        <InlineError message={`Couldn’t load more. ${queryError(list.error)}`} />
      ) : null}
      <PaginationLoadMore
        hasMore={list.hasNextPage}
        pending={list.isFetchingNextPage}
        onLoadMore={() => void list.fetchNextPage()}
        label="Show more"
      />
      {open?.kind === "record" ? (
        <RecordDialog
          record={open.record}
          whose={whoseOf(people, open.record.user_id)}
          onReport={() => show({ kind: "report", record: open.record })}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : open?.kind === "report" ? (
        <ReportDialog
          record={open.record}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : open?.kind === "export" ? (
        <ExportDialog filters={filters} scope={exportScope} onClose={() => setOpen(null)} />
      ) : open?.kind === "access" ? (
        <Dialog open onOpenChange={(next) => !next && setOpen(null)}>
          <DialogContent
            title="Who opened AI requests"
            size="lg"
            onCloseAutoFocus={opener.restore}
            footer={
              <DialogClose asChild>
                <Button variant="primary">Close</Button>
              </DialogClose>
            }
          >
            <AccessLog />
          </DialogContent>
        </Dialog>
      ) : open?.kind === "retention" && retention.data ? (
        <RetentionDialog
          kept={retention.data}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </div>
  );
}
