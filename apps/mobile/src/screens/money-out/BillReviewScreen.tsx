import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";

import {
  Badge,
  Button,
  CardShell,
  ErrorState,
  FormField,
  ListRow,
  NText,
  Surface,
  TextField,
  useTheme,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";
import { businessToday } from "@finops/api-client";

import { accountingApi } from "../../lib/api";
import { usePrimaryBook } from "../../lib/finance";
import {
  cancelBill,
  decideBill,
  moneyOutReads,
  postBill,
  submissionKey,
  submitBill,
  type BillEvent,
} from "../../lib/money-out";
import { isUnsettledReceipt, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { DateField } from "../../components/date-field";
import { AskCopilotButton } from "../../components/ask-copilot-button";
import { ScreenShell } from "../../components/shell";
import { RecordSkeleton } from "../../components/skeletons";
import { matchRefusal } from "../../lib/bill-match";
import { BillMatchCard, useBillMatch } from "./BillMatch";
import { useIndia, useIssuedCharges } from "../../lib/india-tax";
import { TaxCharges } from "../money/LineTaxCard";
import { PayBillButton } from "../paying/PayBillButton";
import { BillFacts, LIFECYCLE_WORDS } from "./BillFacts";
import { BillTax } from "./BillTax";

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
  POSTED: "accounting",
  CANCELLED: "close",
  DUPLICATE_CONFIRMED: "copy",
  DUPLICATE_CLEARED: "success",
};

const LIFECYCLE_TONES: Record<
  string,
  "neutral" | "accent" | "success" | "warning" | "danger"
> = {
  RECEIVED: "neutral",
  SUBMITTED: "accent",
  APPROVED: "warning",
  POSTED: "success",
  REJECTED: "danger",
  CANCELLED: "neutral",
  DUPLICATE: "danger",
};

/** screen.bill-review — "Review a bill" (decision layout). Every action
 * posts one command; the screen shows only refetched server state. */
export function BillReviewScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { id: raw } = useLocalSearchParams<{ id: string }>();
  const billId = decodeURIComponent(raw ?? "");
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
  const india = useIndia();
  const charges = useIssuedCharges(
    bill?.header_id ?? "",
    bill?.lifecycle === "POSTED",
  );
  const match = useBillMatch(billId);
  const matchWaits = match.data?.status === "PENDING_TOLERANCE";
  const vendorName =
    vendors.data?.contacts.find((c) => c.party_id === bill?.party_id)?.name ??
    "Vendor on file";
  const [accountingDate, setAccountingDate] = useState(businessToday());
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
      const done = await fn();
      // The server records a refusal as an answer: it is not a success.
      if (isUnsettledReceipt(done)) {
        const { receipt } = done as {
          receipt: { error_reason?: string | null; error_code?: string | null };
        };
        throw new Error(
          receipt.error_reason ??
            receipt.error_code ??
            "It did not go through. Nothing was recorded.",
        );
      }
      await refresh();
    } catch (e) {
      setNotice(matchRefusal(e) ?? queryError(e));
    } finally {
      setBusy("");
    }
  };

  if (detail.error) {
    return (
      <ScreenShell route="/money/bills" title="Review a bill">
        <ErrorState
          title="Couldn't load the bill"
          body={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
        />
      </ScreenShell>
    );
  }
  if (!bill) {
    return (
      <ScreenShell route="/money/bills" title="Review a bill">
        {detail.isLoading ? (
          <RecordSkeleton label="Loading the bill" />
        ) : (
          <NText variant="body" color={colors.textSecondary}>
            Bill not found.
          </NText>
        )}
      </ScreenShell>
    );
  }

  const terminal = ["POSTED", "REJECTED", "CANCELLED", "DUPLICATE"].includes(
    bill.lifecycle,
  );

  return (
    <ScreenShell route="/money/bills" title="Review a bill">
      <NText variant="body" color={colors.textSecondary}>
        {vendorName}
      </NText>
      <Badge tone={LIFECYCLE_TONES[bill.lifecycle] ?? "neutral"}>
        {LIFECYCLE_WORDS[bill.lifecycle] ?? "Bill"}
      </Badge>
      <AskCopilotButton
        record={{
          kind: "bill",
          id: billId,
          label: `${bill.document_number ?? bill.vendor_reference} from ${vendorName}`,
        }}
      />
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      {bill.duplicate_state === "SUSPECT" ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="smallMedium" color={colors.textPrimary}>
            This bill is flagged as a possible duplicate.
          </NText>
          <Button
            variant="secondary"
            size="sm"
            onPress={() =>
              router.push(`/money/bills/${bill.bill_id}/duplicate` as never)
            }
          >
            Review duplicates
          </Button>
        </Surface>
      ) : null}
      <CardShell
        icon="receipt"
        title="Bill"
        subtitle={bill.document_number ?? "Not posted yet"}
      >
        <BillFacts bill={bill} vendor={vendorName} />
        {bill.evidence_id ? (
          <Button
            variant="ghost"
            size="sm"
            icon="file"
            onPress={() =>
              router.push(`/money/evidence/${bill.evidence_id}` as never)
            }
          >
            Documents
          </Button>
        ) : null}
      </CardShell>
      {bill.lifecycle === "POSTED" ? (
        charges.length > 0 ? (
          <CardShell icon="tax" title="Tax">
            <TaxCharges charges={charges} currency={bill.currency} />
          </CardShell>
        ) : null
      ) : india && !terminal ? (
        // An approval is for this exact draft, so its tax is fixed once asked.
        <BillTax
          headerId={bill.header_id}
          editable={bill.lifecycle === "RECEIVED"}
        />
      ) : null}
      <BillMatchCard bill={bill} bookId={bill.book_id ?? book.data ?? null} />
      <CardShell icon="arrow" title="Next step">
        {bill.lifecycle === "RECEIVED" ? (
          <>
            <FormField label="Accounting date">
              <DateField
                value={accountingDate}
                placeholder="Pick the accounting date"
                onChange={setAccountingDate}
              />
            </FormField>
            <Button
              onPress={() =>
                void act("submit", () =>
                  submitBill(
                    bill.bill_id,
                    accountingDate,
                    submissionKey("payables.bill.submit", {
                      billId,
                      accountingDate,
                    }),
                  ),
                )
              }
              loading={busy === "submit"}
              block
            >
              Submit for approval
            </Button>
          </>
        ) : null}
        {bill.lifecycle === "SUBMITTED" ? (
          <>
            <Button
              onPress={() =>
                void act("approve", () =>
                  decideBill(
                    bill.bill_id,
                    "APPROVE",
                    reason || null,
                    submissionKey("payables.bill.decide", {
                      billId,
                      d: "APPROVE",
                    }),
                  ),
                )
              }
              loading={busy === "approve"}
              block
            >
              Approve
            </Button>
            <Button
              variant="danger"
              onPress={() =>
                void act("reject", () =>
                  decideBill(
                    bill.bill_id,
                    "REJECT",
                    reason || null,
                    submissionKey("payables.bill.decide", {
                      billId,
                      d: "REJECT",
                    }),
                  ),
                )
              }
              loading={busy === "reject"}
              block
            >
              Reject
            </Button>
          </>
        ) : null}
        {bill.lifecycle === "APPROVED" ? (
          <>
            {matchWaits ? (
              <NText variant="small" color={colors.textSecondary}>
                Decide the purchase order match first.
              </NText>
            ) : null}
            <Button
              disabled={!book.data || matchWaits}
              onPress={() =>
                void act("post", async () => {
                  // `payables.bill.post` validates expected_version against the
                  // commercial HEADER's row_version — `bill_json` carries the
                  // bill's own version, so read the header first.
                  const header = await moneyOutReads.getCommercialHeader(
                    bill.header_id,
                  );
                  const expectedVersion = Number(header.row_version);
                  if (!Number.isFinite(expectedVersion)) {
                    throw new Error(
                      "Couldn't read the document version to post against.",
                    );
                  }
                  return postBill(
                    {
                      bill_id: bill.bill_id,
                      header_id: bill.header_id,
                      book_id: bill.book_id ?? book.data!,
                      accounting_date:
                        bill.planned_accounting_date ?? accountingDate,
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
              block
            >
              Post to the books
            </Button>
          </>
        ) : null}
        {bill.lifecycle === "POSTED" ? (
          <View style={{ gap: 10 }}>
            <PayBillButton bill={bill} />
            <Button
              variant="secondary"
              onPress={() =>
                router.push(`/money/bills/${bill.bill_id}/approved` as never)
              }
              block
            >
              Open the approved bill
            </Button>
          </View>
        ) : null}
        {terminal && bill.lifecycle !== "POSTED" ? (
          <NText variant="small" color={colors.textSecondary}>
            Nothing left to do.
          </NText>
        ) : null}
        {!terminal ? (
          <View style={{ marginTop: 14 }}>
            <FormField label="Note / reason">
              <TextField
                value={reason}
                placeholder="Optional"
                onChangeText={setReason}
              />
            </FormField>
            <Button
              variant="ghost"
              disabled={!reason.trim()}
              onPress={() =>
                void act("cancel", () =>
                  cancelBill(
                    bill.bill_id,
                    reason,
                    submissionKey("payables.bill.cancel", { billId, reason }),
                  ),
                )
              }
              loading={busy === "cancel"}
              block
            >
              Cancel bill
            </Button>
          </View>
        ) : null}
      </CardShell>
      <CardShell icon="clock" title="History">
        {(detail.data?.events ?? []).length === 0 ? (
          <NText variant="small" color={colors.textTertiary}>
            No events yet.
          </NText>
        ) : (
          (detail.data?.events ?? []).map((event: BillEvent) => (
            <ListRow
              key={event.event_id}
              icon={EVENT_ICONS[event.kind] ?? "clock"}
              title={EVENT_LABELS[event.kind] ?? event.kind.replace(/_/g, " ")}
              subtitle={event.created_at ? shortDate(event.created_at) : ""}
            />
          ))
        )}
      </CardShell>
    </ScreenShell>
  );
}
