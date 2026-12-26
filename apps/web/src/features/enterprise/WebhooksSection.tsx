//! Addresses of the workspace's own systems that are told when something
//! happens in the books, and what became of each message.

import { useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MoreHorizontal, Plus } from "@finops/ui/icons";
import {
  DELIVERY_STATE_LABELS,
  enterpriseApi,
  type DeliveryState,
  type Webhook,
  type WebhookDelivery,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Field,
  InlineError,
  Input,
  PaginationLoadMore,
  Select,
  toast,
} from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { useActiveTenant } from "../../lib/ui-hooks";
import { enterpriseKeys, enterpriseMessage } from "./api";
import { Choice, LIST, LoadFailed, Loading, ROW, Section, ShownOnce } from "./parts";

interface EventChoice {
  name: string;
  words: string;
}
const when = (iso: string | null) =>
  formatDate(iso, { dateStyle: "medium", timeStyle: "short" }) ?? "";

/** An address the server will take: https, the usual port, a public name. */
export function addressError(url: string): string | null {
  try {
    const parsed = new URL(url.trim());
    if (parsed.protocol !== "https:") return "The address must start with https://.";
    if (parsed.port) return "Leave out the port. Only the usual one is allowed.";
    if (!parsed.hostname.includes(".")) return "Use an address on the public internet.";
    return null;
  } catch {
    return "Enter the full address, starting with https://.";
  }
}

