import { type ComponentProps, useState } from "react";

import { DateInput } from "@astryxdesign/core/DateInput";
import { RadioList, RadioListItem } from "@astryxdesign/core/RadioList";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { Selector } from "@astryxdesign/core/Selector";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { CircleAlert, CircleCheck, Clock, type LucideIcon } from "lucide-react";

import { ActionDialog } from "@/components/ActionDialog";
import { FormDialog } from "@/components/FormDialog";
import { ErrorNotice, PanelSkeleton } from "@/components/Feedback";
import { useTouchSize } from "@/lib/breakpoint";
import { intervalLabel, sentenceCase } from "@/lib/format";
import { formatMoney } from "@/lib/money";
import { useActivePlans, useSubscriptionMutations } from "@/lib/queries";
import type { LiveSubscriptionStatus, SubscriptionDetail } from "@/lib/types";

/** The same picture each status carries on its badge. */
const LIVE_STATUSES: [LiveSubscriptionStatus, LucideIcon][] = [
  ["TRIALING", Clock],
  ["ACTIVE", CircleCheck],
  ["PAST_DUE", CircleAlert],
];

interface AssignPlanDialogProps {
  tenantId: string;
  tenantName: string;
  current: SubscriptionDetail | null;
  onClose: () => void;
}

/** Create or replace a tenant's single live subscription. No payment is charged. */
export function AssignPlanDialog({
  tenantId,
  tenantName,
  current,
  onClose,
}: AssignPlanDialogProps) {
  const touch = useTouchSize();
  const plans = useActivePlans();
  const { put } = useSubscriptionMutations();
  const [planId, setPlanId] = useState(current?.plan_id ?? "");
  const [priceId, setPriceId] = useState(current?.price_id ?? "");
  const [status, setStatus] = useState<LiveSubscriptionStatus>(
    current && current.status !== "CANCELED" ? current.status : "ACTIVE",
  );
  const [trialEnd, setTrialEnd] = useState<ComponentProps<typeof DateInput>["value"]>(undefined);

  const items = plans.data?.items ?? [];
  const plan = items.find((candidate) => candidate.id === planId);
  const prices = plan?.prices.filter((price) => price.status === "ACTIVE") ?? [];
  const ready = Boolean(plan && priceId && prices.some((price) => price.id === priceId));

  const submit = () => {
    if (!ready) return;
    put.mutate(
      {
        tenantId,
        plan_id: planId,
        price_id: priceId,
        status,
        ...(status === "TRIALING" && trialEnd
          ? { trial_ends_at: `${trialEnd}T00:00:00+00:00` }
          : {}),
      },
      { onSuccess: onClose },
    );
  };

  return (
    <FormDialog
      title={current ? "Change plan" : "Assign plan"}
      subtitle={tenantName}
      submitLabel={current ? "Save plan" : "Assign plan"}
      isPending={put.isPending}
      error={put.error}
      isSubmitDisabled={!ready}
      onSubmit={submit}
      onClose={onClose}
    >
      {plans.isPending ? (
        <PanelSkeleton lines={3} />
      ) : plans.isError ? (
        <ErrorNotice
          error={plans.error}
          title="Could not load plans"
          onRetry={() => void plans.refetch()}
        />
      ) : items.length === 0 ? (
        <Text>Create an active plan before assigning one.</Text>
      ) : (
        <>
          <Selector
            label="Plan"
            value={planId}
            placeholder="Choose a plan"
            presentation="adaptive"
            onChange={(value) => {
              setPlanId(value);
              setPriceId("");
            }}
            options={items.map((item) => ({
              value: item.id,
              label: `${item.name} (${item.code})`,
            }))}
            isRequired
          />
          <Selector
            label="Price"
            value={priceId}
            placeholder={plan ? "Choose a price" : "Choose a plan first"}
            presentation="adaptive"
            isDisabled={!plan}
            onChange={setPriceId}
            options={prices.map((price) => ({
              value: price.id,
              label: `${formatMoney(price.amount, price.currency)} per ${intervalLabel(price.interval)}`,
            }))}
            status={
              plan && prices.length === 0
                ? {
                    type: "warning",
                    message: "This plan has no active prices. Add one on the Plans page.",
                  }
                : undefined
            }
            isRequired
          />
          <VStack gap={2}>
            <Text type="label">Status</Text>
            <SegmentedControl
              label="Status"
              value={status}
              onChange={(value) => setStatus(value as LiveSubscriptionStatus)}
              layout="fill"
              size={touch}
            >
              {LIVE_STATUSES.map(([value, Icon]) => (
                <SegmentedControlItem
                  key={value}
                  value={value}
                  label={sentenceCase(value)}
                  icon={<Icon aria-hidden="true" />}
                />
              ))}
            </SegmentedControl>
          </VStack>
          {status === "TRIALING" ? (
            <DateInput label="Trial ends" value={trialEnd} onChange={setTrialEnd} isOptional />
          ) : null}
        </>
      )}
    </FormDialog>
  );
}

interface CancelSubscriptionDialogProps {
  tenantId: string;
  tenantName: string;
  onClose: () => void;
}

export function CancelSubscriptionDialog({
  tenantId,
  tenantName,
  onClose,
}: CancelSubscriptionDialogProps) {
  const { cancel } = useSubscriptionMutations();
  const [mode, setMode] = useState<"period_end" | "now">("period_end");

  return (
    <ActionDialog
      title="Cancel subscription"
      description={`Cancel the subscription for ${tenantName}. No refund is issued.`}
      confirmLabel={mode === "now" ? "Cancel now" : "Cancel at period end"}
      dismissLabel="Keep subscription"
      destructive
      isPending={cancel.isPending}
      error={cancel.error}
      onClose={onClose}
      onConfirm={() =>
        cancel.mutate({ tenantId, atPeriodEnd: mode === "period_end" }, { onSuccess: onClose })
      }
    >
      <RadioList
        label="When"
        value={mode}
        onChange={(value) => setMode(value as "period_end" | "now")}
      >
        <RadioListItem value="period_end" label="At the end of the current period" />
        <RadioListItem value="now" label="Immediately" />
      </RadioList>
    </ActionDialog>
  );
}
