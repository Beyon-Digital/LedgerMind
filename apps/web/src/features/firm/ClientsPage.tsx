//! `/app/firm`: the clients of the firm a person works in, for the firm's own
//! people. A partner or manager sees every attached client; staff see the ones
//! they are on. Each row is what the worker last read of the client: counts,
//! totals and states, never a record. Opening a client the caller has a role
//! in switches to its workspace.
//!
//! Expression brief
//! - Context: a firm's staff checking many clients, many times a day.
//! - Personality: steady, exact, quick.
//! - Baseline: low. A dense working table.
//! - Peaks: the client's name (what you open) and the one primary action, Add
//!   client. In the empty state, Create a firm.
//! - Quiet zones: every figure, the filters, the dialogs. Money never moves.
//! - Levers: weight and position for the name; the accent only on the primary
//!   action; status always in words.
//! - Guardrails: header actions are the app's own icon buttons, each with a
//!   name; rows are
//!   reached and opened from the keyboard; the table scrolls sideways in its
//!   own box instead of wrapping a figure.

import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CLIENT_STATUS_LABELS,
  clientStatuses,
  firmApi,
  formatAmount,
  type Firm,
  type FirmClient,
  type FirmClientStatus,
  type FirmClientSummary,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Building2, Check, ChevronDown, Files, Inbox, Plus, Star, Users } from "@finops/ui/icons";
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
  EmptyState,
  Field,
  InlineError,
  Input,
  Select,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  type TableSort,
} from "@finops/ui/primitives";

import { HeaderAction, HeaderOverflow } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { accountingApi } from "../../lib/accounting-api";
import { selectWorkspace } from "../../lib/active-workspace";
import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { isLocalRuntime } from "../../lib/runtime-config";
import {
  orderWorkspaces,
  pinnedWorkspaces,
  recordOpened,
  togglePinned,
  workspaceLabel,
} from "../../lib/workspace-order";
import { IMPORTS_HREF } from "../migration/api";
import { roleLabel } from "../settings/team-roles";
import {
  EXPIRY_OPTIONS,
  chooseFirm,
  clientLinkUrl,
  firmErrorMessage,
  firmKeys,
  useFirmContext,
} from "./api";
import { OpenLinks } from "./OpenLinks";
import { OneTimeLink } from "./parts";

const TITLE = "Clients";
const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";
const ALL = "ALL";
const STATUSES: readonly FirmClientStatus[] = ["NEEDS_YOU", "OVERDUE", "UP_TO_DATE"];
const STATUS_TONES = { NEEDS_YOU: "neutral", OVERDUE: "danger", UP_TO_DATE: "success" } as const;

/** The worker reads each client many times a day, so the year is left out. */
const AS_OF: Intl.DateTimeFormatOptions = {
  month: "short",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
};
/** Long headings wrap, so the overdue figures are on screen beside the names. */
const WRAPS = "whitespace-normal";

type SortKey = "name" | "needs_you";
interface Sort {
  key: SortKey;
  direction: Exclude<TableSort, "none">;
}

export const clientPeopleHref = (tenantId: string): string =>
  `/app/firm/clients/${encodeURIComponent(tenantId)}`;

/** How far the client's books are closed, in words. The server sends
 * `CLOSED_TO:<date>`, or a state name. */
function booksWords(state: string | null): string | null {
  if (!state) return null;
  const day = /^(?:CLOSED_TO:)?(\d{4}-\d{2}-\d{2})$/.exec(state)?.[1];
  const closedTo = day ? formatDate(day, { dateStyle: "medium" }) : null;
  if (closedTo) return `Closed to ${closedTo}`;
  const words = state.toLowerCase().replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : null;
}

function None(): React.JSX.Element {
  return (
    <>
      <span aria-hidden="true" className="text-text-3">
        —
      </span>
      <span className="sr-only">None</span>
    </>
  );
}

/** What is overdue on one side, a total for each currency (never added
 * together) and how many records make them up. Exact money text. */
