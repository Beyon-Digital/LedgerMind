import { useRouter } from "expo-router";
import React, { useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  Kv,
  ListRow,
  NText,
  StatusTabs,
  useTheme,
} from "@finops/ui-native";
import { formatAmount, formatMoney } from "@finops/api-client";

import { usePrimaryBook } from "../../lib/finance";
import { useCan } from "../../lib/items";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  fmtDateTime,
  getRequisition,
  listRequisitions,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";
import { OrdersList } from "../purchases/OrdersList";
import { RequestWizard, useRequest } from "./RequestWizard";

/** Purchase orders and the purchase requests that come before them: the orders
 * list (`procurement/list_pos`), and a request wizard plus the requisition list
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
  const request = useRequest({
    bookId,
    onClose: () => setFormOpen(false),
    onSubmitted: (id) => {
      setSubmitted(
        id ? `Requisition ${shortId(id)} submitted.` : "Request submitted.",
      );
      if (id) setInspecting(id);
      void requisitions.refetch();
    },
  });

  if (formOpen && bookId != null) {
    return (
      <RequestWizard request={request} onExit={() => setFormOpen(false)} />
    );
  }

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
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  tabs: { paddingHorizontal: 16, paddingBottom: 8 },
  requests: { padding: 16, gap: 14 },
});
