//! `screen.invoice-review` — the decision checkpoint: render the stored
//! draft, show exactly what issuing will freeze (net, tax by component and
//! gross from `commercial/preview_totals`, the server calculator), then
//! `commercial.document.issue` → `invoice-issued`. Nothing is added up here.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useState } from "react";

import { PageHeader } from "@finops/ui";
import { Button, Dialog, DialogClose, DialogContent, InlineError } from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { navigate, replace } from "../../lib/router";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { LineTaxSection } from "../suite/LineTaxSection";
import { WithholdingSection } from "../suite/WithholdingSection";
import {
  codeWordsOf,
  describeTaxRefusal,
  taxDateLabel,
  type DescribedRefusal,
} from "../suite/lineTax";
import { saveDraftTax, TaxSaveError } from "../suite/lineTaxApi";
import {
  discardInvoiceDraft,
  getDocumentHeader,
  issueInvoice,
  listCommercialContacts,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
} from "./api";
import { documentPath, documentWords } from "./kinds";
import { documentRef, todayIsoDate } from "./model";
import { InvoiceTotalsPreview, useTotalsPreview } from "./InvoiceTotalsPreview";
import {
  DecisionBar,
  DocumentLines,
  Facts,
  LaneLoading,
  LoadFailed,
  PAGE,
  partyName,
  SectionCard,
  StatusPill,
} from "./shared";