function Overdue({
  summary,
  side,
}: {
  summary: FirmClientSummary;
  side: "receivables" | "payables";
}): React.JSX.Element {
  const count = summary[`${side}_overdue_count`];
  if (count <= 0) return <None />;
  const noun = side === "receivables" ? "invoice" : "bill";
  const totals = (summary.by_currency ?? [])
    .filter((entry) => entry[`${side}_overdue_count`] > 0)
    .map((entry) => ({ currency: entry.currency, total: entry[`${side}_overdue_total`] }));
  // A summary read before the server split them has the one total.
  const shown = totals.length
    ? totals
    : [{ currency: summary.currency, total: summary[`${side}_overdue_total`] }];
  return (
    <>
      {shown.map(({ currency, total }) => (
        <span key={currency ?? ""} className="block">
          {formatAmount(total, currency)}
        </span>
      ))}
      <span className="block text-xs text-text-3">{`${count} ${noun}${count === 1 ? "" : "s"}`}</span>
    </>
  );
}

// ---------------------------------------------------------------------------
// someone in no firm
// ---------------------------------------------------------------------------

function CreateFirmForm({ onCreated }: { onCreated: () => void }): React.JSX.Element {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const create = useMutation({
    mutationFn: () => firmApi.createFirm(name.trim()),
    onSuccess: (created) => {
      queryClient.setQueryData<Firm[]>(firmKeys.firms(), (firms = []) => [
        ...firms,
        { ...created, clients: 0 },
      ]);
      chooseFirm(created.id);
      void queryClient.invalidateQueries({ queryKey: firmKeys.firms() });
      onCreated();
    },
  });
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (name.trim() && !create.isPending) create.mutate();
      }}
    >
      <Field label="Name">
        {({ id, ...aria }) => (
          <Input
            {...aria}
            id={id}
            value={name}
            maxLength={120}
            autoComplete="organization"
            onChange={(event) => setName(event.target.value)}
          />
        )}
      </Field>
      {create.isError ? <InlineError message={firmErrorMessage(create.error, "create")} /> : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button type="submit" variant="primary" pending={create.isPending} disabled={!name.trim()}>
          Create
        </Button>
      </div>
    </form>
  );
}

function NoFirm(): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const opener = useOpener();
  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      <EmptyState
        icon="group"
        message="You are not in a firm yet."
        action={
          <Button
            variant="primary"
            onClick={() => {
              opener.remember();
              setOpen(true);
            }}
          >
            <Plus aria-hidden="true" />
            Create a firm
          </Button>
        }
      />
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent title="Create a firm" size="sm" onCloseAutoFocus={opener.restore}>
          <CreateFirmForm onCreated={() => setOpen(false)} />
        </DialogContent>
      </Dialog>
    </div>
  );
}

// ---------------------------------------------------------------------------
// add client
// ---------------------------------------------------------------------------

function ClientLinkForm({ firm }: { firm: Firm }): React.JSX.Element {
  const queryClient = useQueryClient();
  const [client, setClient] = useState("");
  const [ttl, setTtl] = useState("72");
  // The one-time address. Component state only; gone when the dialog closes.
  const [url, setUrl] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: () =>
      firmApi.createLink(firm.id, {
        kind: "CLIENT",
        ttl_hours: Number(ttl),
        // The open links are told apart by it.
        ...(client.trim() ? { note: client.trim() } : {}),
      }),
    onSuccess: ({ token }) => {
      setUrl(clientLinkUrl(token));
      void queryClient.invalidateQueries({ queryKey: firmKeys.links(firm.id) });
    },
  });
  if (url) return <OneTimeLink label="Client link" url={url} />;
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (!create.isPending) create.mutate();
      }}
    >
      <Field label="Client">
        {({ id, invalid, ...aria }) => (
          <Input
            {...aria}
            id={id}
            invalid={invalid}
            value={client}
            maxLength={200}
            placeholder="Optional"
            autoComplete="off"
            disabled={create.isPending}
            onChange={(event) => setClient(event.target.value)}
          />
        )}
      </Field>
      <Field label="Link expires">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={ttl}
            onValueChange={setTtl}
            options={EXPIRY_OPTIONS}
            disabled={create.isPending}
          />
        )}
      </Field>
      {create.isError ? <InlineError message={firmErrorMessage(create.error, "link")} /> : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button type="submit" variant="primary" pending={create.isPending}>
          Create link
        </Button>
      </div>
    </form>
  );
}

