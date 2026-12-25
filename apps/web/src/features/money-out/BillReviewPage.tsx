import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Badge,
  Button,
  ErrorState,
  FormField,
  MoneyText,
  PageHeader,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import type { IconName } from "@finops/icons";
import { IconChip, Skeleton } from "@finops/ui/primitives";
import { accountingApi } from "../../lib/accounting-api";
import { useCopilotRecord } from "../../app/copilot-context";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { getDocumentHeader, listDocumentLines } from "../money-in/api";
import { SectionCard } from "../money-in/shared";
import { useTotalsPreview } from "../money-in/InvoiceTotalsPreview";
import { usePayBill } from "../paying/usePayBill";
import { IssuedCredit } from "../india/IssuedCredit";
import { LineTaxSection } from "../suite/LineTaxSection";
import { WithholdingSection } from "../suite/WithholdingSection";
import type { ExecutionResult } from "@finops/api-client";
import { failureMessage, succeeded } from "../suite/api";
import { BillMatchSection } from "../purchases/BillMatchSection";
import { postRefusal } from "../purchases/matchErrors";
import { useBillMatch } from "../purchases/matchData";
import {
  cancelBill,
  decideBill,
  moneyOutReads,
  postBill,
  submissionKey,
  submitBill,
  type BillEvent,
} from "./api";

function isRecordedResult(value: unknown): value is ExecutionResult {
  return typeof value === "object" && value !== null && "receipt" in value;
}

function today(): string {
  return new Date().toISOString().slice(0, 10);
}

const EVENT_LABELS: Record<string, string> = {
  REGISTERED: "Registered",
  SUBMITTED: "Submitted for approval",
  APPROVED: "Approved",
  REJECTED: "Rejected",
  POSTED: "Posted to the books",
  CANCELLED: "Cancelled",
  DUPLICATE_CONFIRMED: "Confirmed a duplicate",
  DUPLICATE_CLEARED: "Cleared — not a duplicate",
};

const EVENT_ICONS: Record<string, IconName> = {
  REGISTERED: "inbox",
  SUBMITTED: "send",
  APPROVED: "check",
  REJECTED: "error",
  POSTED: "book",
  CANCELLED: "close",
  DUPLICATE_CONFIRMED: "copy",
  DUPLICATE_CLEARED: "copy",
};

function EventRow({ event }: { event: BillEvent }): React.JSX.Element {
  return (
    <div
      style={{
        display: "flex",
        alignItems: "center",
        gap: 12,
        padding: "8px 0",
        borderBottom: "1px solid var(--lm-border-default)",
      }}
    >
      <IconChip icon={EVENT_ICONS[event.kind] ?? "clock"} size="sm" />
      <div>
        <Text as="div" variant="smallMedium" color="primary">
          {EVENT_LABELS[event.kind] ?? event.kind.replace(/_/g, " ")}
        </Text>
        <Text as="div" variant="caption" color="tertiary">
          {event.created_at ? shortDate(event.created_at) : ""} · seq {event.seq}
        </Text>
      </div>
    </div>
  );
}

/** screen.bill-review — "Review a bill" (decision layout). Actions follow
 * the bill's lifecycle; every one posts a v2 command and the screen only
 * shows the refetched server state — no optimistic success. */
