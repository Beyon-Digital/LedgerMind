//! The tax of a saved draft bill, open to choosing until the bill is
//! registered: its codes, what becomes of its GST, who pays it, and the tax
//! withheld. `draftNeedsTaxReview` is the look taken before registering.

import { useEffect, useRef } from "react";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { CircleAlert } from "@finops/ui/icons";
import { needsTaxReview } from "@finops/api-client";
import { Button, InlineError, Skeleton } from "@finops/ui/primitives";

import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { getDocumentHeader, listDocumentLines } from "../money-in/api";
import { previewTotals } from "../money-in/invoice-changes";
import { useTotalsPreview } from "../money-in/InvoiceTotalsPreview";
import { readIndia } from "../india/useIndia";
import { LineTaxSection } from "./LineTaxSection";
import { WithholdingSection } from "./WithholdingSection";

/** Whether a person should see this draft's tax before it is registered: GST
 * that would go to cost, or a section to choose. An answer that cannot be had
 * counts as yes: the panel then says so and offers to try again. */
export async function draftNeedsTaxReview(
  client: QueryClient,
  tenant: string,
  headerId: string,
): Promise<boolean> {
  try {
    const india = await readIndia(client, tenant);
    if (!india.visible) return false;
    if (india.withholding) return true;
  } catch {
    // Whether India's rules apply is unknown: the draft's own figures say.
  }
  const key = workspaceKeys.moneyDocument(headerId, tenant);
  try {
    const header = await client.fetchQuery({
      queryKey: [...key, "header"],
      queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
    });
    if (!header) return true;
    const preview = await client.fetchQuery({
      queryKey: [...key, "preview-totals", header.row_version],
      queryFn: ({ signal }) => previewTotals(headerId, { signal }),
    });
    return needsTaxReview(preview);
  } catch {
    return true;
  }
}

/** Said when Save stopped to show the tax, and brought into view: on a phone
 * the panel opens above the button that was pressed. */
function CheckTax({ words }: { words: string }): React.JSX.Element {
  const line = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    // Braces matter: a browser may answer with a promise, and an effect's
    // answer is taken for its clean-up.
    line.current?.scrollIntoView?.({ block: "center" });
  }, []);
  return (
    <p ref={line} role="status" className="flex items-center gap-2 text-base font-medium text-text">
      <CircleAlert aria-hidden="true" className="size-5 shrink-0 stroke-icon" />
      <span>{words}</span>
    </p>
  );
}

export function DraftTaxPanel({
  reviewing = false,
  words = "Not saved yet. Check the tax, then save.",
  ...panel
}: {
  tenant: string;
  headerId: string;
  /** Save stopped here so the person sees the tax first. */
  reviewing?: boolean;
  /** What to do next, where the button does not say Save. */
  words?: string;
  onChanged: () => void;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-4">
      {reviewing ? <CheckTax words={words} /> : null}
      <Panel {...panel} />
    </div>
  );
}

function Panel({
  tenant,
  headerId,
  onChanged,
}: {
  tenant: string;
  headerId: string;
  onChanged: () => void;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const documentKey = workspaceKeys.moneyDocument(headerId, tenant);
  const header = useQuery({
    queryKey: [...documentKey, "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const lines = useQuery({
    queryKey: [...documentKey, "lines"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const preview = useTotalsPreview(
    tenant,
    headerId,
    header.data?.row_version ?? 0,
    header.data != null,
  );
  if (header.isError || lines.isError) {
    return (
      <InlineError
        message={`Couldn’t load the tax for this draft. ${queryError(header.error ?? lines.error)}`}
        action={
          <Button
            size="compact"
            onClick={() => {
              void header.refetch();
              void lines.refetch();
            }}
          >
            Try again
          </Button>
        }
      />
    );
  }
  if (!header.data || !lines.data) {
    return (
      <div role="status" aria-label="Loading tax" className="flex flex-col gap-3">
        <Skeleton className="h-6 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  }
  const target = {
    headerId,
    version: header.data.row_version,
    bookId: header.data.book_id,
  };
  const changed = async () => {
    await invalidateMoneyInWrites(queryClient, tenant);
    onChanged();
  };
  return (
    <div className="flex flex-col gap-6">
      <LineTaxSection
        target={target}
        currency={header.data.currency}
        lines={lines.data}
        query={preview}
        action="register"
        onChanged={changed}
      />
      {preview.data ? (
        <WithholdingSection
          kind="bill"
          preview={preview.data}
          partyId={header.data.party_id}
          currency={header.data.currency}
          target={target}
          onChanged={changed}
        />
      ) : null}
    </div>
  );
}