function OwnWorkspaceForm({
  firm,
  workspaces,
  onAttached,
}: {
  firm: Firm;
  workspaces: ReadonlyArray<{ value: string; label: string }>;
  onAttached: (tenantId: string) => void;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [tenant, setTenant] = useState<string | null>(
    workspaces.length === 1 ? (workspaces[0]?.value ?? null) : null,
  );
  const attach = useMutation({
    mutationFn: (tenantId: string) => firmApi.attachOwn(firm.id, tenantId),
    onSuccess: async (_done, tenantId) => {
      await queryClient.invalidateQueries({ queryKey: firmKeys.clients(firm.id) });
      void queryClient.invalidateQueries({ queryKey: firmKeys.firms() });
      onAttached(tenantId);
    },
  });
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (tenant && !attach.isPending) attach.mutate(tenant);
      }}
    >
      <Field label="Workspace">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={tenant}
            onValueChange={setTenant}
            options={workspaces}
            disabled={attach.isPending}
          />
        )}
      </Field>
      {attach.isError ? <InlineError message={firmErrorMessage(attach.error, "attach")} /> : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button type="submit" variant="primary" pending={attach.isPending} disabled={!tenant}>
          Attach
        </Button>
      </div>
    </form>
  );
}

/** Opens the client's workspace at the import of its books. */
export function importBooksOf(tenantId: string): void {
  recordOpened(tenantId);
  selectWorkspace(tenantId);
  navigate(IMPORTS_HREF);
}

/** A link for the client's owner, or a workspace the caller owns themself. The
 * second way is offered only when there is such a workspace. */
function AddClient({
  firm,
  clients,
  onDone,
}: {
  firm: Firm;
  clients: readonly FirmClient[];
  onDone: () => void;
}): React.JSX.Element {
  /** The workspace just added: the next thing is usually its old books. */
  const [attached, setAttached] = useState<string | null>(null);
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const own = useMemo(() => {
    const attached = new Set(clients.map((client) => client.tenant_id));
    return (tenants.data?.tenant_mappings ?? [])
      .filter(
        (mapping) =>
          mapping.role === "COMPANY_OWNER" && !mapping.firm && !attached.has(mapping.tenant_id),
      )
      .map((mapping) => ({ value: mapping.tenant_id, label: workspaceLabel(mapping) }))
      .sort((a, b) => a.label.localeCompare(b.label));
  }, [tenants.data, clients]);

  if (attached)
    return (
      <div className="flex flex-col gap-4">
        <p role="status" className="text-sm text-text">
          {clients.find((client) => client.tenant_id === attached)?.name ?? "The workspace"} is a
          client now.
        </p>
        <div className="flex justify-end gap-2">
          <Button onClick={() => importBooksOf(attached)}>Import their books</Button>
          {/* The button that was pressed is gone, so focus needs a place. */}
          <Button variant="primary" autoFocus onClick={onDone}>
            Done
          </Button>
        </div>
      </div>
    );

  const link = (
    <div className="flex flex-col gap-6">
      <ClientLinkForm firm={firm} />
      <OpenLinks firm={firm} kind="CLIENT" />
    </div>
  );
  if (own.length === 0) return link;
  return (
    <Tabs defaultValue="link" className="flex flex-col gap-4">
      <TabsList aria-label="How to add">
        <TabsTrigger value="link">Link</TabsTrigger>
        <TabsTrigger value="own">Your workspace</TabsTrigger>
      </TabsList>
      <TabsContent value="link">{link}</TabsContent>
      <TabsContent value="own">
        <OwnWorkspaceForm firm={firm} workspaces={own} onAttached={setAttached} />
      </TabsContent>
    </Tabs>
  );
}

// ---------------------------------------------------------------------------
// the list
// ---------------------------------------------------------------------------