export function BillReviewPage({ billId }: { billId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill", billId],
    queryFn: () => moneyOutReads.getBill(billId),
    staleTime: stale.feed,
  });
  const vendors = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "VENDOR"],
    queryFn: ({ signal }) => accountingApi.contacts({ kind: "VENDOR", signal }),
    staleTime: stale.accounts,
  });
  const bill = detail.data?.bill ?? null;
  const pay = usePayBill(bill);
  const documentKey = workspaceKeys.moneyDocument(bill?.header_id ?? "none", tenant);
  const headerQuery = useQuery({
    queryKey: [...documentKey, "header"],
    enabled: bill != null,
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(bill?.header_id ?? "", { signal }),
  });
  const linesQuery = useQuery({
    queryKey: [...documentKey, "lines"],
    enabled: bill != null,
    staleTime: stale.feed,
    queryFn: ({ signal }) => listDocumentLines(bill?.header_id ?? "", { signal }),
  });
  const taxHeader = headerQuery.data ?? null;
  // The tax of a bill still waiting to be posted. Once posted its figures are
  // the document's own, not a fresh calculation.
  const showTax = bill != null && taxHeader?.status === "DRAFT";
  const taxPreview = useTotalsPreview(
    tenant,
    bill?.header_id ?? "none",
    taxHeader?.row_version ?? 0,
    showTax,
  );
  const taxTarget = {
    headerId: taxHeader?.header_id ?? "",
    version: taxHeader?.row_version ?? 0,
    bookId: taxHeader?.book_id ?? null,
  };
  // An approval is for this exact bill, so its tax settles once it is asked for.
  const undecided = bill?.lifecycle === "RECEIVED";
  const taxChanged = () => invalidateMoneyInWrites(queryClient, tenant);
  const match = useBillMatch(billId);
  const matchPending = match.data?.status === "PENDING_TOLERANCE";
  const vendorName =
    vendors.data?.contacts.find((c) => c.party_id === bill?.party_id)?.name ?? "Vendor on file";
  // Copilot can be asked about this bill once it has loaded (requirement 7.3).
  useCopilotRecord(
    bill
      ? {
          kind: "bill",
          id: billId,
          label: `${bill.document_number ?? bill.vendor_reference} from ${vendorName}`,
        }
      : null,
  );
  const [accountingDate, setAccountingDate] = useState(today());
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState("");
  const [notice, setNotice] = useState("");

  const refresh = async () => {
    await queryClient.invalidateQueries({
      queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
    });
    await detail.refetch();
  };

  const act = async (label: string, fn: () => Promise<unknown>) => {
    setBusy(label);
    setNotice("");
    try {
      const outcome = await fn();
      // A command can answer with a recorded refusal (DENIED or FAILED); that is
      // not a success, so say why instead of reloading as if it had worked.
      if (isRecordedResult(outcome) && !succeeded(outcome)) {
        throw new Error(failureMessage(outcome));
      }
      await refresh();
    } catch (e) {
      setNotice(postRefusal(e, queryError(e)));
    } finally {
      setBusy("");
    }
  };

  if (detail.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Review a bill" />
        <ErrorState
          title="Couldn't load the bill"
          body={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
        />
      </div>
    );
  }
  if (!bill) {
    return (
      <div className="lm-page">
        <PageHeader title="Review a bill" />
        {detail.isLoading ? (
          <div role="status" aria-label="Loading the bill" className="lm-grid-2">
            <div className="flex flex-col gap-4">
              <Skeleton className="h-24 w-full" />
              <Skeleton className="h-48 w-full" />
            </div>
            <div className="flex flex-col gap-4">
              <Skeleton className="h-32 w-full" />
            </div>
          </div>
        ) : null}
      </div>
    );
  }

  const terminal = ["POSTED", "REJECTED", "CANCELLED", "DUPLICATE"].includes(bill.lifecycle);

  return (
    <div className="lm-page">
      <PageHeader
        title="Review a bill"
        subtitle={vendorName}
        actions={
          <Badge
            tone={
              bill.lifecycle === "POSTED"
                ? "success"
                : bill.lifecycle === "APPROVED"
                  ? "warning"
                  : bill.lifecycle === "REJECTED" || bill.lifecycle === "DUPLICATE"
                    ? "danger"
                    : "accent"
            }
          >
            {bill.lifecycle}
          </Badge>
        }
      />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
        </Surface>
      ) : null}
      {bill.duplicate_state === "SUSPECT" ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <span className="flex items-center gap-3">
              <IconChip icon="warning" size="sm" />
              <Text variant="smallMedium" color="primary">
                Possible duplicate
              </Text>
            </span>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => navigate(`/app/money/bills/${bill.bill_id}/duplicate`)}
            >
              Review duplicates
            </Button>
          </div>
        </Surface>
      ) : null}
      <div className="lm-grid-2">
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <SectionCard
            icon="receipt"
            title="Bill"
            subtitle={bill.document_number ?? "Not posted yet"}
          >
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              {[
                ["Vendor", vendorName],
                ["Vendor reference", bill.vendor_reference],
                ["Invoice date", shortDate(bill.vendor_invoice_date)],
                ["Planned accounting date", bill.planned_accounting_date ?? "—"],
                ["Book", bill.book_id ? `${bill.book_id.slice(0, 8)}…` : "—"],
              ].map(([label, value]) => (
                <div
                  key={label}
                  style={{ display: "flex", justifyContent: "space-between", gap: 12 }}
                >
                  <Text variant="small" color="tertiary">
                    {label}
                  </Text>
                  <Text variant="smallMedium" color="primary">
                    {value}
                  </Text>
                </div>
              ))}
              <div style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
                <Text variant="small" color="tertiary">
                  Declared total
                </Text>
                <MoneyText
                  amount={bill.declared_total}
                  currency={bill.currency}
                  variant="bodyMedium"
                />
              </div>
            </div>
            {bill.evidence_id ? (
              <Button
                variant="ghost"
                size="sm"
                icon="file"
                onClick={() => navigate(`/app/money/evidence/${bill.evidence_id}`)}
              >
                View document
              </Button>
            ) : null}
          </SectionCard>
          <SectionCard icon="clock" title="History">
            {(detail.data?.events ?? []).length === 0 ? (
              <Text variant="small" color="tertiary">
                No events yet.
              </Text>
            ) : (
              (detail.data?.events ?? []).map((event) => (
                <EventRow key={event.event_id} event={event} />
              ))
            )}
          </SectionCard>
          <BillMatchSection bill={bill} />
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <SectionCard icon="arrow" title="Next step">
            <div className="lm-form">
              {bill.lifecycle === "RECEIVED" ? (
                <>
                  <FormField label="Accounting date" required>
                    <TextField
                      type="date"
                      value={accountingDate}
                      onChange={(event) => setAccountingDate(event.target.value)}
                    />
                  </FormField>
                  <Button
                    onClick={() =>
                      void act("submit", () =>
                        submitBill(
                          bill.bill_id,
                          accountingDate,
                          submissionKey("payables.bill.submit", { billId, accountingDate }),
                        ),
                      )
                    }
                    loading={busy === "submit"}
                  >
                    Submit for approval
                  </Button>
                </>
              ) : null}
              {bill.lifecycle === "SUBMITTED" ? (
                <>
                  <div style={{ display: "flex", gap: 8 }}>
                    <Button
                      onClick={() =>
                        void act("approve", () =>
                          decideBill(
                            bill.bill_id,
                            "APPROVE",
                            reason || null,
                            submissionKey("payables.bill.decide", { billId, d: "APPROVE" }),
                          ),
                        )
                      }
                      loading={busy === "approve"}
                    >
                      Approve
                    </Button>
                    <Button
                      variant="danger"
                      onClick={() =>
                        void act("reject", () =>
                          decideBill(
                            bill.bill_id,
                            "REJECT",
                            reason || null,
                            submissionKey("payables.bill.decide", { billId, d: "REJECT" }),
                          ),
                        )
                      }
                      loading={busy === "reject"}
                    >
                      Reject
                    </Button>
                  </div>
                </>
              ) : null}
              {bill.lifecycle === "APPROVED" ? (
                <>
                  <FormField label="Accounting date" required>
                    <TextField
                      type="date"
                      value={bill.planned_accounting_date ?? accountingDate}
                      onChange={(event) => setAccountingDate(event.target.value)}
                      disabled={!!bill.planned_accounting_date}
                    />
                  </FormField>
                  <Button
                    disabled={!book.data || matchPending}
                    onClick={() =>
                      void act("post", async () => {
                        // `payables.bill.post` validates expected_version
                        // against the commercial HEADER's row_version —
                        // `bill_json` carries the bill's own version, so the
                        // header version must come from commercial/get_header.
                        const header = await moneyOutReads.getCommercialHeader(bill.header_id);
                        const expectedVersion = Number(header.row_version);
                        if (!Number.isFinite(expectedVersion)) {
                          throw new Error("Couldn't read the document version to post against.");
                        }
                        return postBill(
                          {
                            bill_id: bill.bill_id,
                            header_id: bill.header_id,
                            book_id: bill.book_id ?? book.data!,
                            accounting_date: bill.planned_accounting_date ?? accountingDate,
                            expected_version: expectedVersion,
                          },
                          submissionKey("payables.bill.post", {
                            billId,
                            v: expectedVersion,
                          }),
                        );
                      })
                    }
                    loading={busy === "post"}
                  >
                    Post to the books
                  </Button>
                  <Text variant="caption" color="tertiary">
                    {matchPending
                      ? "Decide the purchase order match first."
                      : "Posting opens the payable without paying it."}
                  </Text>
                </>
              ) : null}
              {bill.lifecycle === "POSTED" ? (
                <>
                  {pay.href ? (
                    <Button onClick={() => navigate(pay.href!)}>Pay this bill</Button>
                  ) : null}
                  <Button
                    variant={pay.href ? "secondary" : "primary"}
                    onClick={() => navigate(`/app/money/bills/${bill.bill_id}/approved`)}
                  >
                    Open the approved bill
                  </Button>
                </>
              ) : null}
              {terminal && bill.lifecycle !== "POSTED" ? (
                <Text variant="small" color="secondary">
                  No further actions.
                </Text>
              ) : null}
              {!terminal ? (
                <>
                  <FormField label="Note / reason">
                    <TextField
                      value={reason}
                      placeholder="Required to cancel"
                      onChange={(event) => setReason(event.target.value)}
                    />
                  </FormField>
                  <Button
                    variant="ghost"
                    disabled={!reason.trim()}
                    onClick={() =>
                      void act("cancel", () =>
                        cancelBill(
                          bill.bill_id,
                          reason,
                          submissionKey("payables.bill.cancel", { billId, reason }),
                        ),
                      )
                    }
                    loading={busy === "cancel"}
                  >
                    Cancel bill
                  </Button>
                </>
              ) : null}
            </div>
          </SectionCard>
        </div>
      </div>
      {bill.lifecycle === "POSTED" ? <IssuedCredit headerId={bill.header_id} /> : null}
      {showTax && taxHeader && linesQuery.data ? (
        <div className="flex max-w-reading flex-col gap-6">
          <LineTaxSection
            target={taxTarget}
            currency={taxHeader.currency}
            lines={linesQuery.data}
            query={taxPreview}
            action="register"
            readOnly
            readOnlyNote={undecided ? "Tax codes are locked." : "This bill’s tax is locked."}
            creditEditable={undecided}
            onChanged={taxChanged}
          />
          {taxPreview.data ? (
            <WithholdingSection
              kind="bill"
              preview={taxPreview.data}
              partyId={bill.party_id}
              currency={taxHeader.currency}
              target={taxTarget}
              readOnly={!undecided}
              onChanged={taxChanged}
            />
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
