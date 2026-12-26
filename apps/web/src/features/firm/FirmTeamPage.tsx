//! `/app/firm/team`: the firm's own people, with their firm role and how many
//! clients each is on. A partner invites a person with a single-use link,
//! changes a role and removes a member; everyone else reads. The shell's Back
//! goes to Clients.
//!
//! LedgerMind holds no names or emails: a member goes by the note on the link
//! they joined through, so the invite asks for a name.
//!
//! Expression: a quiet list. The one primary action is Invite.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  FIRM_ROLES,
  firmApi,
  firmRoleLabel,
  type Firm,
  type FirmMember,
  type FirmRole,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { UserPlus } from "@finops/ui/icons";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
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
  toast,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { useOpener } from "../../lib/opener";
import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { EXPIRY_OPTIONS, firmErrorMessage, firmKeys, memberLinkUrl, useFirmContext } from "./api";
import { OpenLinks } from "./OpenLinks";
import { OneTimeLink, memberName } from "./parts";

const TITLE = "Team";
const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";
const ROLE_OPTIONS = FIRM_ROLES.map((value) => ({ value, label: firmRoleLabel(value) }));

function InviteForm({ firm }: { firm: Firm }): React.JSX.Element {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const [role, setRole] = useState<FirmRole>("STAFF");
  const [ttl, setTtl] = useState("72");
  // The one-time address. Component state only; gone when the dialog closes.
  const [url, setUrl] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: () =>
      firmApi.createLink(firm.id, {
        kind: "MEMBER",
        firm_role: role,
        note: name.trim(),
        ttl_hours: Number(ttl),
      }),
    onSuccess: ({ token }) => {
      setUrl(memberLinkUrl(token));
      void queryClient.invalidateQueries({ queryKey: firmKeys.links(firm.id) });
    },
  });
  if (url) return <OneTimeLink label="Invite link" url={url} />;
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
            maxLength={200}
            autoComplete="off"
            disabled={create.isPending}
            onChange={(event) => setName(event.target.value)}
          />
        )}
      </Field>
      <Field label="Firm role">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={role}
            onValueChange={(next) => setRole(next as FirmRole)}
            options={ROLE_OPTIONS}
            disabled={create.isPending}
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
        <Button type="submit" variant="primary" pending={create.isPending} disabled={!name.trim()}>
          Create link
        </Button>
      </div>
    </form>
  );
}

