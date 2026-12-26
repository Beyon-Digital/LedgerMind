//! A bill's match to a purchase order: making it, deciding one that is outside
//! the tolerance, and what was matched. The server judges every match.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Badge,
  Button,
  DataCard,
  FormField,
  Kv,
  NText,
  Notice,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { CommandSheet, ReasonAndDate } from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import {
  applyBillMatch,
  billableLines,
  billableOrders,
  billableQty,
  canMatchBill,
  decideBillMatch,
  getBillMatch,
  getMatchPolicy,
  initialEntries,
  listFundableReceiptLines,
  listMatchLines,
  matchChecks,
  matchKeys,
  matchLineInputs,
  matchRefusal,
  percentText,
  previewLine,
  previewWords,
  qty,
  serverPercent,
  type BillMatch as Match,
  type Entries,
  type LineEntry,
  type MatchMode,
} from "../../lib/bill-match";
import { formatQty } from "../../lib/decimal";
import { useCan } from "../../lib/items";
import type { Bill } from "../../lib/money-out";
import {
  listPoLines,
  listPurchaseOrders,
  matchWords,
} from "../../lib/purchase-orders";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { listDocumentLines } from "../money/api";
import { useSalesCommand } from "../sales/parts";

export function useBillMatch(billId: string) {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: matchKeys.ofBill(tenant, billId),
    staleTime: stale.feed,
    enabled: billId !== "",
    queryFn: ({ signal }) => getBillMatch(billId, { signal }),
  });
}

const TONES = {
  APPLIED: "success",
  PENDING_TOLERANCE: "warning",
  REJECTED: "danger",
} as const;

function Tolerance({ outside }: { outside: boolean }): React.JSX.Element {
  return (
    <Badge tone={outside ? "warning" : "success"}>
      {outside ? "Outside the tolerance" : "Inside the tolerance"}
    </Badge>
  );
}

