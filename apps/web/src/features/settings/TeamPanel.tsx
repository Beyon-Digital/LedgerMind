//! Settings > Team: who can open this workspace, what they can do, and the
//! single-use invite links that bring new people in. Only owners may manage
//! the team; everyone else gets a plain sentence. LedgerMind never knows an
//! invitee's email, so people are labelled by the note on their link.
//!
//! The one-time token is held in component state inside the invite dialog and
//! dropped when the dialog closes: never in the query cache, storage or logs.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, UserPlus } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";
import { ApiError, enterpriseApi, type CustomRole } from "@finops/api-client";
import {
  Badge,
  Button,
  ChoiceTiles,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  Field,
  IconChip,
  InlineError,
  Input,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import {
  changeMemberRole,
  createInviteLink,
  endMember,
  joinUrl,
  listInviteLinks,
  listMembers,
  revokeInviteLink,
  suiteKeys,
  type InviteLink,
  type Member,
} from "../suite/api";
import { useActiveTenant } from "../../lib/ui-hooks";
import { enterpriseKeys, useEnterpriseAccess } from "../enterprise/api";
import { firmKeys } from "../firm/api";
import { useWorkspaceRoles } from "../enterprise/RolesSection";
import { ROLE_OPTIONS, initialsOf, roleIcon, roleLabel, teamErrorMessage } from "./team-roles";

const FORBIDDEN_COPY = "Only a workspace owner can manage the team.";

const EXPIRY_OPTIONS = [
  { value: "24", label: "1 day" },
  { value: "72", label: "3 days" },
  { value: "168", label: "7 days" },
] as const;

const LINK_ICONS: Partial<Record<InviteLink["status"], IconName>> = {
  PENDING: "link",
  ACCEPTED: "check",
  REVOKED: "close",
  EXPIRED: "clock",
};

const STATUS_COPY: Record<InviteLink["status"], string> = {
  PENDING: "Pending",
  ACCEPTED: "Accepted",
  REVOKED: "Revoked",
  EXPIRED: "Expired",
};

function isForbidden(error: unknown): boolean {
  return error instanceof ApiError && error.status === 403;
}

function formatWhen(iso: string | null): string {
  return formatDate(iso, { dateStyle: "medium", timeStyle: "short" }) ?? "";
}

/** The roles a person may be given: what the server lists, in a stable order. */
function roleChoices(invitable: readonly string[], custom: readonly OwnRole[] = [], keep?: string) {
  const allowed = invitable.length > 0 ? invitable : ROLE_OPTIONS.map((option) => option.value);
  const values = new Set<string>(allowed);
  if (keep) values.add(keep);
  const known: string[] = ROLE_OPTIONS.map((option) => option.value);
  const ordered = [
    ...known.filter((value) => values.has(value)),
    ...[...values].filter((value) => !known.includes(value)),
  ];
  return [
    ...ordered.map((value) => ({ value, label: roleLabel(value) })),
    ...custom.map((role) => ({ value: ownRole(role.id), label: role.name })),
  ];
}

/** A role the workspace defined, told apart from a built-in one in a choice. */
type OwnRole = Pick<CustomRole, "id" | "name">;
const OWN = "own:";
const ownRole = (id: string) => `${OWN}${id}`;
const ownRoleId = (value: string) => (value.startsWith(OWN) ? value.slice(OWN.length) : null);

// ---------------------------------------------------------------------------
// invite dialog
// ---------------------------------------------------------------------------

function InviteForm({
  invitable,
  custom,
  onCreated,
}: {
  invitable: readonly string[];
  custom: readonly OwnRole[];
  onCreated: () => void;
}): React.JSX.Element {
  const choices = roleChoices(invitable, custom);
  const [role, setRole] = useState(
    choices.find((choice) => choice.value === "DATA_ENTRY")?.value ?? choices[0]?.value ?? "",
  );
  const [note, setNote] = useState("");
  const [ttl, setTtl] = useState("72");
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The one-time link. Component state only; gone when the dialog closes.
  const [url, setUrl] = useState<string | null>(null);
  const [copyNote, setCopyNote] = useState("");
  const linkRef = useRef<HTMLInputElement>(null);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (creating || url || !role) return;
    setCreating(true);
    setError(null);
    try {
      const trimmed = note.trim();
      const details = { ttl_hours: Number(ttl), ...(trimmed ? { note: trimmed } : {}) };
      const own = ownRoleId(role);
      const { token } = own
        ? await enterpriseApi.inviteWithRole({ custom_role_id: own, ...details })
        : await createInviteLink({ role, ...details });
      setUrl(joinUrl(token));
      onCreated();
    } catch (cause) {
      setError(teamErrorMessage(cause));
    } finally {
      setCreating(false);
    }
  };

  const copy = async () => {
    if (!url) return;
    try {
      await navigator.clipboard.writeText(url);
      setCopyNote("Copied");
    } catch {
      linkRef.current?.focus();
      linkRef.current?.select();
      setCopyNote("The link is selected. Copy it with your keyboard.");
    }
  };

  if (url) {
    return (
      <div className="flex flex-col gap-4">
        <Field label="Invite link">
          {({ id, ...aria }) => (
            <div className="lm-team-copy">
              <Input
                {...aria}
                id={id}
                ref={linkRef}
                readOnly
                value={url}
                onFocus={(event) => event.currentTarget.select()}
              />
              <Button variant="secondary" onClick={() => void copy()}>
                <Copy aria-hidden="true" />
                Copy link
              </Button>
            </div>
          )}
        </Field>
        <p role="status" aria-live="polite" className="min-h-5 text-sm text-text-2">
          {copyNote}
        </p>
        <p className="text-sm text-text-2">Shown once. Single use.</p>
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button variant="primary">Done</Button>
          </DialogClose>
        </div>
      </div>
    );
  }

  return (
    <form className="flex flex-col gap-4" onSubmit={(event) => void submit(event)}>
      <div className="flex flex-col gap-2">
        <span className="text-sm font-medium text-text">Role</span>
        <ChoiceTiles<string>
          label="Role"
          value={role}
          options={choices.map((choice) => ({ ...choice, icon: roleIcon(choice.value) }))}
          onChange={setRole}
          disabled={creating}
          className="grid-cols-2 md:grid-cols-3 lg:grid-cols-3"
        />
      </div>
      <Field label="Who is this for?" help="Optional">
        {({ id, ...aria }) => (
          <Input
            {...aria}
            id={id}
            value={note}
            maxLength={120}
            disabled={creating}
            onChange={(event) => setNote(event.target.value)}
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
            disabled={creating}
          />
        )}
      </Field>
      {error ? <InlineError message={error} /> : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary" disabled={creating}>
            Cancel
          </Button>
        </DialogClose>
        <Button type="submit" variant="primary" disabled={creating || !role}>
          {creating ? "Creating link…" : "Create link"}
        </Button>
      </div>
    </form>
  );
}

// ---------------------------------------------------------------------------
// people
// ---------------------------------------------------------------------------

function MemberRow({
  member,
  invitable,
  custom,
  busy,
  error,
  onRole,
  onRemove,
  onReload,
}: {
  member: Member;
  invitable: readonly string[];
  custom: readonly OwnRole[];
  busy: boolean;
  error: string | null;
  onRole: (role: string) => void;
  onRemove: () => void;
  onReload: () => void;
}): React.JSX.Element {
  const name = member.label?.trim() || "Member";
  const held = member.custom_role_id
    ? { id: member.custom_role_id, name: member.custom_role_name ?? "Custom role" }
    : null;
  const value = held ? ownRole(held.id) : member.role;
  // The role they hold stays listed even when the workspace's own could not be read.
  const own = held && !custom.some((role) => role.id === held.id) ? [...custom, held] : custom;
  return (
    <li className="lm-team-row">
      <IconChip initials={initialsOf(name)} size="sm" />
      <div className="lm-team-main">
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-base font-medium text-text">{name}</span>
          {member.is_you ? <Badge>You</Badge> : null}
        </div>
        {member.firm_name ? (
          <p className="m-0 break-words text-sm text-text-2">{`Through ${member.firm_name}`}</p>
        ) : null}
        {error ? (
          <InlineError
            message={error}
            action={
              <Button variant="ghost" size="compact" onClick={onReload}>
                Reload
              </Button>
            }
          />
        ) : null}
      </div>
      <div className="lm-team-actions">
        <div className="lm-team-select">
          <Select
            aria-label={`Role for ${name}`}
            value={value}
            onValueChange={(role) => {
              if (role !== value) onRole(role);
            }}
            options={roleChoices(invitable, own, held ? undefined : member.role)}
            disabled={busy}
          />
        </div>
        <Button
          variant="destructive"
          aria-label={`Remove ${name}`}
          disabled={busy}
          onClick={onRemove}
        >
          Remove
        </Button>
      </div>
    </li>
  );
}

// ---------------------------------------------------------------------------
// panel
// ---------------------------------------------------------------------------

export function TeamPanel(): React.JSX.Element {
  const queryClient = useQueryClient();
  const tenant = useActiveTenant();
  const { owner } = useEnterpriseAccess();
  const custom = useWorkspaceRoles(owner).data?.custom ?? [];
  const members = useQuery({
    queryKey: suiteKeys.members(),
    queryFn: ({ signal }) => listMembers({ signal }),
    retry: false,
  });
  const links = useQuery({
    queryKey: suiteKeys.inviteLinks(),
    queryFn: ({ signal }) => listInviteLinks({ signal }),
    retry: false,
  });
  const [inviteOpen, setInviteOpen] = useState(false);
  const [rowError, setRowError] = useState<{ id: string; message: string } | null>(null);
  const [linkError, setLinkError] = useState<{ id: string; message: string } | null>(null);
  const [removeTarget, setRemoveTarget] = useState<Member | null>(null);

  // The firm card lists the same people.
  const refreshMembers = () =>
    Promise.all([
      queryClient.invalidateQueries({ queryKey: suiteKeys.members() }),
      queryClient.invalidateQueries({ queryKey: firmKeys.ofWorkspace(tenant) }),
    ]);
  const refreshLinks = () => queryClient.invalidateQueries({ queryKey: suiteKeys.inviteLinks() });

  const changeRole = useMutation({
    mutationFn: async ({ member, role }: { member: Member; role: string }) => {
      const own = ownRoleId(role);
      if (own) await enterpriseApi.giveRole(member.membership_id, member.version, own);
      else await changeMemberRole(member.membership_id, { expected_version: member.version, role });
    },
    onMutate: () => setRowError(null),
    onSuccess: () => {
      // Who holds each role, and what that lets them do, changed with it.
      void queryClient.invalidateQueries({ queryKey: enterpriseKeys.all(tenant) });
      return refreshMembers();
    },
    onError: (cause, { member }) =>
      setRowError({ id: member.membership_id, message: teamErrorMessage(cause) }),
  });
  const remove = useMutation({
    mutationFn: (member: Member) => {
      // Use the freshest version we hold, so a retry after a conflict works.
      const latest = members.data?.find((m) => m.membership_id === member.membership_id);
      return endMember(member.membership_id, (latest ?? member).version);
    },
    onSuccess: () => {
      setRemoveTarget(null);
      return refreshMembers();
    },
    onError: () => void refreshMembers(),
  });
  const revoke = useMutation({
    mutationFn: (link: InviteLink) => revokeInviteLink(link.id),
    onMutate: () => setLinkError(null),
    onSuccess: () => refreshLinks(),
    onError: (cause, link) => setLinkError({ id: link.id, message: teamErrorMessage(cause) }),
  });

  if (isForbidden(members.error) || isForbidden(links.error)) {
    return <p className="text-sm text-text-2">{FORBIDDEN_COPY}</p>;
  }

  const invitable = links.data?.invitable_roles ?? [];
  const roleOfLink = (link: InviteLink) =>
    link.custom_role_id
      ? (custom.find((role) => role.id === link.custom_role_id)?.name ?? "Custom role")
      : roleLabel(link.role);
  const busyId = changeRole.isPending ? changeRole.variables.member.membership_id : null;

  return (
    <div className="lm-team">
      <section className="lm-team-section" aria-label="Team members">
        {members.isPending ? (
          <div className="flex flex-col gap-2" aria-busy="true">
            <Skeleton className="h-12" />
            <Skeleton className="h-12" />
          </div>
        ) : members.isError ? (
          <InlineError
            message="We couldn't load the team. Try again."
            action={
              <Button variant="secondary" size="compact" onClick={() => void members.refetch()}>
                Try again
              </Button>
            }
          />
        ) : members.data.length === 0 ? (
          <EmptyState icon="users" message="No members yet." />
        ) : (
          <ul className="lm-team-list" aria-label="People">
            {members.data.map((member) => (
              <MemberRow
                key={member.membership_id}
                member={member}
                invitable={invitable}
                custom={custom}
                busy={busyId === member.membership_id}
                error={rowError?.id === member.membership_id ? rowError.message : null}
                onRole={(role) => changeRole.mutate({ member, role })}
                onRemove={() => {
                  remove.reset();
                  setRemoveTarget(member);
                }}
                onReload={() => {
                  setRowError(null);
                  void members.refetch();
                }}
              />
            ))}
          </ul>
        )}
        <div>
          <Button variant="secondary" disabled={!links.data} onClick={() => setInviteOpen(true)}>
            <UserPlus aria-hidden="true" />
            Invite someone
          </Button>
        </div>
        {links.isError ? (
          <InlineError
            message="We couldn't load the invite links. Try again."
            action={
              <Button variant="secondary" size="compact" onClick={() => void links.refetch()}>
                Try again
              </Button>
            }
          />
        ) : links.data && links.data.items.length > 0 ? (
          // Open while a link is waiting to be used; otherwise it is history.
          <Disclosure
            summary="Invite links"
            defaultOpen={links.data.items.some((link) => link.status === "PENDING")}
          >
            <ul className="lm-team-list" aria-label="Invite links">
              {links.data.items.map((link) => (
                <li key={link.id} className="lm-team-row">
                  <IconChip
                    icon={LINK_ICONS[link.status] ?? "link"}
                    size="sm"
                    tone={link.status === "ACCEPTED" ? "success" : "muted"}
                  />
                  <div className="lm-team-main">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-base font-medium text-text">
                        {link.note?.trim() || "No note"}
                      </span>
                      <Badge tone={link.status === "ACCEPTED" ? "success" : "neutral"}>
                        {STATUS_COPY[link.status] ?? link.status}
                      </Badge>
                    </div>
                    <p className="text-sm text-text-2">
                      {roleOfLink(link)}
                      {" · "}
                      {link.status === "ACCEPTED"
                        ? `Accepted ${formatWhen(link.accepted_at)}`
                        : link.status === "PENDING"
                          ? `Expires ${formatWhen(link.expires_at)}`
                          : link.status === "EXPIRED"
                            ? `Expired ${formatWhen(link.expires_at)}`
                            : `Created ${formatWhen(link.created_at)}`}
                    </p>
                    {linkError?.id === link.id ? <InlineError message={linkError.message} /> : null}
                  </div>
                  {link.status === "PENDING" ? (
                    <div className="lm-team-actions">
                      <Button
                        variant="destructive"
                        aria-label={`Revoke link for ${link.note?.trim() || roleOfLink(link)}`}
                        disabled={revoke.isPending && revoke.variables.id === link.id}
                        onClick={() => revoke.mutate(link)}
                      >
                        Revoke
                      </Button>
                    </div>
                  ) : null}
                </li>
              ))}
            </ul>
          </Disclosure>
        ) : null}
      </section>

      <Dialog open={inviteOpen} onOpenChange={setInviteOpen}>
        <DialogContent title="Invite someone">
          <InviteForm invitable={invitable} custom={custom} onCreated={() => void refreshLinks()} />
        </DialogContent>
      </Dialog>

      <Dialog
        open={removeTarget !== null}
        onOpenChange={(open) => {
          if (!open && !remove.isPending) {
            setRemoveTarget(null);
            remove.reset();
          }
        }}
      >
        <DialogContent
          title="Remove this person?"
          description={`${removeTarget?.label?.trim() || "This member"} loses access immediately.`}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={remove.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={remove.isPending || !removeTarget}
                onClick={() => removeTarget && remove.mutate(removeTarget)}
              >
                {remove.isPending ? "Removing…" : "Remove"}
              </Button>
            </>
          }
        >
          {remove.isError ? <InlineError message={teamErrorMessage(remove.error)} /> : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}
