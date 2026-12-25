//! The "Firm" card for a workspace's owner: the accounting firms attached to
//! the open workspace, the highest role each firm's people may hold here, and
//! End. Lowering the highest role lowers anyone above it at once; End takes
//! the firm's people off the workspace, except those the owner let in
//! themselves: they are listed, each with a way to remove them.
//!
//! It draws nothing when no firm is attached, for anyone who is not the owner
//! (the server answers 403) and in the local runtime, so it can be mounted
//! unconditionally.

import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatDate } from "../../lib/dates";
import { FIRM_CLIENT_ROLES, firmApi, type WorkspaceFirm } from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  IconChip,
  InlineError,
  SectionTitle,
  Select,
  toast,
} from "@finops/ui/primitives";

import { useOpener } from "../../lib/opener";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useActiveTenant } from "../../lib/ui-hooks";
import { initialsOf, roleLabel, teamErrorMessage } from "../settings/team-roles";
import { endMember, listMembers, suiteKeys, type Member } from "../suite/api";
import { firmErrorMessage, firmKeys, isForbidden, isNotFound } from "./api";

function roleOptions(keep: string): Array<{ value: string; label: string }> {
  const roles: string[] = [...FIRM_CLIENT_ROLES];
  if (!roles.includes(keep)) roles.push(keep);
  return roles.map((value) => ({ value, label: roleLabel(value) }));
}

