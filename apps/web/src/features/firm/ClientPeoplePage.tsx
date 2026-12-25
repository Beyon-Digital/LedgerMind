//! `/app/firm/clients/:tenant`: who from the firm is on one client and with
//! which workspace role. A partner or manager puts a firm member on the client
//! with a role no higher than the client allows, changes it or takes them off;
//! a partner can end the firm's attachment. The shell's Back goes to Clients.
//!
//! The roles offered are the ones the server will accept: `assignableRoles`
//! mirrors `firms::role_within` for today's roles. If the server still refuses
//! (403), its refusal is shown as a sentence.
//!
//! Expression: a quiet list. The one primary action is Assign.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  assignableRoles,
  enterpriseApi,
  firmApi,
  firmRoleLabel,
  type Firm,
  type FirmAssignment,
  type FirmClient,
  type FirmCustomRole,
  type FirmMember,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Ban, FileUp, UserPlus } from "@finops/ui/icons";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  Field,
  InlineError,
  Select,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction, HeaderOverflow, type HeaderActionProps } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { useOpener } from "../../lib/opener";
import { workspaceKeys } from "../../lib/query";
import { navigate, replace } from "../../lib/router";
import { roleLabel } from "../settings/team-roles";
import { firmErrorMessage, firmKeys, useFirmContext } from "./api";
import { importBooksOf } from "./ClientsPage";
import { memberName } from "./parts";

const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";
const CLIENTS = "/app/firm";

function roleOptions(
  highest: string,
  own: readonly FirmCustomRole[],
  keep?: string,
): Array<{ value: string; label: string }> {
  const roles: string[] = assignableRoles(highest);
  // A role held from before the client lowered its highest role stays listed.
  if (keep && !keep.startsWith(OWN) && !roles.includes(keep)) roles.push(keep);
  return [
    ...roles.map((value) => ({ value, label: roleLabel(value) })),
    ...own.map((role) => ({ value: `${OWN}${role.id}`, label: role.name })),
    ...(keep?.startsWith(OWN) && !own.some((role) => `${OWN}${role.id}` === keep)
      ? [{ value: keep, label: keep.slice(OWN.length) }]
      : []),
  ];
}

/** A role the client defined, told apart from a built-in one in a choice. */
const OWN = "own:";

/** What a person holds, as a choice. The server names a client's own role but
 * does not say which it is, and names are unique within a workspace. */
function heldRole(person: FirmAssignment, own: readonly FirmCustomRole[]): string {
  if (!person.custom_role_name) return person.role;
  const role = own.find((candidate) => candidate.name === person.custom_role_name);
  return `${OWN}${role?.id ?? person.custom_role_name}`;
}

const putOnClient = (firm: string, tenant: string, user: string, role: string) =>
  role.startsWith(OWN)
    ? enterpriseApi.assignFirmRole(firm, tenant, user, role.slice(OWN.length))
    : firmApi.assign(firm, tenant, user, role);

function Missing({ message }: { message: string }): React.JSX.Element {
  return (
    <div className={PAGE}>
      <PageHeader title="Client" />
      <EmptyState
        icon="customers"
        message={message}
        action={
          <Button variant="secondary" onClick={() => navigate(CLIENTS)}>
            Clients
          </Button>
        }
      />
    </div>
  );
}

function Loading(): React.JSX.Element {
  return (
    <div className={PAGE}>
      <PageHeader title="Client" />
      <div role="status" aria-label="Loading people" className="flex flex-col gap-2">
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
      </div>
    </div>
  );
}

function AssignForm({
  firm,
  client,
  own,
  free,
  onAssigned,
}: {
  firm: Firm;
  client: FirmClient;
  own: readonly FirmCustomRole[];
  /** Firm members who are not on the client yet. */
  free: readonly FirmMember[];
  onAssigned: (member: FirmMember) => Promise<void>;
}): React.JSX.Element {
  const roles = roleOptions(client.highest_role, own);
  const [user, setUser] = useState<string | null>(
    free.length === 1 ? (free[0]?.user_id ?? null) : null,
  );
  const [role, setRole] = useState<string | null>(
    roles.find((option) => option.value === client.highest_role)?.value ?? roles[0]?.value ?? null,
  );
  const assign = useMutation({
    mutationFn: async (input: { member: FirmMember; role: string }) =>
      putOnClient(firm.id, client.tenant_id, input.member.user_id, input.role),
    onSuccess: (_done, { member }) => onAssigned(member),
  });
  const people = free.map((member) => ({
    value: member.user_id,
    label: `${memberName(member)}${member.you ? " (you)" : ""} · ${firmRoleLabel(member.firm_role)}`,
  }));
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        const member = free.find((candidate) => candidate.user_id === user);
        if (member && role && !assign.isPending) assign.mutate({ member, role });
      }}
    >
      <Field label="Person">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={user}
            onValueChange={setUser}
            options={people}
            disabled={assign.isPending}
          />
        )}
      </Field>
      <Field label="Role">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={role}
            onValueChange={setRole}
            options={roles}
            disabled={assign.isPending}
          />
        )}
      </Field>
      {assign.isError ? <InlineError message={firmErrorMessage(assign.error, "assign")} /> : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button
          type="submit"
          variant="primary"
          pending={assign.isPending}
          disabled={!user || !role}
        >
          Assign
        </Button>
      </div>
    </form>
  );
}

