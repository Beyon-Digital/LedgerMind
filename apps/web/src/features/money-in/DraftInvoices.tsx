//! A draft's two doors: reopen it in the editor, or discard it. Drafts are rows
//! of their document's list; discarding is confirmed because it cannot be undone.

import { useMutation, useQueryClient } from "@tanstack/react-query";
import * as React from "react";

import { Button, Dialog, DialogClose, DialogContent, InlineError } from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { suiteKeys } from "../suite/api";
import { discardInvoiceDraft, receiptError, receiptSucceeded } from "./api";

/** Where a draft is reopened. Same screen InvoiceNewPage is mounted on. */
export function draftEditPath(headerId: string, base = "/app/money/invoices"): string {
  return `${base}/${headerId}/edit`;
}

export function DiscardDraft({
  row,
}: {
  row: {
    header_id: string;
    row_version: number;
    party_name: string | null;
    temporary_ref: string;
  };
}): React.JSX.Element {
  const party = row.party_name?.trim() || "No customer yet";
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const queryClient = useQueryClient();
  const [confirming, setConfirming] = React.useState(false);
  const attempt = useAttempt("commercial.document.discard");
  const discard = useMutation({
    mutationFn: async () => {
      const result = await attempt.hold([row.header_id, row.row_version], (key) =>
        discardInvoiceDraft(row.header_id, row.row_version, book.data ?? null, key),
      );
      if (!receiptSucceeded(result)) throw new Error(receiptError(result));
    },
    onSuccess: async () => {
      setConfirming(false);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: suiteKeys.root() }),
        queryClient.invalidateQueries({ queryKey: workspaceKeys.moneyIn(tenant) }),
        queryClient.invalidateQueries({
          queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
        }),
      ]);
    },
  });
  return (
    <>
      <Button
        variant="ghost"
        size="compact"
        aria-label={`Discard draft ${row.temporary_ref}`}
        onClick={() => {
          discard.reset();
          setConfirming(true);
        }}
      >
        Discard
      </Button>
      <Dialog open={confirming} onOpenChange={setConfirming}>
        <DialogContent
          title="Permanently discard this draft?"
          description={`${party} · ${row.temporary_ref}`}
          size="sm"
          footer={
            <>
              <DialogClose asChild>
                <Button>Keep draft</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={discard.isPending}
                onClick={() => discard.mutate()}
              >
                {discard.isPending ? "Discarding" : "Discard draft"}
              </Button>
            </>
          }
        >
          {discard.isError ? (
            <InlineError
              message={
                discard.error instanceof Error
                  ? discard.error.message
                  : "The draft could not be discarded."
              }
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </>
  );
}