function WebhookDialog({
  hook,
  events,
  onClose,
  onCloseFocus,
}: {
  hook: Webhook | null;
  events: readonly EventChoice[];
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [url, setUrl] = useState(hook?.url ?? "");
  const [description, setDescription] = useState(hook?.description ?? "");
  const [chosen, setChosen] = useState<string[]>(hook?.events ?? []);
  const [touched, setTouched] = useState(false);
  // The signing secret. Component state only; gone when the dialog closes.
  const [secret, setSecret] = useState<string | null>(null);
  const save = useMutation({
    gcTime: 0,
    mutationFn: async () => {
      if (hook) {
        await enterpriseApi.changeWebhook(hook.id, {
          expected_version: hook.version,
          url: url.trim(),
          description: description.trim(),
          events: chosen,
        });
        toast.success("Webhook saved");
      } else {
        const made = await enterpriseApi.addWebhook({
          url: url.trim(),
          description: description.trim() || null,
          events: chosen,
        });
        setSecret(made.secret);
      }
      await client.invalidateQueries({ queryKey: enterpriseKeys.webhooks(tenant) });
    },
    onSuccess: () => {
      if (hook) onClose();
    },
  });
  const problem = addressError(url);
  const busy = save.isPending;
  const submit = () => {
    setTouched(true);
    if (!problem && chosen.length > 0) save.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => (!open && !busy ? onClose() : undefined)}>
      <DialogContent
        title={secret ? "Signing secret" : hook ? "Edit webhook" : "New webhook"}
        onCloseAutoFocus={onCloseFocus}
        footer={
          secret ? undefined : (
            <>
              <DialogClose asChild>
                <Button disabled={busy}>Cancel</Button>
              </DialogClose>
              <Button variant="primary" pending={busy} onClick={submit}>
                {hook ? "Save" : "Add webhook"}
              </Button>
            </>
          )
        }
      >
        {secret ? (
          <ShownOnce label="Signing secret" value={secret} />
        ) : (
          <form
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <Field label="Address" required error={touched ? problem : null}>
              {(control) => (
                <Input
                  {...control}
                  type="url"
                  value={url}
                  placeholder="https://example.com/ledgermind"
                  autoComplete="off"
                  disabled={busy}
                  onChange={(event) => setUrl(event.target.value)}
                />
              )}
            </Field>
            <Field label="Description">
              {(control) => (
                <Input
                  {...control}
                  value={description}
                  maxLength={200}
                  autoComplete="off"
                  disabled={busy}
                  onChange={(event) => setDescription(event.target.value)}
                />
              )}
            </Field>
            <fieldset className="m-0 min-w-0 border-0 p-0">
              <legend className="p-0 text-sm font-medium text-text">Tell it when</legend>
              <div className="flex flex-col">
                {events.map((event) => (
                  <Choice
                    key={event.name}
                    label={event.words}
                    checked={chosen.includes(event.name)}
                    disabled={busy}
                    onChange={(checked) =>
                      setChosen((prev) =>
                        checked
                          ? [...prev, event.name]
                          : prev.filter((held) => held !== event.name),
                      )
                    }
                  />
                ))}
              </div>
            </fieldset>
            {touched && chosen.length === 0 ? (
              <InlineError message="Choose at least one thing to be told about." />
            ) : null}
            {save.error ? <InlineError message={enterpriseMessage(save.error)} /> : null}
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

function RemoveDialog({
  hook,
  onClose,
  onCloseFocus,
}: {
  hook: Webhook;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const remove = useMutation({
    meta: { success: "Webhook removed" },
    mutationFn: async () => {
      await enterpriseApi.removeWebhook(hook.id);
      await client.invalidateQueries({ queryKey: enterpriseKeys.webhooks(tenant) });
    },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => (!open && !remove.isPending ? onClose() : undefined)}>
      <DialogContent
        title="Remove this webhook?"
        description={`${hook.url} is told nothing more, and its signing secret is erased.`}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={remove.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              pending={remove.isPending}
              onClick={() => remove.mutate()}
            >
              Remove
            </Button>
          </>
        }
      >
        {remove.error ? <InlineError message={enterpriseMessage(remove.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// what became of each message
// ---------------------------------------------------------------------------

/** Why an attempt failed, or that it got through. */
function outcome(status: number | null, error: string | null): string {
  if (error) return error.charAt(0).toUpperCase() + error.slice(1);
  return status === null ? "No answer" : `Answered ${status}`;
}

function DeliveryDialog({
  delivery,
  words,
  onClose,
  onCloseFocus,
}: {
  delivery: WebhookDelivery;
  words: string;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const query = useQuery({
    queryKey: [...enterpriseKeys.deliveries(tenant), "one", delivery.id],
    queryFn: ({ signal }) => enterpriseApi.delivery(delivery.id, { signal }),
    retry: false,
  });
  const state = query.data?.state ?? delivery.state;
  const resend = useMutation({
    meta: { success: "Sending again" },
    mutationFn: async () => {
      await enterpriseApi.resendDelivery(delivery.id);
      await client.invalidateQueries({ queryKey: enterpriseKeys.deliveries(tenant) });
      void client.invalidateQueries({ queryKey: enterpriseKeys.webhooks(tenant) });
    },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => (!open && !resend.isPending ? onClose() : undefined)}>
      <DialogContent
        title={words}
        description={`${DELIVERY_STATE_LABELS[state]} · ${delivery.url}`}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={resend.isPending}>Close</Button>
            </DialogClose>
            {state === "dead" ? (
              <Button variant="primary" pending={resend.isPending} onClick={() => resend.mutate()}>
                Send again
              </Button>
            ) : null}
          </>
        }
      >
        {query.isPending ? (
          <Loading label="Loading the attempts" />
        ) : !query.data ? (
          <LoadFailed what="the attempts" onRetry={() => void query.refetch()} />
        ) : query.data.log.length === 0 ? (
          <p className="text-sm text-text-2">Not tried yet</p>
        ) : (
          <ol aria-label="Attempts" className={LIST}>
            {query.data.log.map((attempt) => (
              <li key={attempt.at} className="flex flex-col gap-1 py-2">
                <span className="text-sm text-text">{outcome(attempt.status, attempt.error)}</span>
                <span className="text-xs tabular-nums text-text-3">
                  {when(attempt.at)} · {attempt.took_ms} ms
                </span>
              </li>
            ))}
          </ol>
        )}
        {state === "pending" && query.data?.next_attempt_at ? (
          <p className="text-sm text-text-2">Next try {when(query.data.next_attempt_at)}</p>
        ) : null}
        {resend.error ? <InlineError message={enterpriseMessage(resend.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

const ANY = "any";
const PAGE = 25;

function Deliveries({
  hooks,
  events,
}: {
  hooks: readonly Webhook[];
  events: readonly EventChoice[];
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const opener = useOpener();
  const [hook, setHook] = useState(ANY);
  const [state, setState] = useState(ANY);
  const [open, setOpen] = useState<WebhookDelivery | null>(null);
  const filter = {
    ...(hook === ANY ? {} : { webhook_id: hook }),
    ...(state === ANY ? {} : { state: state as DeliveryState }),
  };
  const query = useInfiniteQuery({
    queryKey: [...enterpriseKeys.deliveries(tenant), "list", filter],
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      enterpriseApi.deliveries({ ...filter, limit: PAGE, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor,
    retry: false,
  });
  const rows = query.data?.pages.flatMap((page) => page.items) ?? [];
  const words = (name: string) =>
    name === "webhook.test" ? "Test message" : (events.find((e) => e.name === name)?.words ?? name);
  return (
    <Section title="Messages sent" icon="send">
      <div role="group" aria-label="Filter the messages" className="grid grid-cols-2 gap-3">
        <Field label="Address">
          {(control) => (
            <Select
              id={control.id}
              value={hook}
              onValueChange={setHook}
              options={[
                { value: ANY, label: "Any" },
                ...hooks.map((h) => ({ value: h.id, label: h.description || h.url })),
              ]}
            />
          )}
        </Field>
        <Field label="Status">
          {(control) => (
            <Select
              id={control.id}
              value={state}
              onValueChange={setState}
              options={[
                { value: ANY, label: "Any" },
                ...Object.entries(DELIVERY_STATE_LABELS).map(([value, label]) => ({
                  value,
                  label,
                })),
              ]}
            />
          )}
        </Field>
      </div>
      {query.isPending ? (
        <Loading label="Loading messages" />
      ) : !query.data ? (
        <LoadFailed what="the messages" onRetry={() => void query.refetch()} />
      ) : rows.length === 0 ? (
        <p className="text-sm text-text-2">
          {hook === ANY && state === ANY ? "None yet" : "None match"}
        </p>
      ) : (
        <ul aria-label="Messages sent" className={LIST}>
          {rows.map((row) => (
            <li key={row.id}>
              <button
                type="button"
                className="flex min-h-11 w-full cursor-pointer items-center justify-between gap-3 border-0 bg-transparent px-0 py-3 text-left text-text"
                onClick={() => {
                  opener.remember();
                  setOpen(row);
                }}
              >
                <span className="flex min-w-0 flex-col gap-1">
                  <span className="break-words text-base font-medium">{words(row.event)}</span>
                  <span className="break-words text-sm text-text-2">
                    {when(row.created_at)}
                    {row.state === "dead" || (row.state === "pending" && row.attempts > 0)
                      ? ` · ${outcome(row.last_status, row.last_error)}`
                      : ""}
                  </span>
                </span>
                <Badge
                  className="shrink-0"
                  tone={
                    row.state === "dead"
                      ? "danger"
                      : row.state === "delivered"
                        ? "success"
                        : "neutral"
                  }
                >
                  {DELIVERY_STATE_LABELS[row.state]}
                </Badge>
              </button>
            </li>
          ))}
        </ul>
      )}
      <PaginationLoadMore
        hasMore={query.hasNextPage}
        pending={query.isFetchingNextPage}
        onLoadMore={() => void query.fetchNextPage()}
        label="Show more"
      />
      {open ? (
        <DeliveryDialog
          delivery={open}
          words={words(open.event)}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </Section>
  );
}

export function WebhooksSection(): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const opener = useOpener();
  const [open, setOpen] = useState<
    { kind: "edit"; hook: Webhook | null } | { kind: "remove"; hook: Webhook } | null
  >(null);
  const query = useQuery({
    queryKey: enterpriseKeys.webhooks(tenant),
    queryFn: ({ signal }) => enterpriseApi.webhooks({ signal }),
    retry: false,
  });
  const act = useMutation({
    mutationFn: async ({ hook, action }: { hook: Webhook; action: "test" | "pause" }) => {
      if (action === "test") {
        await enterpriseApi.testWebhook(hook.id);
        toast.success("Test message queued");
      } else {
        const paused = hook.status === "active";
        await enterpriseApi.changeWebhook(hook.id, { expected_version: hook.version, paused });
        toast.success(paused ? "Webhook paused" : "Webhook resumed");
      }
      await Promise.all([
        client.invalidateQueries({ queryKey: enterpriseKeys.webhooks(tenant) }),
        client.invalidateQueries({ queryKey: enterpriseKeys.deliveries(tenant) }),
      ]);
    },
  });
  const show = (next: NonNullable<typeof open>) => {
    opener.remember();
    setOpen(next);
  };
  const hooks = query.data?.items ?? [];
  const events = query.data?.events ?? [];
  return (
    <>
      <Section
        title="Webhooks"
        icon="automation"
        action={
          <Button disabled={!query.data} onClick={() => show({ kind: "edit", hook: null })}>
            <Plus aria-hidden="true" />
            New webhook
          </Button>
        }
      >
        {query.isPending ? (
          <Loading label="Loading webhooks" />
        ) : !query.data ? (
          <LoadFailed what="your webhooks" onRetry={() => void query.refetch()} />
        ) : hooks.length === 0 ? (
          <p className="text-sm text-text-2">None yet</p>
        ) : (
          <ul aria-label="Webhooks" className={LIST}>
            {hooks.map((hook) => (
              <li key={hook.id} className={ROW}>
                <div className="flex min-w-0 grow basis-1/2 flex-col gap-1">
                  <span className="flex flex-wrap items-center gap-2 text-base font-medium text-text">
                    <span className="min-w-0 break-all">{hook.description || hook.url}</span>
                    <Badge tone={hook.status === "active" ? "success" : "neutral"}>
                      {hook.status === "active" ? "On" : "Paused"}
                    </Badge>
                    {hook.undelivered > 0 ? (
                      <Badge tone="danger">{hook.undelivered} not delivered</Badge>
                    ) : null}
                  </span>
                  {hook.description ? (
                    <span className="break-all text-sm text-text-2">{hook.url}</span>
                  ) : null}
                  <span className="text-sm text-text-3">
                    {hook.events
                      .map((name) => events.find((e) => e.name === name)?.words ?? name)
                      .join(" · ")}
                  </span>
                </div>
                <div className="flex items-center gap-2">
                  <Button
                    size="compact"
                    aria-label={`Edit ${hook.description || hook.url}`}
                    onClick={() => show({ kind: "edit", hook })}
                  >
                    Edit
                  </Button>
                  <DropdownMenu>
                    <DropdownMenuTrigger asChild>
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label={`More for ${hook.description || hook.url}`}
                      >
                        <MoreHorizontal aria-hidden="true" />
                      </Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      {hook.status === "active" ? (
                        <DropdownMenuItem onSelect={() => act.mutate({ hook, action: "test" })}>
                          Send a test
                        </DropdownMenuItem>
                      ) : null}
                      <DropdownMenuItem onSelect={() => act.mutate({ hook, action: "pause" })}>
                        {hook.status === "active" ? "Pause" : "Resume"}
                      </DropdownMenuItem>
                      <DropdownMenuItem onSelect={() => show({ kind: "remove", hook })}>
                        Remove
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>
              </li>
            ))}
          </ul>
        )}
        {act.error ? <InlineError message={enterpriseMessage(act.error)} /> : null}
        {open?.kind === "edit" ? (
          <WebhookDialog
            hook={open.hook}
            events={events}
            onClose={() => setOpen(null)}
            onCloseFocus={opener.restore}
          />
        ) : open?.kind === "remove" ? (
          <RemoveDialog
            hook={open.hook}
            onClose={() => setOpen(null)}
            onCloseFocus={opener.restore}
          />
        ) : null}
      </Section>
      {hooks.length > 0 ? <Deliveries hooks={hooks} events={events} /> : null}
    </>
  );
}
