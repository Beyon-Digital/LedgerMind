import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { Heading } from "@astryxdesign/core/Heading";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Switch } from "@astryxdesign/core/Switch";
import { Text } from "@astryxdesign/core/Text";

import { BillingTabs } from "@/components/BillingTabs";
import { DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice, PanelSkeleton } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { useBreakpoint, useTouchSize } from "@/lib/breakpoint";
import { formatDate, intervalLabel } from "@/lib/format";
import { formatDecimal } from "@/lib/money";
import { usePlans } from "@/lib/queries";
import type { Plan, Price } from "@/lib/types";

import { ArchivePlanDialog, ArchivePriceDialog, PlanDialog, PriceDialog } from "./PlanDialogs";

type Dialog =
  | { kind: "new-plan" }
  | { kind: "edit-plan"; plan: Plan }
  | { kind: "archive-plan"; plan: Plan }
  | { kind: "add-price"; plan: Plan }
  | { kind: "archive-price"; plan: Plan; price: Price };

export function PlansPage() {
  const touch = useTouchSize();
  const [showArchived, setShowArchived] = useState(false);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const query = usePlans(showArchived);
  const close = () => setDialog(null);

  return (
    <VStack gap={6}>
      <BillingTabs current="plans" />
      <PageHeader
        title="Plans and prices"
        description="Prices are immutable. To change one, add a new price and archive the old one."
        actions={
          <Button
            label="New plan"
            variant="primary"
            size={touch}
            onClick={() => setDialog({ kind: "new-plan" })}
          />
        }
      />
      <Switch label="Show archived plans" value={showArchived} onChange={setShowArchived} />
      {query.isPending ? (
        <div role="status" aria-label="Loading plans" aria-busy="true">
          <PanelSkeleton lines={6} />
        </div>
      ) : query.isError ? (
        <ErrorNotice
          error={query.error}
          title="Could not load plans"
          onRetry={() => void query.refetch()}
        />
      ) : query.data.items.length === 0 ? (
        <EmptyBlock
          title="No plans yet."
          description="Create a plan, then add the prices tenants can subscribe to."
          action={
            <Button
              label="New plan"
              variant="secondary"
              size={touch}
              onClick={() => setDialog({ kind: "new-plan" })}
            />
          }
        />
      ) : (
        <VStack gap={4}>
          {query.data.items.map((plan) => (
            <PlanSection key={plan.id} plan={plan} onAction={setDialog} />
          ))}
        </VStack>
      )}

      {dialog?.kind === "new-plan" ? <PlanDialog onClose={close} /> : null}
      {dialog?.kind === "edit-plan" ? <PlanDialog plan={dialog.plan} onClose={close} /> : null}
      {dialog?.kind === "archive-plan" ? (
        <ArchivePlanDialog plan={dialog.plan} onClose={close} />
      ) : null}
      {dialog?.kind === "add-price" ? <PriceDialog plan={dialog.plan} onClose={close} /> : null}
      {dialog?.kind === "archive-price" ? (
        <ArchivePriceDialog plan={dialog.plan} price={dialog.price} onClose={close} />
      ) : null}
    </VStack>
  );
}

function PlanSection({ plan, onAction }: { plan: Plan; onAction: (dialog: Dialog) => void }) {
  const touch = useTouchSize();
  const layout = useBreakpoint();
  const archived = plan.status === "ARCHIVED";
  const headingId = `plan-${plan.id}`;
  return (
    <section aria-labelledby={headingId}>
      <Card padding={4}>
        <VStack gap={4}>
          <HStack gap={3} hAlign="between" vAlign="start" wrap="wrap">
            <VStack gap={1}>
              <HStack gap={2} vAlign="center" wrap="wrap">
                <Heading level={2} id={headingId}>
                  {plan.name}
                </Heading>
                <StatusBadge status={plan.status} />
              </HStack>
              <Text type="code" color="secondary">
                {plan.code}
              </Text>
              {plan.description ? (
                <Text type="supporting" display="block">
                  {plan.description}
                </Text>
              ) : null}
            </VStack>
            {archived ? null : (
              <HStack gap={2} wrap="wrap">
                <Button
                  label="Add price"
                  size={touch}
                  variant="secondary"
                  onClick={() => onAction({ kind: "add-price", plan })}
                />
                <Button
                  label="Edit"
                  size={touch}
                  variant="ghost"
                  onClick={() => onAction({ kind: "edit-plan", plan })}
                />
                <Button
                  label="Archive plan"
                  size={touch}
                  variant="ghost"
                  onClick={() => onAction({ kind: "archive-plan", plan })}
                />
              </HStack>
            )}
          </HStack>
          {plan.prices.length === 0 ? (
            <Text type="supporting">No prices yet.</Text>
          ) : (
            <DataTable
              label={`${plan.name} prices`}
              presentation={layout === "desktop" ? "table" : "cards"}
              rows={plan.prices}
              getRowId={(price) => price.id}
              isPending={false}
              error={null}
              onRetry={() => undefined}
              empty={{ title: "No prices yet." }}
              columns={[
                {
                  key: "currency",
                  header: "Currency",
                  card: "hidden",
                  render: (price) => price.currency,
                },
                {
                  key: "interval",
                  header: "Interval",
                  card: "hidden",
                  render: (price) => <Text>{intervalLabel(price.interval)}</Text>,
                },
                {
                  key: "amount",
                  header: "Amount",
                  align: "end",
                  card: "title",
                  render: (price) => <Text hasTabularNumbers>{formatDecimal(price.amount)}</Text>,
                  cardRender: (price) => (
                    <Text weight="medium" hasTabularNumbers>
                      {price.currency} {formatDecimal(price.amount)} per{" "}
                      {intervalLabel(price.interval)}
                    </Text>
                  ),
                },
                {
                  key: "status",
                  header: "Status",
                  card: "badge",
                  render: (price) => <StatusBadge status={price.status} />,
                },
                {
                  key: "created_at",
                  header: "Added",
                  render: (price) => <Text className="nowrap">{formatDate(price.created_at)}</Text>,
                },
                {
                  key: "actions",
                  header: "",
                  align: "end",
                  minWidth: 220,
                  card: "actions",
                  render: (price) =>
                    price.status === "ACTIVE" && !archived ? (
                      <Button
                        label={`Archive ${price.currency} ${intervalLabel(price.interval)} price`}
                        size={touch === "lg" ? "lg" : "sm"}
                        variant="ghost"
                        onClick={() => onAction({ kind: "archive-price", plan, price })}
                      />
                    ) : null,
                },
              ]}
            />
          )}
        </VStack>
      </Card>
    </section>
  );
}