function Team({ firm }: { firm: Firm }): React.JSX.Element {
  const queryClient = useQueryClient();
  const members = useQuery({
    queryKey: firmKeys.members(firm.id),
    queryFn: ({ signal }) => firmApi.members(firm.id, { signal }),
  });
  const partner = firm.firm_role === "PARTNER";
  const { compact } = useViewport();
  const [inviting, setInviting] = useState(false);
  const [removeTarget, setRemoveTarget] = useState<FirmMember | null>(null);
  const [rowError, setRowError] = useState<{ id: string; message: string } | null>(null);
  const opener = useOpener();

  /** A change to the caller's own place in the firm changes what the other
   * firm screens may show, and which workspaces they can open. */
  const refresh = async (member: FirmMember) => {
    await queryClient.invalidateQueries({ queryKey: firmKeys.members(firm.id) });
    if (member.you) {
      void queryClient.invalidateQueries({ queryKey: firmKeys.firms() });
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
    }
  };

  const changeRole = useMutation({
    mutationFn: (input: { member: FirmMember; role: FirmRole }) =>
      firmApi.changeMemberRole(firm.id, input.member.user_id, input.role),
    onMutate: () => setRowError(null),
    onSuccess: (_done, { member }) => refresh(member),
    onError: (cause, { member }) =>
      setRowError({ id: member.user_id, message: firmErrorMessage(cause, "member") }),
  });
  const remove = useMutation({
    mutationFn: (member: FirmMember) => firmApi.removeMember(firm.id, member.user_id),
    onSuccess: async (_done, member) => {
      setRemoveTarget(null);
      // Their place on each client went with them.
      void queryClient.invalidateQueries({ queryKey: firmKeys.clients(firm.id) });
      await refresh(member);
      toast.success("Removed from the firm");
    },
  });
  const busy = changeRole.isPending ? changeRole.variables.member.user_id : null;

  const actions = partner ? (
    <HeaderAction
      icon={UserPlus}
      label="Invite someone"
      primary
      onClick={() => {
        opener.remember();
        setInviting(true);
      }}
    />
  ) : null;

  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} actions={actions} />
      {members.isPending ? (
        <div role="status" aria-label="Loading team" className="flex flex-col gap-2">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : members.isError ? (
        <InlineError
          message="We couldn’t load the team."
          action={
            <Button size="compact" onClick={() => void members.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <Table aria-label={`${firm.name} team`}>
          <TableHeader>
            <TableRow>
              <TableHead>Person</TableHead>
              {compact ? null : <TableHead>Firm role</TableHead>}
              <TableHead numeric>Clients</TableHead>
              {partner ? (
                <TableHead>
                  <span className="sr-only">Actions</span>
                </TableHead>
              ) : null}
            </TableRow>
          </TableHeader>
          <TableBody>
            {members.data.map((member) => {
              const name = memberName(member);
              const role = partner ? (
                <Select
                  aria-label={`Firm role for ${name}`}
                  value={member.firm_role}
                  onValueChange={(next) => {
                    if (next !== member.firm_role) {
                      changeRole.mutate({ member, role: next as FirmRole });
                    }
                  }}
                  options={ROLE_OPTIONS}
                  disabled={busy === member.user_id}
                  className={compact ? undefined : "min-w-menu"}
                />
              ) : (
                <span>{firmRoleLabel(member.firm_role)}</span>
              );
              return (
                <TableRow key={member.user_id}>
                  <TableCell>
                    <div className="flex flex-col gap-1">
                      <span className="flex flex-wrap items-center gap-2 text-base font-medium">
                        {name}
                        {member.you ? <Badge>You</Badge> : null}
                      </span>
                      {/* A phone has no room for a column each. */}
                      {compact ? role : null}
                      {rowError?.id === member.user_id ? (
                        <InlineError message={rowError.message} />
                      ) : null}
                    </div>
                  </TableCell>
                  {compact ? null : <TableCell>{role}</TableCell>}
                  <TableCell numeric>{member.clients}</TableCell>
                  {partner ? (
                    <TableCell className="text-right">
                      <Button
                        variant="destructive"
                        aria-label={`Remove ${name}`}
                        onClick={() => {
                          remove.reset();
                          opener.remember();
                          setRemoveTarget(member);
                        }}
                      >
                        Remove
                      </Button>
                    </TableCell>
                  ) : null}
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}

      <OpenLinks firm={firm} kind="MEMBER" />

      <Dialog open={inviting} onOpenChange={setInviting}>
        <DialogContent title="Invite someone" onCloseAutoFocus={opener.restore}>
          <InviteForm firm={firm} />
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
          description={`${removeTarget ? memberName(removeTarget) : "This person"} loses access to every client of the firm immediately.`}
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
            <InlineError message={firmErrorMessage(remove.error, "member")} />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function FirmTeamPage(): React.JSX.Element {
  const { query, firm } = useFirmContext();
  if (query.isPending) {
    return (
      <div className={PAGE}>
        <PageHeader title={TITLE} />
        <div role="status" aria-label="Loading team" className="flex flex-col gap-2">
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
  if (!firm) {
    return (
      <div className={PAGE}>
        <PageHeader title={TITLE} />
        <EmptyState
          icon="group"
          message="You are not in a firm yet."
          action={
            <Button variant="secondary" onClick={() => navigate("/app/firm")}>
              Clients
            </Button>
          }
        />
      </div>
    );
  }
  return <Team key={firm.id} firm={firm} />;
}
