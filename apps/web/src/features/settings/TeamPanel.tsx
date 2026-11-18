//! Settings > Team: who can open this workspace, what they can do, and the
//! single-use invite links that bring new people in. Only owners may manage
//! the team; everyone else gets a plain sentence. LedgerMind never knows an
//! invitee's email, so people are labelled by the note on their link.
//!
//! The one-time token is held in component state inside the invite dialog and
//! dropped when the dialog closes: never in the query cache, storage or logs.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError } from "@finops/api-client";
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
} from "@finops/ui/primitives";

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
import { ROLE_OPTIONS, roleDescription, roleLabel, teamErrorMessage } from "./team-roles";

const FORBIDDEN_COPY = "Only a workspace owner can manage the team.";

const EXPIRY_OPTIONS = [
  { value: "24", label: "1 day" },
  { value: "72", label: "3 days" },
  { value: "168", label: "7 days" },
] as const;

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
  if (!iso) return "";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** The roles a person may be given: what the server lists, in a stable order. */
function roleChoices(invitable: readonly string[], keep?: string) {
  const allowed = invitable.length > 0 ? invitable : ROLE_OPTIONS.map((option) => option.value);
  const values = new Set<string>(allowed);
  if (keep) values.add(keep);
  const known: string[] = ROLE_OPTIONS.map((option) => option.value);
  const ordered = [
    ...known.filter((value) => values.has(value)),
    ...[...values].filter((value) => !known.includes(value)),
  ];
  return ordered.map((value) => ({ value, label: roleLabel(value) }));
}

// ---------------------------------------------------------------------------
// invite dialog
// ---------------------------------------------------------------------------

function InviteForm({
  invitable,
  onCreated,
}: {
  invitable: readonly string[];
  onCreated: () => void;
}): React.JSX.Element {
  const choices = roleChoices(invitable);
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
      const { token } = await createInviteLink({
        role,
        ttl_hours: Number(ttl),
        ...(trimmed ? { note: trimmed } : {}),
      });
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
                Copy link
              </Button>
            </div>
          )}
        </Field>
        <p role="status" aria-live="polite" className="min-h-5 text-sm text-text-2">
          {copyNote}
        </p>
        <p className="text-sm text-text-2">This link works once and is shown only now.</p>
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
      <Field label="Role" help={roleDescription(role)}>
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={role}
            onValueChange={setRole}
            options={choices}
            disabled={creating}
          />
        )}
      </Field>
      <Field label="Who is this for?" help="Optional. This becomes their label in the team list.">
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
  busy,
  error,
  onRole,
  onRemove,
  onReload,
}: {
  member: Member;
  invitable: readonly string[];
  busy: boolean;
  error: string | null;
  onRole: (role: string) => void;
  onRemove: () => void;
  onReload: () => void;
}): React.JSX.Element {
  const name = member.label?.trim() || "Member";
  return (
    <li className="lm-team-row">
      <div className="lm-team-main">
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-base font-medium text-text">{name}</span>
          {member.is_you ? <Badge>You</Badge> : null}
        </div>
        <p className="text-sm text-text-2">{roleDescription(member.role)}</p>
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
            value={member.role}
            onValueChange={(role) => {
              if (role !== member.role) onRole(role);
            }}
            options={roleChoices(invitable, member.role)}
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

  const refreshMembers = () => queryClient.invalidateQueries({ queryKey: suiteKeys.members() });
  const refreshLinks = () => queryClient.invalidateQueries({ queryKey: suiteKeys.inviteLinks() });

  const changeRole = useMutation({
    mutationFn: ({ member, role }: { member: Member; role: string }) =>
      changeMemberRole(member.membership_id, { expected_version: member.version, role }),
    onMutate: () => setRowError(null),
    onSuccess: () => refreshMembers(),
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
  const busyId = changeRole.isPending ? changeRole.variables.member.membership_id : null;

  return (
    <div className="lm-team">
      <section className="lm-team-section" aria-labelledby="team-people">
        <h3 id="team-people">People</h3>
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
          <EmptyState message="No one has joined this workspace yet." />
        ) : (
          <ul className="lm-team-list" aria-label="People">
            {members.data.map((member) => (
              <MemberRow
                key={member.membership_id}
                member={member}
                invitable={invitable}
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
      </section>

      <section className="lm-team-section" aria-labelledby="team-links">
        <div className="lm-team-head">
          <div className="flex flex-col gap-1">
            <h3 id="team-links">Invite links</h3>
            <p className="text-sm text-text-2">
              People join through a link you share. LedgerMind never sees their email, so name each
              link after the person it is for.
            </p>
          </div>
          <Button variant="secondary" disabled={!links.data} onClick={() => setInviteOpen(true)}>
            Invite someone
          </Button>
        </div>
        {links.isPending ? (
          <Skeleton className="h-12" />
        ) : links.isError ? (
          <InlineError
            message="We couldn't load the invite links. Try again."
            action={
              <Button variant="secondary" size="compact" onClick={() => void links.refetch()}>
                Try again
              </Button>
            }
          />
        ) : links.data.items.length === 0 ? (
          <EmptyState message="No invite links yet." />
        ) : (
          <ul className="lm-team-list" aria-label="Invite links">
            {links.data.items.map((link) => (
              <li key={link.id} className="lm-team-row">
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
                    {roleLabel(link.role)}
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
                      aria-label={`Revoke link for ${link.note?.trim() || roleLabel(link.role)}`}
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
        )}
      </section>

      <Dialog open={inviteOpen} onOpenChange={setInviteOpen}>
        <DialogContent
          title="Invite someone"
          description="Create a link they can use once to join this workspace."
        >
          <InviteForm invitable={invitable} onCreated={() => void refreshLinks()} />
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
          description={`${removeTarget?.label?.trim() || "This member"} will lose access to the workspace straight away.`}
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
