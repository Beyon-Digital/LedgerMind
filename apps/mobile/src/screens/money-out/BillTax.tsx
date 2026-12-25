//! The tax of a bill that is not in the books yet: each line's code, whether
//! its GST can be claimed and why not, and what reverse charge and TDS come to.
//! A person may claim a line's GST with a reason, and pick a code for a line
//! the rules could not settle.

import React, { useState } from "react";
import {
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { Notice } from "@finops/ui-native";

import { CommandSheet, ReasonAndDate } from "../../components/command-sheet";
import {
  REASON_MIN,
  creditRefusal,
  setLineCredit,
  unclaimedLines,
} from "../../lib/india-tax";
import { useCan } from "../../lib/items";
import { workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  getDocumentHeader,
  getDraftTaxPreview,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
  saveLineTaxChoice,
} from "../money/api";
import { LineTaxCard } from "../money/LineTaxCard";
import { taxView, type LineTaxRow } from "../money/lineTaxView";
import { useSalesCommand } from "../sales/parts";

const queries = (tenant: string, headerId: string) => {
  const key = workspaceKeys.moneyDocument(headerId, tenant);
  return {
    header: {
      queryKey: [...key, "header"],
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        getDocumentHeader(headerId, { signal }),
    },
    lines: {
      queryKey: [...key, "lines"],
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        listDocumentLines(headerId, { signal }),
    },
    preview: {
      queryKey: [...key, "tax"],
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        getDraftTaxPreview(headerId, { signal }),
    },
  };
};

/** Whether saving this draft would turn GST into cost without anybody having
 * said so. Read fresh, and left in the cache for the card. */
export async function hasUnclaimedGst(
  client: QueryClient,
  tenant: string,
  headerId: string,
): Promise<boolean> {
  const { lines, preview } = queries(tenant, headerId);
  const [rows, tax] = await Promise.all([
    client.fetchQuery(lines),
    client.fetchQuery(preview),
  ]);
  return unclaimedLines(tax, rows).length > 0;
}

export function BillTax({
  headerId,
  editable = true,
  onChanged,
}: {
  headerId: string;
  /** Its tax can still change: nobody has been asked to approve it. */
  editable?: boolean;
  onChanged?: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const can = useCan();
  const read = queries(tenant, headerId);
  const header = useQuery(read.header);
  const lines = useQuery(read.lines);
  const preview = useQuery(read.preview);
  const refresh = () =>
    client.invalidateQueries({
      queryKey: workspaceKeys.moneyDocument(headerId, tenant),
    });

  const save = useMutation({
    mutationFn: async ({ row, code }: { row: LineTaxRow; code: string }) => {
      const result = await saveLineTaxChoice(
        tenant,
        {
          header_id: headerId,
          expected_version: header.data!.row_version,
          lines: lines.data!,
          preview: preview.data!,
          ordinal: row.ordinal,
          code,
        },
        header.data!.book_id,
      );
      if (!receiptSucceeded(result)) throw new Error(receiptError(result));
    },
    onSuccess: onChanged,
    onSettled: refresh,
  });

  const [claiming, setClaiming] = useState<LineTaxRow | null>(null);
  const [reason, setReason] = useState("");
  const undo = claiming?.credit?.change === "undo";
  const claim = useSalesCommand({
    prefix: "bill-input-credit",
    run: (key) =>
      setLineCredit(
        {
          headerId,
          version: header.data!.row_version,
          bookId: header.data!.book_id,
          lines: lines.data!,
          preview: preview.data!,
          ordinal: claiming!.ordinal,
          reason: undo ? null : reason,
        },
        key,
      ),
    fallback: "It was not changed.",
    words: creditRefusal,
    success: undo ? "Left to the rules" : "GST claimed",
    onDone: async () => {
      setClaiming(null);
      setReason("");
      await refresh();
      onChanged?.();
    },
  });

  const error = header.error ?? lines.error ?? preview.error;
  const inCost =
    editable && lines.data && preview.data
      ? unclaimedLines(preview.data, lines.data).length
      : 0;
  const busy =
    header.isFetching ||
    lines.isFetching ||
    preview.isFetching ||
    save.isPending;
  return (
    <>
      {inCost > 0 ? (
        <Notice tone="warning">
          {inCost === 1
            ? "The GST of one line will not be claimed."
            : `The GST of ${inCost} lines will not be claimed.`}
        </Notice>
      ) : null}
      <LineTaxCard
        view={
          preview.data && lines.data
            ? taxView(lines.data, preview.data, header.data?.currency)
            : null
        }
        currency={header.data?.currency ?? ""}
        loading={header.isLoading || lines.isLoading || preview.isLoading}
        error={error ? queryError(error) : null}
        onRetry={() => {
          void header.refetch();
          void lines.refetch();
          void preview.refetch();
        }}
        savingLineId={save.isPending ? save.variables.row.lineId : null}
        disabled={busy || !editable}
        onSave={(row, code) => save.mutate({ row, code })}
        onCredit={
          editable && can("commercial.document.update")
            ? setClaiming
            : undefined
        }
      />
      {save.error ? (
        <Notice tone="danger">
          {creditRefusal(save.error) ?? queryError(save.error)}
        </Notice>
      ) : null}
      <CommandSheet
        open={claiming !== null}
        title={
          undo
            ? `Stop claiming the GST of line ${claiming?.ordinal}?`
            : `Claim the GST of line ${claiming?.ordinal ?? ""}`
        }
        detail={undo ? undefined : (claiming?.credit?.label ?? undefined)}
        confirm={undo ? "Stop claiming" : "Claim"}
        command={claim}
        ready={!busy && (undo || reason.trim().length >= REASON_MIN)}
        onClose={() => {
          setClaiming(null);
          setReason("");
        }}
      >
        {(locked) =>
          undo ? null : (
            <ReasonAndDate
              reason={reason}
              onReason={setReason}
              locked={locked}
              placeholder={`At least ${REASON_MIN} characters`}
            />
          )
        }
      </CommandSheet>
    </>
  );
}