export function InvoiceReviewPage({
  tenant,
  headerId,
}: {
  tenant: string;
  headerId: string;
}): React.JSX.Element {
  const [error, setError] = useState("");
  const [refusal, setRefusal] = useState<DescribedRefusal | null>(null);
  const [taxNotice, setTaxNotice] = useState("");
  const [requestedOrdinal, setRequestedOrdinal] = useState<number | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const queryClient = useQueryClient();
  const clearRequest = useCallback(() => setRequestedOrdinal(null), []);

  const headerQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const linesQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "lines"],
    staleTime: stale.feed,
    enabled: headerQuery.data != null,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const header = headerQuery.data;
  const words = documentWords(header?.kind);
  const path = (screen?: "issued" | "edit") => documentPath(header?.kind, headerId, screen);
  const lines = linesQuery.data ?? [];
  const previewQuery = useTotalsPreview(
    tenant,
    headerId,
    header?.row_version ?? 0,
    header?.status === "DRAFT",
  );
  const previewLines = new Map((previewQuery.data?.lines ?? []).map((l) => [l.line_key, l]));

  const issues = useAttempt("commercial.document.issue");
  const discards = useAttempt("commercial.document.discard");
  const issue = useMutation({
    mutationFn: () => {
      const input = {
        header_id: headerId,
        expected_version: header?.row_version ?? 0,
        book_id: header?.book_id ?? "",
        accounting_date: todayIsoDate(),
        issue_date: todayIsoDate(),
      };
      return issues.hold(input, (key) => issueInvoice(input, key));
    },
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const discard = useMutation({
    mutationFn: () =>
      discards.hold([headerId, header?.row_version], (key) =>
        discardInvoiceDraft(headerId, header?.row_version ?? 0, header?.book_id ?? null, key),
      ),
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  /** After the draft's tax changed: an earlier refusal is out of date. */
  const refreshDraft = async () => {
    setRefusal(null);
    setTaxNotice("");
    await invalidateMoneyInWrites(queryClient, tenant);
  };

  /** A refusal of the tax rules shows as its sentence with the action that
   * fixes it; any other failure shows as the server worded it. */
  const showFailure = (text: string) => {
    const described = describeTaxRefusal(text, {
      action: "issue",
      codeWords: previewQuery.data ? codeWordsOf(previewQuery.data) : undefined,
    });
    setRefusal(described);
    setError(described ? "" : text);
  };

  const reviewTax = useMutation({
    mutationFn: async (date: string) => {
      await saveDraftTax(
        { headerId, version: header?.row_version ?? 0, bookId: header?.book_id ?? null },
        { tax_date: date },
        { action: "issue" },
      );
      await refreshDraft();
      return date;
    },
    onSuccess: (date) => {
      setRefusal(null);
      setTaxNotice(`Tax recalculated for ${taxDateLabel(date)}`);
    },
    onError: (reason) =>
      setError(reason instanceof TaxSaveError ? reason.message : queryError(reason)),
  });

  const onIssue = async () => {
    setError("");
    setRefusal(null);
    setTaxNotice("");
    try {
      const result = await issue.mutateAsync();
      if (!receiptSucceeded(result)) {
        showFailure(receiptError(result));
        return;
      }
      navigate(path("issued"));
    } catch (reason) {
      showFailure(queryError(reason));
    }
  };

  const onDiscard = async () => {
    setError("");
    try {
      const result = await discard.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(receiptError(result));
        return;
      }
      navigate(words.list);
    } catch (reason) {
      setError(queryError(reason));
    }
  };

  if (headerQuery.isLoading) {
    return (
      <div className={PAGE}>
        <PageHeader title="Review" />
        <LaneLoading />
      </div>
    );
  }
  if (headerQuery.isError) {
    return (
      <div className={PAGE}>
        <PageHeader title="Review" />
        <LoadFailed
          what="this draft"
          error={queryError(headerQuery.error)}
          onRetry={() => void headerQuery.refetch()}
        />
      </div>
    );
  }
  if (!header) {
    return (
      <div className={PAGE}>
        <PageHeader title="Review" />
        <InlineError message="This draft was discarded or doesn’t exist." />
      </div>
    );
  }
  if (header.status !== "DRAFT") {
    // Already issued/voided — the review step is moot; send to the detail.
    // Replaced, so Back from there does not land here and bounce forward again.
    replace(path());
    return <div className={PAGE} />;
  }

  return (
    <div className={PAGE}>
      <PageHeader
        title={`Review ${words.noun}`}
        actions={<StatusPill label="Draft" tone="neutral" />}
      />

      <SectionCard icon="receipt" title={documentRef(header)}>
        <Facts
          items={[
            ["Customer", partyName(contactsQuery.data, header.party_id)],
            ["Currency", header.currency],
            ["Due date", header.due_date ? shortDate(header.due_date) : "On receipt"],
            header.memo && ["Memo", header.memo],
          ]}
        />
      </SectionCard>

      <SectionCard icon="tasks" title="Lines">
        <DocumentLines
          lines={lines}
          currency={header.currency}
          loading={linesQuery.isLoading}
          error={linesQuery.error ? queryError(linesQuery.error) : null}
          onRetry={() => void linesQuery.refetch()}
          amountOf={(line) => previewLines.get(line.line_id)?.gross}
        />
      </SectionCard>

      <LineTaxSection
        target={{ headerId, version: header.row_version, bookId: header.book_id }}
        currency={header.currency}
        lines={lines}
        query={previewQuery}
        action="issue"
        errorShownElsewhere
        onChanged={refreshDraft}
        requestedOrdinal={requestedOrdinal}
        onRequestHandled={clearRequest}
      />

      <InvoiceTotalsPreview query={previewQuery} currency={header.currency} lines={lines} />

      {previewQuery.data && header.kind === "INVOICE" ? (
        <WithholdingSection
          kind="invoice"
          preview={previewQuery.data}
          partyId={header.party_id}
          currency={header.currency}
          target={{ headerId, version: header.row_version, bookId: header.book_id }}
          onChanged={refreshDraft}
        />
      ) : null}

      {refusal ? (
        <InlineError
          message={refusal.sentence}
          action={
            refusal.action?.kind === "choose_code" ? (
              <Button
                size="compact"
                onClick={() =>
                  refusal.action?.kind === "choose_code" &&
                  setRequestedOrdinal(refusal.action.ordinal)
                }
              >
                {refusal.action.label}
              </Button>
            ) : refusal.action?.kind === "review_date" ? (
              <Button
                size="compact"
                disabled={reviewTax.isPending}
                onClick={() =>
                  refusal.action?.kind === "review_date" && reviewTax.mutate(refusal.action.date)
                }
              >
                {refusal.action.label}
              </Button>
            ) : undefined
          }
        />
      ) : null}
      {taxNotice ? (
        <p role="status" className="text-sm text-text-2">
          {taxNotice}
        </p>
      ) : null}
      {error && !confirmDiscard ? <InlineError message={error} /> : null}

      <Dialog
        open={confirmDiscard}
        onOpenChange={(open) => {
          if (discard.isPending) return;
          setError("");
          setConfirmDiscard(open);
        }}
      >
        <DialogContent
          title="Permanently discard this draft?"
          size="sm"
          footer={
            <>
              <DialogClose asChild>
                <Button disabled={discard.isPending}>Keep draft</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                pending={discard.isPending}
                onClick={() => void onDiscard()}
              >
                Discard
              </Button>
            </>
          }
        >
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      </Dialog>

      <DecisionBar
        note={
          header.kind === "QUOTE"
            ? "Issuing assigns the quote number."
            : "Issuing assigns the invoice number and posts revenue."
        }
      >
        <Button variant="ghost" onClick={() => navigate(path("edit"))}>
          Edit
        </Button>
        <Button
          variant="destructive"
          onClick={() => {
            setError("");
            setConfirmDiscard(true);
          }}
        >
          Discard
        </Button>
        <Button
          variant="primary"
          onClick={() => void onIssue()}
          pending={issue.isPending}
          disabled={!previewQuery.isSuccess || previewQuery.isPlaceholderData}
        >
          Issue {words.noun}
        </Button>
      </DecisionBar>
    </div>
  );
}