export function WorkspaceFirmsCard(): React.JSX.Element | null {
  const queryClient = useQueryClient();
  const tenant = useActiveTenant();
  const heading = useId();
  const key = firmKeys.ofWorkspace(tenant);
  const firms = useQuery({
    queryKey: key,
    queryFn: ({ signal }) => firmApi.workspaceFirms(tenant, { signal }),
    enabled: !isLocalRuntime() && tenant !== "default",
    // A refusal is the answer for anyone who is not the owner: do not ask again.
    retry: false,
  });
  const holdsOwn = (firms.data ?? []).some((firm) => firm.direct.length > 0);
  // Who they are, and the version that removing them needs.
  const members = useQuery({
    queryKey: suiteKeys.members(),
    queryFn: ({ signal }) => listMembers({ signal }),
    enabled: holdsOwn,
    retry: false,
  });
  const memberOf = (id: string) => members.data?.find((one) => one.membership_id === id);
  const nameOf = (id: string) => memberOf(id)?.label?.trim() || "Member";
  const [leaving, setLeaving] = useState<Member | null>(null);
  const [endTarget, setEndTarget] = useState<WorkspaceFirm | null>(null);
  const [rowError, setRowError] = useState<{ id: string; message: string } | null>(null);
  const opener = useOpener();

  const setRole = useMutation({
    mutationFn: (input: { firm: WorkspaceFirm; role: string }) =>
      firmApi.setHighestRole(input.firm.firm_id, tenant, input.role),
    onMutate: () => setRowError(null),
    onSuccess: async ({ assignments_lowered: lowered }) => {
      await queryClient.invalidateQueries({ queryKey: key });
      toast.success(
        lowered > 0
          ? `Highest role changed. ${lowered} ${lowered === 1 ? "person was" : "people were"} lowered to it.`
          : "Highest role changed",
      );
    },
    onError: (cause, { firm }) =>
      setRowError({ id: firm.firm_id, message: firmErrorMessage(cause, "ceiling") }),
  });
  const end = useMutation({
    mutationFn: (firm: WorkspaceFirm) => firmApi.endClient(firm.firm_id, tenant),
    onSuccess: async () => {
      setEndTarget(null);
      await queryClient.invalidateQueries({ queryKey: key });
      toast.success("Firm ended");
    },
  });

  const remove = useMutation({
    mutationFn: (member: Member) =>
      endMember(member.membership_id, (memberOf(member.membership_id) ?? member).version),
    onSuccess: () => {
      setLeaving(null);
      toast.success("Person removed");
    },
    onSettled: () =>
      Promise.all([
        queryClient.invalidateQueries({ queryKey: suiteKeys.members() }),
        queryClient.invalidateQueries({ queryKey: key }),
      ]),
  });

  if (firms.isError && !isForbidden(firms.error) && !isNotFound(firms.error)) {
    return (
      <InlineError
        message="We couldn’t load the firms attached to this workspace."
        action={
          <Button size="compact" onClick={() => void firms.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  if (!firms.data || firms.data.length === 0) return null;
  const busy = setRole.isPending ? setRole.variables.firm.firm_id : null;

  return (
    <section aria-labelledby={heading} className="flex flex-col gap-4">
      <SectionTitle id={heading} icon="group">
        Firm
      </SectionTitle>
      <ul className="m-0 flex list-none flex-col p-0" aria-label="Attached firms">
        {firms.data.map((firm) => (
          <li
            key={firm.firm_id}
            className="flex flex-wrap items-center gap-3 border-b border-border py-3"
          >
            <IconChip initials={initialsOf(firm.name)} size="sm" />
            <div className="flex min-w-0 flex-1 flex-col">
              <span className="break-words text-base font-medium text-text">{firm.name}</span>
              <span className="text-xs text-text-2">
                {`${firm.people} ${firm.people === 1 ? "person" : "people"}`}
              </span>
              {rowError?.id === firm.firm_id ? <InlineError message={rowError.message} /> : null}
            </div>
            <div className="flex w-full items-center gap-2 sm:w-auto">
              <Select
                aria-label={`Highest role for ${firm.name}`}
                value={firm.highest_role}
                onValueChange={(role) => {
                  if (role !== firm.highest_role) setRole.mutate({ firm, role });
                }}
                options={roleOptions(firm.highest_role)}
                disabled={busy === firm.firm_id}
                className="min-w-0 flex-1 sm:min-w-menu"
              />
              <Button
                variant="destructive"
                aria-label={`End ${firm.name}`}
                onClick={() => {
                  end.reset();
                  opener.remember();
                  setEndTarget(firm);
                }}
              >
                End
              </Button>
            </div>
            {firm.direct.length > 0 ? (
              <div className="flex w-full flex-col gap-1">
                <p className="m-0 text-sm text-text-2">
                  You let these people of the firm in yourself. They stay if you end it.
                </p>
                <ul
                  className="m-0 flex list-none flex-col p-0"
                  aria-label={`People of ${firm.name} you let in yourself`}
                >
                  {firm.direct.map(({ membership_id: id, role }) => {
                    const member = memberOf(id);
                    const since = formatDate(member?.created_at, { dateStyle: "medium" });
                    return (
                      <li key={id} className="flex min-h-11 items-center gap-3">
                        <span className="flex min-w-0 flex-1 flex-col">
                          <span className="break-words text-sm font-medium text-text">
                            {nameOf(id)}
                          </span>
                          <span className="text-xs text-text-2">
                            {[
                              member?.custom_role_name ?? roleLabel(role),
                              since ? `since ${since}` : null,
                            ]
                              .filter(Boolean)
                              .join(" · ")}
                          </span>
                        </span>
                        <Button
                          size="compact"
                          variant="destructive"
                          aria-label={`Remove ${nameOf(id)}`}
                          disabled={!member}
                          onClick={() => {
                            remove.reset();
                            opener.remember();
                            setLeaving(member!);
                          }}
                        >
                          Remove
                        </Button>
                      </li>
                    );
                  })}
                </ul>
                {members.isError ? (
                  <InlineError
                    message="We couldn’t load who they are."
                    action={
                      <Button size="compact" onClick={() => void members.refetch()}>
                        Try again
                      </Button>
                    }
                  />
                ) : null}
              </div>
            ) : null}
          </li>
        ))}
      </ul>

      <Dialog
        open={endTarget !== null}
        onOpenChange={(open) => {
          if (!open && !end.isPending) setEndTarget(null);
        }}
      >
        <DialogContent
          title={`End ${endTarget?.name ?? "this firm"}?`}
          description={
            endTarget?.direct.length
              ? `The people here through it lose access immediately. ${
                  endTarget.direct.length === 1
                    ? "The person you let in yourself stays."
                    : `The ${endTarget.direct.length} people you let in yourself stay.`
                }`
              : "Its people lose access to this workspace immediately."
          }
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary">Cancel</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                pending={end.isPending}
                onClick={() => endTarget && end.mutate(endTarget)}
              >
                End
              </Button>
            </>
          }
        >
          {end.isError ? <InlineError message={firmErrorMessage(end.error, "end")} /> : null}
        </DialogContent>
      </Dialog>

      <Dialog
        open={leaving !== null}
        onOpenChange={(open) => {
          if (!open && !remove.isPending) setLeaving(null);
        }}
      >
        <DialogContent
          title="Remove this person?"
          description={`${leaving?.label?.trim() || "This member"} loses access immediately.`}
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button disabled={remove.isPending}>Cancel</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                pending={remove.isPending}
                onClick={() => leaving && remove.mutate(leaving)}
              >
                Remove
              </Button>
            </>
          }
        >
          {remove.isError ? <InlineError message={teamErrorMessage(remove.error)} /> : null}
        </DialogContent>
      </Dialog>
    </section>
  );
}