function FirmSwitch({ firms, firm }: { firms: readonly Firm[]; firm: Firm }): React.JSX.Element {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="compact"
          aria-label={`Firm: ${firm.name}`}
          title="Switch firm"
        >
          <Building2 aria-hidden="true" />
          <span className="hidden max-w-sm truncate lg:inline">{firm.name}</span>
          {/* A phone's header has room for the picture alone. */}
          <ChevronDown aria-hidden="true" className="hidden sm:block" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" aria-label="Firms">
        {firms.map((other) => (
          <DropdownMenuItem
            key={other.id}
            icon={other.id === firm.id ? <Check /> : <Building2 />}
            shortcut={other.id === firm.id ? "Current" : undefined}
            onSelect={() => chooseFirm(other.id)}
          >
            {other.name}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** A client the worker has not read yet. */
function NoSummary(): React.JSX.Element {
  return <span className="text-sm text-text-3">No summary yet</span>;
}

/** The client's state in words and when it was read. */
function StatusWords({ summary }: { summary: FirmClientSummary }): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex flex-wrap gap-1">
        {clientStatuses(summary).map((status) => (
          <Badge key={status} tone={STATUS_TONES[status]}>
            {CLIENT_STATUS_LABELS[status]}
          </Badge>
        ))}
      </div>
      <span className="whitespace-nowrap text-xs text-text-3">
        {`As of ${formatDate(summary.refreshed_at, AS_OF) ?? "—"}`}
      </span>
    </div>
  );
}

function ClientRow({
  client,
  pinned,
  compact,
  canManage,
  onOpen,
  onPin,
}: {
  client: FirmClient;
  pinned: boolean;
  /** A phone: the status sits under the name, in view without scrolling. */
  compact: boolean;
  canManage: boolean;
  onOpen: () => void;
  onPin: () => void;
}): React.JSX.Element {
  const { summary } = client;
  const opens = client.your_role !== null || canManage;
  return (
    <TableRow>
      <TableCell>
        <div className="flex items-center gap-1">
          <Button
            variant="ghost"
            size="icon"
            aria-pressed={pinned}
            aria-label={pinned ? `Unpin ${client.name}` : `Pin ${client.name}`}
            title={pinned ? "Unpin" : "Pin"}
            onClick={onPin}
          >
            <Star aria-hidden="true" className={pinned ? "text-accent" : "text-text-3"} />
          </Button>
          <div className="flex min-w-0 flex-col">
            {opens ? (
              <Button
                variant="ghost"
                className="h-auto min-h-8 shrink justify-start whitespace-normal px-2 py-1 text-left pointer-coarse:h-auto pointer-coarse:min-h-11"
                onClick={onOpen}
              >
                {/* On its own element: the legacy `button` rule sets the
                    button's own font and would win. */}
                <span className="text-base font-semibold">{client.name}</span>
              </Button>
            ) : (
              <span className="px-2 text-base font-semibold">{client.name}</span>
            )}
            {client.your_role ? (
              <span className="px-2 text-xs text-text-2">{roleLabel(client.your_role)}</span>
            ) : null}
            {compact ? (
              <div className="px-2 pt-1">
                {summary ? <StatusWords summary={summary} /> : <NoSummary />}
              </div>
            ) : null}
          </div>
        </div>
      </TableCell>
      <TableCell numeric>
        {canManage ? (
          <Button
            variant="ghost"
            size="compact"
            aria-label={`${client.people} ${client.people === 1 ? "person" : "people"} on ${client.name}`}
            title="People"
            onClick={() => navigate(clientPeopleHref(client.tenant_id))}
          >
            <Users aria-hidden="true" />
            {client.people}
          </Button>
        ) : (
          client.people
        )}
      </TableCell>
      {summary ? (
        <>
          {compact ? null : (
            <TableCell>
              <StatusWords summary={summary} />
            </TableCell>
          )}
          <TableCell numeric className={summary.needs_you > 0 ? "font-semibold" : "text-text-3"}>
            {summary.needs_you}
          </TableCell>
          <TableCell
            numeric
            className={summary.bank_lines_to_review > 0 ? undefined : "text-text-3"}
          >
            {summary.bank_lines_to_review}
          </TableCell>
          <TableCell numeric>
            <Overdue summary={summary} side="receivables" />
          </TableCell>
          <TableCell numeric>
            <Overdue summary={summary} side="payables" />
          </TableCell>
          <TableCell>{booksWords(summary.close_state) ?? <None />}</TableCell>
        </>
      ) : (
        <TableCell colSpan={compact ? 5 : 6}>{compact ? null : <NoSummary />}</TableCell>
      )}
    </TableRow>
  );
}

function FirmClients({ firms, firm }: { firms: readonly Firm[]; firm: Firm }): React.JSX.Element {
  const queryClient = useQueryClient();
  const clients = useQuery({
    queryKey: firmKeys.clients(firm.id),
    queryFn: ({ signal }) => firmApi.clients(firm.id, { signal }),
  });
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState<FirmClientStatus | typeof ALL>(ALL);
  const [sort, setSort] = useState<Sort>({ key: "name", direction: "ascending" });
  const [pinned, setPinned] = useState(pinnedWorkspaces);
  const [adding, setAdding] = useState(false);
  const { compact } = useViewport();
  const opener = useOpener();
  const add = () => {
    opener.remember();
    setAdding(true);
  };
  const canManage = firm.firm_role !== "STAFF";
  const all = useMemo(() => clients.data ?? [], [clients.data]);

  const counts = useMemo(() => {
    const tally: Record<FirmClientStatus, number> = { NEEDS_YOU: 0, OVERDUE: 0, UP_TO_DATE: 0 };
    for (const client of all) for (const held of clientStatuses(client.summary)) tally[held] += 1;
    return tally;
  }, [all]);

  const rows = useMemo(() => {
    // The switcher's own rule decides what a search keeps.
    const kept = new Set(
      orderWorkspaces(
        all.map((client) => ({ tenant_id: client.tenant_id, name: client.name })),
        { query: search },
      ).map((mapping) => mapping.tenant_id),
    );
    const flip = sort.direction === "ascending" ? 1 : -1;
    const byName = (a: FirmClient, b: FirmClient) => a.name.localeCompare(b.name);
    const compare = (a: FirmClient, b: FirmClient): number => {
      const pin = Number(pinned.includes(b.tenant_id)) - Number(pinned.includes(a.tenant_id));
      if (pin !== 0) return pin;
      if (sort.key === "name") return flip * byName(a, b);
      // A client nothing is known about goes last either way.
      if (!a.summary || !b.summary) return Number(!a.summary) - Number(!b.summary) || byName(a, b);
      return flip * (a.summary.needs_you - b.summary.needs_you) || byName(a, b);
    };
    return all
      .filter((client) => kept.has(client.tenant_id))
      .filter((client) => status === ALL || clientStatuses(client.summary).includes(status))
      .sort(compare);
  }, [all, search, status, sort, pinned]);

  const sortBy = (key: SortKey) =>
    setSort((current) =>
      current.key === key
        ? { key, direction: current.direction === "ascending" ? "descending" : "ascending" }
        : // Names read A to Z first; what needs a person, most first.
          { key, direction: key === "name" ? "ascending" : "descending" },
    );
  const sortOf = (key: SortKey): TableSort => (sort.key === key ? sort.direction : "none");

  const open = (client: FirmClient) => {
    if (client.your_role === null) {
      navigate(clientPeopleHref(client.tenant_id));
      return;
    }
    recordOpened(client.tenant_id);
    selectWorkspace(client.tenant_id);
    // The membership may be newer than the list the switcher last read.
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
    navigate("/app/home");
  };

  const actions = (
    <>
      {firms.length > 1 ? <FirmSwitch firms={firms} firm={firm} /> : null}
      <HeaderAction icon={Inbox} label="Firm inbox" href="/app/firm/inbox" />
      <HeaderOverflow
        actions={[
          { icon: Files, label: "Templates", href: "/app/firm/templates" },
          ...(firm.firm_role === "PARTNER"
            ? [{ icon: Users, label: "Team", href: "/app/firm/team" }]
            : []),
        ]}
      />
      {canManage ? <HeaderAction icon={Plus} label="Add client" primary onClick={add} /> : null}
    </>
  );

  const body = clients.isPending ? (
    <div role="status" aria-label="Loading clients" className="flex flex-col gap-2">
      <Skeleton className="h-12 w-full" />
      <Skeleton className="h-12 w-full" />
      <Skeleton className="h-12 w-full" />
    </div>
  ) : clients.isError ? (
    <InlineError
      message="We couldn’t load the clients."
      action={
        <Button size="compact" onClick={() => void clients.refetch()}>
          Try again
        </Button>
      }
    />
  ) : all.length === 0 ? (
    canManage ? (
      <EmptyState
        icon="customers"
        message="No clients yet."
        action={
          <Button variant="primary" onClick={add}>
            <Plus aria-hidden="true" />
            Add client
          </Button>
        }
      />
    ) : (
      <EmptyState icon="customers" message="No clients are assigned to you." />
    )
  ) : rows.length === 0 ? (
    <EmptyState icon="search" message="No matches." />
  ) : (
    <Table aria-label={TITLE}>
      <TableHeader>
        <TableRow>
          <TableHead sort={sortOf("name")} onSort={() => sortBy("name")}>
            Client
          </TableHead>
          <TableHead numeric>People</TableHead>
          {compact ? null : <TableHead>Status</TableHead>}
          <TableHead numeric sort={sortOf("needs_you")} onSort={() => sortBy("needs_you")}>
            Needs you
          </TableHead>
          <TableHead numeric className={WRAPS}>
            Bank lines
          </TableHead>
          <TableHead numeric className={WRAPS}>
            Receivables overdue
          </TableHead>
          <TableHead numeric className={WRAPS}>
            Payables overdue
          </TableHead>
          <TableHead>Books</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((client) => (
          <ClientRow
            key={client.tenant_id}
            client={client}
            pinned={pinned.includes(client.tenant_id)}
            compact={compact}
            canManage={canManage}
            onOpen={() => open(client)}
            onPin={() => setPinned(togglePinned(client.tenant_id))}
          />
        ))}
      </TableBody>
    </Table>
  );

  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} actions={actions} />
      {all.length > 0 ? (
        <>
          <Input
            type="search"
            aria-label="Search clients"
            placeholder="Search clients"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            className="sm:max-w-sm"
          />
          <Tabs
            value={status}
            onValueChange={(next) => setStatus(next as FirmClientStatus | typeof ALL)}
            className="flex flex-col gap-3"
          >
            <TabsList aria-label="Status">
              <TabsTrigger value={ALL}>{`All · ${all.length}`}</TabsTrigger>
              {STATUSES.map((value) => (
                <TabsTrigger key={value} value={value}>
                  {`${CLIENT_STATUS_LABELS[value]} · ${counts[value]}`}
                </TabsTrigger>
              ))}
            </TabsList>
            <TabsContent value={status}>{body}</TabsContent>
          </Tabs>
        </>
      ) : (
        body
      )}
      <Dialog open={adding} onOpenChange={setAdding}>
        <DialogContent title="Add client" onCloseAutoFocus={opener.restore}>
          <AddClient firm={firm} clients={all} onDone={() => setAdding(false)} />
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function ClientsPage(): React.JSX.Element {
  const { query, firms, firm } = useFirmContext();
  if (isLocalRuntime()) {
    return (
      <div className={PAGE}>
        <PageHeader title={TITLE} />
        <EmptyState icon="group" message="Firms work with workspaces in the cloud." />
      </div>
    );
  }
  if (query.isPending) {
    return (
      <div className={PAGE}>
        <PageHeader title={TITLE} />
        <div role="status" aria-label="Loading clients" className="flex flex-col gap-2">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      </div>
    );
  }
  if (query.isError) {
    return (
      <div className={PAGE}>
        <PageHeader title={TITLE} />
        <InlineError
          message="We couldn’t load your firm."
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      </div>
    );
  }
  if (!firm) return <NoFirm />;
  // A firm's list starts fresh when the person switches firm.
  return <FirmClients key={firm.id} firms={firms} firm={firm} />;
}
