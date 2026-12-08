//! Possible duplicates of a party and the merge that resolves them. A merge
//! keeps both histories: the merged-away record becomes inactive and its id
//! resolves to the survivor; no posted document is rewritten.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  IconChip,
  InlineError,
} from "@finops/ui/primitives";

import {
  mergeParties,
  newAttemptKey,
  suiteKeys,
  type PartyDuplicate,
  type PartyRecord,
} from "../suite/api";
import { workspaceKeys } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { duplicateReasons, mergeReasonText, partyInitials } from "./partyModel";

export function recordHref(kind: "CUSTOMER" | "VENDOR", partyId: string): string {
  return `/app/tools/${kind === "CUSTOMER" ? "customers" : "vendors"}/${encodeURIComponent(partyId)}`;
}

/** Candidates for a draft or a saved party. Links open the other record. */
export function DuplicateList({
  items,
  kind,
  action,
}: {
  items: readonly PartyDuplicate[];
  kind: "CUSTOMER" | "VENDOR";
  action?: (item: PartyDuplicate) => React.ReactNode;
}) {
  return (
    <ul className="m-0 flex list-none flex-col p-0">
      {items.map((d) => (
        <li
          key={d.party_id}
          className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0"
        >
          <div className="flex min-w-0 items-center gap-3">
            <IconChip initials={partyInitials(d.display_name)} size="sm" />
            <div className="flex min-w-0 flex-col gap-1">
              <Link
                href={recordHref(kind, d.party_id)}
                className="text-sm font-medium text-accent hover:underline"
              >
                {d.display_name}
              </Link>
              <span className="text-xs text-text-3">
                {duplicateReasons(d.reasons)}
                {d.status === "INACTIVE" ? " · Inactive" : ""}
              </span>
            </div>
          </div>
          {action ? action(d) : null}
        </li>
      ))}
    </ul>
  );
}

export function MergeDialog({
  party,
  other,
  kind,
  open,
  onOpenChange,
}: {
  party: PartyRecord;
  other: PartyDuplicate;
  kind: "CUSTOMER" | "VENDOR";
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const [keep, setKeep] = useState<"this" | "other">("this");
  const [error, setError] = useState<string | null>(null);
  const attempt = useRef(newAttemptKey("party-merge"));
  const keptName = keep === "this" ? party.display_name : other.display_name;
  const goneName = keep === "this" ? other.display_name : party.display_name;

  const merge = useMutation({
    meta: { success: "Contacts merged" },
    mutationFn: () => {
      const here = { party_id: party.party_id, row_version: party.row_version };
      const there = { party_id: other.party_id, row_version: other.row_version };
      return keep === "this"
        ? mergeParties(there, here, attempt.current)
        : mergeParties(here, there, attempt.current);
    },
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: suiteKeys.root() }),
        client.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
      ]);
    },
  });

  const run = async () => {
    setError(null);
    try {
      await merge.mutateAsync();
      onOpenChange(false);
      navigate(recordHref(kind, keep === "this" ? party.party_id : other.party_id));
    } catch (reason) {
      const text = reason instanceof Error ? reason.message : "";
      setError(mergeReasonText(text) ?? (text || "The merge could not be completed."));
    }
  };

  return (
    <Dialog open={open} onOpenChange={(next) => (merge.isPending ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title="Merge records"
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={merge.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button variant="primary" disabled={merge.isPending} onClick={() => void run()}>
                {merge.isPending ? "Merging…" : "Merge"}
              </Button>
            </>
          }
        >
          <fieldset className="flex flex-col gap-2">
            <legend className="text-sm font-medium text-text">Keep</legend>
            {(
              [
                ["this", party.display_name],
                ["other", other.display_name],
              ] as const
            ).map(([value, name]) => (
              <label key={value} className="flex min-h-10 items-center gap-2 text-base text-text">
                <input
                  type="radio"
                  name="merge-keep"
                  className="size-4 accent-accent"
                  checked={keep === value}
                  onChange={() => setKeep(value)}
                />
                <IconChip initials={partyInitials(name)} size="sm" tone="muted" />
                {name}
              </label>
            ))}
          </fieldset>
          <p className="m-0 text-sm text-text-2">
            {goneName} becomes inactive and merges into {keptName}.
          </p>
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