function People({ firm, client }: { firm: Firm; client: FirmClient }): React.JSX.Element {
  const queryClient = useQueryClient();
  const tenant = client.tenant_id;
  const assignments = useQuery({
    queryKey: firmKeys.assignments(firm.id, tenant),
    queryFn: ({ signal }) => firmApi.assignments(firm.id, tenant, { signal }),
  });
  const members = useQuery({
    queryKey: firmKeys.members(firm.id),
    queryFn: ({ signal }) => firmApi.members(firm.id, { signal }),
  });
  // The client's own roles somebody from the firm may hold. Without them the
  // built-in roles are still offered.
  const own =
    useQuery({
      queryKey: [...firmKeys.assignments(firm.id, tenant), "own-roles"],
      queryFn: ({ signal }) => enterpriseApi.firmRoles(firm.id, tenant, { signal }),
      retry: false,
    }).data ?? [];
  const { compact } = useViewport();
  const [assigning, setAssigning] = useState(false);
  const [removeTarget, setRemoveTarget] = useState<FirmAssignment | null>(null);
  const [ending, setEnding] = useState(false);
  const [rowError, setRowError] = useState<{ id: string; message: string } | null>(null);
  const opener = useOpener();

  /** Everything an assignment changes: this list, the client's people count
   * and the caller's own role there, each member's client count, and the
   * caller's workspaces when it is their own access that changed. */
  const refresh = async (user?: string) => {
    await queryClient.invalidateQueries({ queryKey: firmKeys.assignments(firm.id, tenant) });
    void queryClient.invalidateQueries({ queryKey: firmKeys.clients(firm.id), exact: true });
    void queryClient.invalidateQueries({ queryKey: firmKeys.members(firm.id) });
    if (!user || members.data?.find((member) => member.user_id === user)?.you) {
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
    }
  };

  const changeRole = useMutation({
    mutationFn: async (input: { user: string; role: string }) =>
      putOnClient(firm.id, tenant, input.user, input.role),
    onMutate: () => setRowError(null),
    onSuccess: (_done, { user }) => refresh(user),
    onError: (cause, { user }) =>
      setRowError({ id: user, message: firmErrorMessage(cause, "assign") }),
  });
  const remove = useMutation({
    mutationFn: (person: FirmAssignment) => firmApi.unassign(firm.id, tenant, person.user_id),
    onSuccess: async (_done, person) => {
      setRemoveTarget(null);
      await refresh(person.user_id);
      toast.success("Removed from client");
    },
  });
  const end = useMutation({
    mutationFn: () => firmApi.endClient(firm.id, tenant),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: firmKeys.firm(firm.id) });
      void queryClient.invalidateQueries({ queryKey: firmKeys.firms() });
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
      toast.success("Client ended");
      replace(CLIENTS);
    },
  });

  const on = new Set((assignments.data ?? []).map((person) => person.user_id));
  const free = (members.data ?? []).filter((member) => !on.has(member.user_id));
  const you = new Set(
    (members.data ?? []).filter((member) => member.you).map((member) => member.user_id),
  );
  const show = (set: (open: boolean) => void) => () => {
    opener.remember();
    set(true);
  };
  const busy = changeRole.isPending ? changeRole.variables.user : null;

  const secondary: HeaderActionProps[] = [
    ...(client.your_role
      ? [
          {
            icon: FileUp,
            label: "Import their books",
            onClick: () => importBooksOf(client.tenant_id),
          },
        ]
      : []),
    ...(firm.firm_role === "PARTNER"
      ? [{ icon: Ban, label: `End ${client.name}`, danger: true, onClick: show(setEnding) }]
      : []),
  ];
  const actions = (
    <>
      <HeaderOverflow actions={secondary} />
      <HeaderAction
        icon={UserPlus}
        label="Assign someone"
        primary
        disabled={!members.data || !assignments.data}
        onClick={show(setAssigning)}
      />
    </>
  );

  return (
    <div className={PAGE}>
      <PageHeader title={client.name} actions={actions} />
      <dl className="m-0 flex flex-wrap gap-x-2 text-sm">
        <dt className="text-text-2">Highest role</dt>
        <dd className="m-0 font-medium text-text">{roleLabel(client.highest_role)}</dd>
      </dl>
      {assignments.isPending ? (
        <div role="status" aria-label="Loading people" className="flex flex-col gap-2">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : assignments.isError ? (
        <InlineError
          message="We couldn’t load who is on this client."
          action={
            <Button size="compact" onClick={() => void assignments.refetch()}>
              Try again
            </Button>
          }
        />
      ) : assignments.data.length === 0 ? (
        <EmptyState
          icon="users"
          message="Nobody from the firm is on this client."
          action={
            <Button variant="primary" disabled={!members.data} onClick={show(setAssigning)}>
              <UserPlus aria-hidden="true" />
              Assign someone
            </Button>
          }
        />
      ) : (
        <Table aria-label={`People on ${client.name}`}>
          <TableHeader>
            <TableRow>
              <TableHead>Person</TableHead>
              {compact ? null : (
                <>
                  <TableHead>In the firm</TableHead>
                  <TableHead>Role</TableHead>
                </>
              )}
              <TableHead>
                <span className="sr-only">Actions</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {assignments.data.map((person) => {
              const name = memberName(person);
              const held = heldRole(person, own);
              const role = (
                <Select
                  aria-label={`Role for ${name}`}
                  value={held}
                  onValueChange={(next) => {
                    if (next !== held) {
                      changeRole.mutate({ user: person.user_id, role: next });
                    }
                  }}
                  options={roleOptions(client.highest_role, own, held)}
                  disabled={busy === person.user_id}
                  className={compact ? undefined : "min-w-menu"}
                />
              );
              return (
                <TableRow key={person.user_id}>
                  <TableCell>
                    <div className="flex flex-col gap-1">
                      <span className="flex flex-wrap items-center gap-2 text-base font-medium">
                        {name}
                        {you.has(person.user_id) ? <Badge>You</Badge> : null}
                      </span>
                      {/* A phone has no room for a column each. */}
                      {compact ? (
                        <>
                          <span className="text-text-2">{firmRoleLabel(person.firm_role)}</span>
                          {role}
                        </>
                      ) : null}
                      {rowError?.id === person.user_id ? (
                        <InlineError message={rowError.message} />
                      ) : null}
                    </div>
                  </TableCell>
                  {compact ? null : (
                    <>
                      <TableCell className="text-text-2">
                        {firmRoleLabel(person.firm_role)}
                      </TableCell>
                      <TableCell>{role}</TableCell>
                    </>
                  )}
                  <TableCell className="text-right">
                    <Button
                      variant="destructive"
                      aria-label={`Remove ${name}`}
                      onClick={() => {
                        remove.reset();
                        opener.remember();
                        setRemoveTarget(person);
                      }}
                    >
                      Remove
                    </Button>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}

      <Dialog open={assigning} onOpenChange={setAssigning}>
        <DialogContent title="Assign someone" onCloseAutoFocus={opener.restore}>
          {free.length === 0 ? (
            <EmptyState icon="users" message="Everyone in the firm is already on this client." />
          ) : (
            <AssignForm
              firm={firm}
              client={client}
              own={own}
              free={free}
              onAssigned={async (member) => {
                await refresh(member.user_id);
                setAssigning(false);
                toast.success("Assigned");
              }}
            />
          )}
        </DialogContent>
      </Dialog>

      <Dialog
        open={removeTarget !== null}
        onOpenChange={(open) => {
          if (!open && !remove.isPending) setRemoveTarget(null);
        }}
      >
        <DialogContent
          title="Remove this person?"
          description={`${removeTarget ? memberName(removeTarget) : "This person"} loses access to ${client.name} immediately.`}
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary">Cancel</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                pending={remove.isPending}
                onClick={() => removeTarget && remove.mutate(removeTarget)}
              >
                Remove
              </Button>
            </>
          }
        >
          {remove.isError ? (
            <InlineError message={firmErrorMessage(remove.error, "unassign")} />
          ) : null}
        </DialogContent>
      </Dialog>

      <Dialog
        open={ending}
        onOpenChange={(open) => {
          if (open || !end.isPending) setEnding(open);
        }}
      >
        <DialogContent
          title={`End ${client.name}?`}
          description="Everyone from the firm loses access immediately."
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary">Cancel</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                pending={end.isPending}
                onClick={() => end.mutate()}
              >
                End
              </Button>
            </>
          }
        >
          {end.isError ? <InlineError message={firmErrorMessage(end.error, "end")} /> : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function ClientPeoplePage({ tenantId }: { tenantId: string }): React.JSX.Element {
  const { query, firm } = useFirmContext();
  const clients = useQuery({
    queryKey: firm ? firmKeys.clients(firm.id) : firmKeys.clients("none"),
    queryFn: ({ signal }) => firmApi.clients(firm?.id ?? "", { signal }),
    enabled: firm !== null,
  });
  if (query.isPending || (firm !== null && clients.isPending)) return <Loading />;
  if (query.isError || clients.isError) {
    return (
      <div className={PAGE}>
        <PageHeader title="Client" />
        <InlineError
          message="We couldn’t load this client."
          action={
            <Button
              size="compact"
              onClick={() => void (query.isError ? query.refetch() : clients.refetch())}
            >
              Try again
            </Button>
          }
        />
      </div>
    );
  }
  const client = clients.data?.find((candidate) => candidate.tenant_id === tenantId);
  if (!firm || !client) return <Missing message="We couldn’t find that client." />;
  if (firm.firm_role === "STAFF") {
    return <Missing message="Only a partner or manager can see who is on a client." />;
  }
  return <People key={`${firm.id}/${client.tenant_id}`} firm={firm} client={client} />;
}