function MatchSheet({
  bill,
  bookId,
  open,
  onClose,
}: {
  bill: Bill;
  bookId: string | null;
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [chosen, setChosen] = useState("");
  const [edited, setEdited] = useState<Entries | null>(null);

  const billLines = useQuery({
    queryKey: matchKeys.part(tenant, "bill-lines", bill.header_id),
    staleTime: stale.accounts,
    enabled: open,
    queryFn: ({ signal }) => listDocumentLines(bill.header_id, { signal }),
  });
  const orders = useQuery({
    queryKey: matchKeys.part(tenant, "orders", bill.party_id),
    staleTime: stale.feed,
    enabled: open,
    queryFn: ({ signal }) =>
      listPurchaseOrders({ party_id: bill.party_id, limit: 100 }, { signal }),
  });
  const policy = useQuery({
    queryKey: matchKeys.part(tenant, "policy", bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: open && bookId !== null,
    queryFn: ({ signal }) => getMatchPolicy(bookId!, { signal }),
  });
  const candidates = billableOrders(orders.data?.items ?? [], bill.currency);
  const poId = chosen || (candidates.length === 1 ? candidates[0]!.po_id : "");
  const orderLines = useQuery({
    queryKey: matchKeys.part(tenant, "order-lines", poId),
    staleTime: stale.feed,
    enabled: open && poId !== "",
    queryFn: ({ signal }) => listPoLines(poId, { signal }),
  });
  const receipts = useQuery({
    queryKey: matchKeys.part(tenant, "receipt-lines", poId),
    staleTime: stale.feed,
    enabled: open && poId !== "",
    queryFn: ({ signal }) => listFundableReceiptLines(poId, { signal }),
  });

  const parts = [billLines, orders, policy, orderLines, receipts];
  const failed = parts.find((part) => part.error);
  const lines = billLines.data ?? [];
  const available = orderLines.data ?? [];
  const received = receipts.data ?? [];
  const loaded =
    poId !== "" &&
    !!billLines.data &&
    !!orderLines.data &&
    !!receipts.data &&
    policy.data !== undefined;
  const entries: Entries =
    edited ?? (loaded ? initialEntries(lines, available) : {});
  const checks = matchChecks({
    billLines: lines,
    entries,
    orderLines: available,
    receiptLines: received,
    policy: policy.data ?? null,
  });
  const uses = (poLineId: string) =>
    Object.values(entries).filter((entry) => entry.poLineId === poLineId)
      .length;

  const command = useSalesCommand({
    prefix: "bill-match",
    run: (key) =>
      applyBillMatch(
        bill.bill_id,
        matchLineInputs(lines, entries),
        key,
        bookId,
      ),
    fallback: "The match was not recorded.",
    words: matchRefusal,
    success: "Bill matched",
    onDone: () => {
      setEdited(null);
      onClose();
      return client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
    },
  });
  const change = (lineId: string, patch: Partial<LineEntry>) =>
    setEdited({ ...entries, [lineId]: { ...entries[lineId]!, ...patch } });

  return (
    <CommandSheet
      open={open}
      title="Match to purchase order"
      detail={`Bill ${bill.vendor_reference}`}
      confirm={checks.willWait ? "Send for approval" : "Match bill"}
      command={command}
      ready={loaded && !failed && checks.problems.length === 0}
      onClose={onClose}
    >
      {(locked) => (
        <>
          {failed ? (
            <Notice
              tone="danger"
              action={
                <Button
                  variant="ghost"
                  size="sm"
                  onPress={() => {
                    for (const part of parts)
                      if (part.error) void part.refetch();
                  }}
                >
                  Try again
                </Button>
              }
            >
              {queryError(failed.error)}
            </Notice>
          ) : orders.data && candidates.length === 0 ? (
            <Notice tone="info">
              {`No ${bill.currency} orders from this vendor to match.`}
            </Notice>
          ) : null}
          {candidates.length > 1 ? (
            <SearchPicker
              label="Purchase order"
              placeholder="Choose an order"
              value={poId}
              disabled={locked}
              options={candidates.map((order) => ({
                value: order.po_id,
                label: order.po_ref ? `Order ${order.po_ref}` : "Order",
                subtitle: `${shortDate(order.created_at)} · ${formatAmount(order.committed_total, order.currency)}`,
              }))}
              onChange={(next) => {
                setChosen(next);
                setEdited(null);
              }}
            />
          ) : candidates[0] ? (
            <Kv
              label="Purchase order"
              value={
                candidates[0].po_ref ?? shortDate(candidates[0].created_at)
              }
            />
          ) : null}
          {loaded ? (
            <Kv
              label="Tolerance"
              value={
                policy.data
                  ? `${percentText(qty(policy.data.price_tolerance_pct))} price, ${percentText(qty(policy.data.qty_tolerance_pct))} quantity`
                  : "None set"
              }
            />
          ) : null}
          {loaded
            ? lines.map((line) => {
                const entry = entries[line.line_id]!;
                const orderLine = available.find(
                  (row) => row.po_line_id === entry.poLineId,
                );
                const options = billableLines(available);
                if (orderLine && !options.includes(orderLine))
                  options.push(orderLine);
                const preview = orderLine
                  ? previewLine({
                      billLine: line,
                      entry,
                      orderLine,
                      receiptLines: received,
                      policy: policy.data ?? null,
                    })
                  : null;
                const words =
                  preview && orderLine && !preview.problem
                    ? previewWords(preview, line, orderLine, bill.currency)
                    : null;
                return (
                  <View key={line.line_id} style={{ gap: 8, paddingTop: 8 }}>
                    <NText variant="strong" color={colors.textPrimary}>
                      {line.description}
                    </NText>
                    <FormField label="Order line">
                      <SearchPicker
                        label={`Order line for ${line.description}`}
                        placeholder="Not matched"
                        clearLabel="Not matched"
                        value={entry.poLineId ?? ""}
                        disabled={locked}
                        options={options.map((row) => ({
                          value: row.po_line_id,
                          label: row.description,
                          subtitle: `${[formatQty(billableQty(row)), row.uom_code].filter(Boolean).join(" ")} to bill`,
                        }))}
                        onChange={(next) =>
                          change(line.line_id, {
                            poLineId: next || null,
                            allocations: {},
                          })
                        }
                      />
                    </FormField>
                    {orderLine ? (
                      <FormField label="Check against">
                        <SearchPicker
                          label={`Check ${line.description} against`}
                          placeholder="The order"
                          value={entry.mode}
                          disabled={locked}
                          options={[
                            { value: "TWO_WAY", label: "The order" },
                            {
                              value: "THREE_WAY",
                              label: "The order and chosen receipts",
                            },
                          ]}
                          onChange={(next) =>
                            change(line.line_id, {
                              mode: (next || "TWO_WAY") as MatchMode,
                              allocations: {},
                            })
                          }
                        />
                      </FormField>
                    ) : null}
                    {orderLine && entry.mode === "THREE_WAY"
                      ? received
                          .filter(
                            (row) => row.po_line_id === orderLine.po_line_id,
                          )
                          .map((row) => {
                            const label = `Receipt ${row.receipt_ref}, ${shortDate(row.doc_date)}`;
                            return (
                              <FormField
                                key={row.receipt_line_id}
                                label={label}
                              >
                                <TextField
                                  accessibilityLabel={label}
                                  inputMode="decimal"
                                  editable={!locked}
                                  placeholder={`Up to ${row.free}`}
                                  value={
                                    entry.allocations[row.receipt_line_id] ?? ""
                                  }
                                  onChangeText={(text) =>
                                    change(line.line_id, {
                                      allocations: {
                                        ...entry.allocations,
                                        [row.receipt_line_id]: text,
                                      },
                                    })
                                  }
                                />
                              </FormField>
                            );
                          })
                      : null}
                    {orderLine && uses(orderLine.po_line_id) > 1 ? (
                      <Notice tone="warning">
                        This order line is matched twice.
                      </Notice>
                    ) : preview?.problem ? (
                      <Notice tone="warning">{preview.problem}</Notice>
                    ) : preview && words ? (
                      <>
                        <Kv label="Price" value={words.price} />
                        <Kv label="Quantity" value={words.quantity} />
                        <Tolerance
                          outside={preview.priceOutside || preview.qtyOutside}
                        />
                      </>
                    ) : null}
                  </View>
                );
              })
            : null}
        </>
      )}
    </CommandSheet>
  );
}

function Decision({ match }: { match: Match }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");
  const decided = () => {
    setRejecting(false);
    return client.invalidateQueries({ queryKey: workspaceKeys.tenant(tenant) });
  };
  const approve = useSalesCommand({
    prefix: "match-approve",
    run: (key) => decideBillMatch(match.match_id, "APPROVE", null, key),
    fallback: "The match was not approved.",
    words: matchRefusal,
    success: "Match approved",
    onDone: decided,
  });
  const reject = useSalesCommand({
    prefix: "match-reject",
    run: (key) =>
      decideBillMatch(match.match_id, "REJECT", reason.trim() || null, key),
    fallback: "The match was not rejected.",
    words: matchRefusal,
    success: "Match rejected",
    onDone: decided,
  });
  return (
    <>
      <NText variant="body">
        {match.breach_count === 1
          ? "One line is outside the tolerance."
          : `${match.breach_count} lines are outside the tolerance.`}
      </NText>
      {approve.error ? (
        <Notice tone={approve.unknown ? "warning" : "danger"}>
          {approve.error}
        </Notice>
      ) : null}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
        <Button loading={approve.pending} onPress={approve.start}>
          Approve match
        </Button>
        <Button
          variant="secondary"
          disabled={approve.pending}
          onPress={() => setRejecting(true)}
        >
          Reject match
        </Button>
      </View>
      <CommandSheet
        open={rejecting}
        title={`Reject the match on ${match.vendor_reference}?`}
        detail="This bill cannot be matched again."
        confirm="Reject match"
        destructive
        command={reject}
        onClose={() => setRejecting(false)}
      >
        {(locked) => (
          <ReasonAndDate
            reason={reason}
            onReason={setReason}
            locked={locked}
            optionalReason
          />
        )}
      </CommandSheet>
    </>
  );
}

function MatchedLines({ match }: { match: Match }): React.JSX.Element | null {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const lines = useQuery({
    queryKey: matchKeys.lines(tenant, match.match_id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listMatchLines(match.match_id, { signal }),
  });
  if (lines.error)
    return <Notice tone="danger">{queryError(lines.error)}</Notice>;
  return (
    <>
      {(lines.data ?? []).map((line) => (
        <View key={line.match_line_id} style={{ gap: 4, paddingTop: 8 }}>
          <NText variant="strong" color={colors.textPrimary}>
            {line.bill_description ?? "Bill line"}
          </NText>
          <NText variant="small" color={colors.textTertiary}>
            {`${line.po_ref ? `Order ${line.po_ref}` : "Order"}, line ${line.po_line_seq}: ${line.po_description}`}
          </NText>
          <Kv
            label="Billed, received"
            value={`${line.declared_qty}, ${line.billed_qty} (${serverPercent(line.qty_variance_pct)})`}
          />
          <Kv
            label="Price, ordered at"
            value={`${formatAmount(line.bill_unit_price, match.currency)}, ${formatAmount(line.po_unit_price, match.currency)} (${serverPercent(line.price_variance_pct)})`}
          />
          <Tolerance outside={line.tolerance_state === "BREACH"} />
        </View>
      ))}
    </>
  );
}

export function BillMatchCard({
  bill,
  bookId,
}: {
  bill: Bill;
  bookId: string | null;
}): React.JSX.Element | null {
  const can = useCan();
  const found = useBillMatch(bill.bill_id);
  const [matching, setMatching] = useState(false);
  const match = found.data ?? null;
  const offered =
    canMatchBill(bill.lifecycle) && can("procurement.match.apply");
  // Most bills have no order: a bill that can no longer be matched says nothing.
  if (found.data === null && !offered) return null;
  return (
    <>
      <DataCard
        icon="link"
        title="Purchase order"
        loading={found.isPending}
        error={found.error ? { message: queryError(found.error) } : null}
        onRetry={() => void found.refetch()}
      >
        {match ? (
          <View style={{ gap: 10 }}>
            <Badge tone={TONES[match.status] ?? "neutral"}>
              {matchWords(match.status)}
            </Badge>
            {match.status === "PENDING_TOLERANCE" &&
            can("procurement.match.decide") ? (
              <Decision match={match} />
            ) : null}
            <MatchedLines match={match} />
          </View>
        ) : (
          <Button
            variant="secondary"
            icon="link"
            onPress={() => setMatching(true)}
          >
            Match to purchase order
          </Button>
        )}
      </DataCard>
      <MatchSheet
        bill={bill}
        bookId={bookId}
        open={matching}
        onClose={() => setMatching(false)}
      />
    </>
  );
}
