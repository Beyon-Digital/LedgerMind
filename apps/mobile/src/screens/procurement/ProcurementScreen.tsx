import { useRouter } from "expo-router";
import React, { useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  DataCard,
  FormField,
  Kv,
  ListRow,
  NText,
  StatusTabs,
  TextField,
  useTheme,
} from "@finops/ui-native";
import { formatAmount, formatMoney } from "@finops/api-client";

import { usePrimaryBook } from "../../lib/finance";
import { useCan } from "../../lib/items";
import { orderRefusal } from "../../lib/purchase-orders";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { recoveryRoute } from "../../lib/settings";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  createRequisition,
  fmtDate,
  fmtDateTime,
  getRequisition,
  listRequisitions,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { DateField } from "../../components/date-field";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { OrdersList } from "../purchases/OrdersList";
import { useEntryKey } from "../../lib/attempt-key";
import { recorded } from "../../lib/finance";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(
    v.trim(),
  );

function RequestSheet({
  open,
  bookId,
  onClose,
  onSubmitted,
}: {
  open: boolean;
  bookId: string;
  onClose: () => void;
  onSubmitted: (requisitionId: string | null) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const entry = useEntryKey("requisition");
  const [currency, setCurrency] = useState("INR");
  const [description, setDescription] = useState("");
  const [quantity, setQuantity] = useState("1");
  const [unitPrice, setUnitPrice] = useState("");
  const [neededBy, setNeededBy] = useState("");
  const [justification, setJustification] = useState("");
  const [error, setError] = useState("");

  const submit = useMutation({
    mutationFn: async () => {
      return recorded(
        await createRequisition(
          {
            book_id: bookId,
            currency: currency.trim(),
            needed_by: neededBy.trim() || null,
            justification: justification.trim() || null,
            lines: [
              {
                line_kind: "GOODS",
                description: description.trim(),
                quantity: quantity.trim(),
                estimated_unit_price: unitPrice.trim() || "0.0000",
              },
            ],
          },
          entry.key(),
          // The command claim binds the book through the `x-book-id` header.
          { headers: { "x-book-id": bookId } },
        ),
      );
    },
    onSuccess: (result) => {
      entry.settle();
      const receipt = result.receipt;
      const ids = [
        ((receipt?.business_ids ?? {}) as Record<string, unknown>)
          .requisition_id,
        ((receipt?.result ?? {}) as Record<string, unknown>).requisition_id,
        ...(result.effects ?? []).map((e) => e.target),
      ];
      const requisitionId = ids.find(
        (v): v is string => typeof v === "string" && isUuid(v),
      );
      onSubmitted(requisitionId ?? null);
      onClose();
      setDescription("");
      setJustification("");
      void invalidateLedgerWrites(queryClient, tenant);
    },
    onError: (e) => {
      setError(orderRefusal(e, "The request was not sent."));
      const recovery = recoveryRoute(e, {
        operation: "procurement.requisition.create",
        idempotencyKey: entry.held() ?? "",
        back: "/procurement",
      });
      entry.settle(e);
      if (recovery) {
        // The sheet is a modal: it would stay over the recovery screen.
        onClose();
        router.push(recovery as never);
      }
    },
  });
  const valid =
    currency.trim().length === 3 && description.trim() && quantity.trim();

  return (
    <Sheet
      open={open}
      title="Request a purchase"
      subtitle="Creates a draft requisition — approval flows handle the rest."
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button
            disabled={!valid}
            loading={submit.isPending}
            onPress={() => submit.mutate()}
          >
            Request
          </Button>
        </>
      }
    >
      <FormField label="Currency">
        <TextField
          value={currency}
          onChangeText={setCurrency}
          placeholder="INR"
          autoFocus
        />
      </FormField>
      <FormField label="What do you need?">
        <TextField
          value={description}
          onChangeText={setDescription}
          placeholder="e.g. 20 packing cartons"
        />
      </FormField>
      <View style={styles.row}>
        <View style={{ flex: 1 }}>
          <FormField label="Quantity">
            <TextField
              value={quantity}
              onChangeText={setQuantity}
              placeholder="1"
              keyboardType="decimal-pad"
            />
          </FormField>
        </View>
        <View style={{ flex: 1 }}>
          <FormField label="Est. unit price">
            <TextField
              value={unitPrice}
              onChangeText={setUnitPrice}
              placeholder="0.0000"
              keyboardType="decimal-pad"
            />
          </FormField>
        </View>
      </View>
      <FormField label="Needed by">
        <DateField
          value={neededBy}
          onChange={setNeededBy}
          placeholder="Optional — pick a date"
          required={false}
        />
      </FormField>
      <FormField label="Justification">
        <TextField
          value={justification}
          onChangeText={setJustification}
          placeholder="Why this purchase"
        />
      </FormField>
      {error ? (
        <NText
          variant="small"
          color={colors.dangerDefault}
          style={{ marginTop: 8 }}
        >
          {error}
        </NText>
      ) : null}
    </Sheet>
  );
}

/** Purchase orders and the purchase requests that come before them: the orders
 * list (`procurement/list_pos`), and a create sheet plus the requisition list
 * (`procurement/list_requisitions`) feeding the inspector. */
