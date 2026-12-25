//! The "Firm" card for a workspace's owner: the accounting firms attached to
//! the open workspace, the highest role each firm's people may hold here, and
//! End. Lowering the highest role lowers anyone above it at once; End takes
//! the firm's people off the workspace.
//!
//! It draws nothing when no firm is attached, for anyone who is not the owner
//! (the server answers 403) and in the local runtime, so it can be mounted
//! unconditionally.

import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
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
import { initialsOf, roleLabel } from "../settings/team-roles";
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
              <span className="truncate text-base font-medium text-text">{firm.name}</span>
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
          description="Its people lose access to this workspace immediately."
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
    </section>
  );
}