export function ProcurementScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const router = useRouter();
  const mayOrder = useCan()("procurement.po.create");
  const [formOpen, setFormOpen] = useState(false);
  const [tab, setTab] = useState<"orders" | "requests">("orders");
  const [inspecting, setInspecting] = useState<string | null>(null);
  const [submitted, setSubmitted] = useState<string | null>(null);

  const requisitions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "requisitions"],
    staleTime: stale.overview,
    queryFn: ({ signal }) => listRequisitions({ signal }),
  });
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "requisition", inspecting],
    staleTime: stale.overview,
    enabled: inspecting != null,
    queryFn: ({ signal }) => getRequisition(inspecting as string, { signal }),
  });
  const d = detail.data;

  return (
    <ScreenShell
      route="/procurement"
      title="Purchase orders"
      scroll={false}
      bleed
      headerActions={[
        ...(mayOrder
          ? [
              {
                icon: "plus" as const,
                label: "New purchase order",
                onPress: () => router.push("/purchases/orders/new" as never),
              },
            ]
          : []),
        {
          icon: "send",
          label: "Request a purchase",
          onPress: () => {
            setTab("requests");
            setFormOpen(true);
          },
        },
      ]}
    >
      <View style={styles.tabs}>
        <StatusTabs
          value={tab}
          onChange={setTab}
          options={[
            { value: "orders", label: "Orders" },
            { value: "requests", label: "Requests" },
          ]}
        />
      </View>
      {tab === "orders" ? <OrdersList /> : null}
      {tab === "requests" ? (
        <ScrollView contentContainerStyle={styles.requests}>
          {submitted ? (
            <NText variant="small" color={colors.positiveDefault}>
              {submitted}
            </NText>
          ) : null}
          <DataCard
            icon="procurement"
            title="Purchase requests"
            loading={requisitions.isLoading}
            error={
              requisitions.error
                ? { message: queryError(requisitions.error) }
                : null
            }
            onRetry={() => void requisitions.refetch()}
            empty={{
              title: "No purchase requests yet",
            }}
          >
            {(requisitions.data?.items ?? []).map((r) => (
              <ListRow
                key={r.requisition_id}
                icon="procurement"
                title={`Requisition ${shortId(r.requisition_id)}`}
                subtitle={`${formatAmount(r.estimated_total, r.currency)} · needed ${fmtDate(r.needed_by)}`}
                status={{
                  label: titleCase(r.lifecycle),
                  tone: statusTone(r.lifecycle),
                }}
                onPress={() => setInspecting(r.requisition_id)}
              />
            ))}
          </DataCard>
          {d ? (
            <>
              <CardShell
                icon="procurement"
                title={`Requisition ${shortId(d.requisition.requisition_id)}`}
                subtitle={`${d.requisition.currency} · ${titleCase(d.requisition.lifecycle)}`}
              >
                <Kv
                  label="Lifecycle"
                  value={titleCase(d.requisition.lifecycle)}
                />
                <Kv
                  label="Estimated total"
                  value={formatAmount(
                    d.requisition.estimated_total,
                    d.requisition.currency,
                  )}
                />
                <Kv
                  label="Reserved"
                  value={formatAmount(
                    d.requisition.reserved_amount,
                    d.requisition.currency,
                  )}
                />
                <Kv
                  label="Needed by"
                  value={fmtDate(d.requisition.needed_by)}
                />
                <Kv
                  label="Requester"
                  value={`${d.requisition.requester_kind} ${shortId(d.requisition.requester_id)}`}
                />
                <Kv
                  label="Approval"
                  value={shortId(d.requisition.approval_id)}
                />
                <Kv
                  label="Converted PO"
                  value={shortId(d.requisition.converted_po_id)}
                />
                <Kv
                  label="Created"
                  value={fmtDateTime(d.requisition.created_at)}
                />
              </CardShell>
              <DataCard
                icon="tasks"
                title="Lines"
                loading={detail.isLoading}
                empty={{
                  title: "No lines",
                  body: "This requisition has no lines.",
                }}
              >
                {d.lines.map((l) => (
                  <ListRow
                    key={l.requisition_line_id}
                    icon="procurement"
                    title={l.description || titleCase(l.line_kind)}
                    subtitle={`${l.quantity} × ${l.estimated_unit_price ? formatMoney(l.estimated_unit_price, d.requisition.currency) : "—"} · ${pick(l.uom_code)}`}
                  />
                ))}
              </DataCard>
              <DataCard
                icon="clock"
                title="Events"
                loading={detail.isLoading}
                empty={{
                  title: "No events",
                  body: "Lifecycle events appear here.",
                }}
              >
                {d.events.map((e) => (
                  <ListRow
                    key={e.event_id}
                    icon="clock"
                    title={titleCase(e.kind)}
                    subtitle={`seq ${e.seq} · ${fmtDateTime(e.created_at)}`}
                  />
                ))}
              </DataCard>
            </>
          ) : inspecting ? (
            <DataCard
              icon="search"
              title="Requisition"
              loading={detail.isLoading}
              error={
                detail.error ? { message: queryError(detail.error) } : null
              }
              onRetry={() => void detail.refetch()}
              empty={{
                title: detail.isLoading ? "Loading" : "Not found",
                body: "Check the requisition id.",
              }}
            >
              {null}
            </DataCard>
          ) : null}
        </ScrollView>
      ) : null}
      <RequestSheet
        open={formOpen && bookId != null}
        bookId={bookId ?? ""}
        onClose={() => setFormOpen(false)}
        onSubmitted={(id) => {
          setSubmitted(
            id
              ? `Requisition ${shortId(id)} submitted — the receipt is the authority.`
              : "Submitted — the command receipt is the authority.",
          );
          if (id) setInspecting(id);
          void requisitions.refetch();
        }}
      />
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", gap: 8 },
  tabs: { paddingHorizontal: 16, paddingBottom: 8 },
  requests: { padding: 16, gap: 14 },
});
