import { useState } from "react";

import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextArea } from "@astryxdesign/core/TextArea";
import { TextInput } from "@astryxdesign/core/TextInput";

import { ActionDialog } from "@/components/ActionDialog";
import { FormDialog } from "@/components/FormDialog";
import { useTouchSize } from "@/lib/breakpoint";
import { formatMoney, validateCurrency, validatePlanCode, validatePriceAmount } from "@/lib/money";
import { usePlanMutations } from "@/lib/queries";
import type { Plan, Price, PriceInterval } from "@/lib/types";

import { intervalIcon } from "./interval-icon";

interface PlanDialogProps {
  /** Omit to create a plan. */
  plan?: Plan;
  onClose: () => void;
}

export function PlanDialog({ plan, onClose }: PlanDialogProps) {
  const { create, update } = usePlanMutations();
  const mutation = plan ? update : create;
  const [code, setCode] = useState(plan?.code ?? "");
  const [name, setName] = useState(plan?.name ?? "");
  const [description, setDescription] = useState(plan?.description ?? "");
  const [submitted, setSubmitted] = useState(false);

  const codeCheck = plan ? { ok: true } : validatePlanCode(code);
  const nameOk = name.trim().length > 0;
  const showCodeError = !codeCheck.ok && (submitted || code.length > 0);

  return (
    <FormDialog
      title={plan ? "Edit plan" : "New plan"}
      submitLabel={plan ? "Save changes" : "Create plan"}
      isPending={mutation.isPending}
      error={mutation.error}
      onClose={onClose}
      onSubmit={() => {
        setSubmitted(true);
        if (!codeCheck.ok || !nameOk) return;
        if (plan) {
          update.mutate({ id: plan.id, name: name.trim(), description }, { onSuccess: onClose });
        } else {
          create.mutate({ code, name: name.trim(), description }, { onSuccess: onClose });
        }
      }}
    >
      <TextInput
        label="Code"
        description={
          plan ? "The code cannot be changed." : "Lower-case identifier, for example growth."
        }
        value={code}
        onChange={setCode}
        isDisabled={Boolean(plan)}
        isReadOnly={Boolean(plan)}
        isRequired={!plan}
        autoCapitalize="off"
        hasSpellCheck={false}
        hasAutoFocus={!plan}
        status={showCodeError ? { type: "error", message: codeCheck.message } : undefined}
        statusVariant="detached"
      />
      <TextInput
        label="Name"
        value={name}
        onChange={setName}
        isRequired
        hasAutoFocus={Boolean(plan)}
        status={submitted && !nameOk ? { type: "error", message: "Enter a plan name." } : undefined}
        statusVariant="detached"
      />
      <TextArea
        label="Description"
        value={description}
        onChange={setDescription}
        rows={3}
        isOptional
      />
    </FormDialog>
  );
}

const INTERVAL_OPTIONS: { value: PriceInterval; label: string }[] = [
  { value: "MONTH", label: "Month" },
  { value: "YEAR", label: "Year" },
];

export function PriceDialog({ plan, onClose }: { plan: Plan; onClose: () => void }) {
  const touch = useTouchSize();
  const { addPrice } = usePlanMutations();
  const [currency, setCurrency] = useState("INR");
  const [interval, setInterval] = useState<PriceInterval>("MONTH");
  const [amount, setAmount] = useState("");
  const [submitted, setSubmitted] = useState(false);

  const currencyCheck = validateCurrency(currency);
  const amountCheck = validatePriceAmount(amount);
  const showAmountError = !amountCheck.ok && (submitted || amount.length > 0);
  const showCurrencyError = !currencyCheck.ok && (submitted || currency.length > 0);

  return (
    <FormDialog
      title="Add price"
      subtitle={plan.name}
      submitLabel="Add price"
      isPending={addPrice.isPending}
      error={addPrice.error}
      onClose={onClose}
      onSubmit={() => {
        setSubmitted(true);
        if (!currencyCheck.ok || !amountCheck.ok) return;
        addPrice.mutate(
          { planId: plan.id, currency: currency.trim(), interval, amount: amount.trim() },
          { onSuccess: onClose },
        );
      }}
    >
      <TextInput
        label="Currency"
        description="ISO 4217 code, for example INR."
        value={currency}
        onChange={(value) => setCurrency(value.toUpperCase())}
        isRequired
        hasAutoFocus
        autoCapitalize="characters"
        hasSpellCheck={false}
        status={showCurrencyError ? { type: "error", message: currencyCheck.message } : undefined}
        statusVariant="detached"
      />
      <VStack gap={2}>
        <Text type="label">Billing interval</Text>
        <SegmentedControl
          label="Billing interval"
          value={interval}
          onChange={(value) => setInterval(value as PriceInterval)}
          layout="fill"
          size={touch}
        >
          {INTERVAL_OPTIONS.map((option) => {
            const Icon = intervalIcon(option.value);
            return (
              <SegmentedControlItem
                key={option.value}
                value={option.value}
                label={option.label}
                icon={<Icon aria-hidden="true" />}
              />
            );
          })}
        </SegmentedControl>
      </VStack>
      <TextInput
        label="Amount"
        description="Greater than zero, up to 4 decimal places."
        value={amount}
        onChange={setAmount}
        inputMode="decimal"
        isRequired
        hasSpellCheck={false}
        status={showAmountError ? { type: "error", message: amountCheck.message } : undefined}
        statusVariant="detached"
      />
    </FormDialog>
  );
}

export function ArchivePlanDialog({ plan, onClose }: { plan: Plan; onClose: () => void }) {
  const { archive } = usePlanMutations();
  return (
    <ActionDialog
      title="Archive plan"
      description={`Archive ${plan.name}? It can no longer be assigned. This fails while a live subscription uses it.`}
      confirmLabel="Archive plan"
      destructive
      isPending={archive.isPending}
      error={archive.error}
      onClose={onClose}
      onConfirm={() => archive.mutate(plan.id, { onSuccess: onClose })}
    />
  );
}

export function ArchivePriceDialog({
  plan,
  price,
  onClose,
}: {
  plan: Plan;
  price: Price;
  onClose: () => void;
}) {
  const { archivePrice } = usePlanMutations();
  return (
    <ActionDialog
      title="Archive price"
      description={`Archive ${formatMoney(price.amount, price.currency)} per ${price.interval === "MONTH" ? "month" : "year"} on ${plan.name}? Prices cannot be edited or restored. Add a new price to replace it.`}
      confirmLabel="Archive price"
      destructive
      isPending={archivePrice.isPending}
      error={archivePrice.error}
      onClose={onClose}
      onConfirm={() => archivePrice.mutate(price.id, { onSuccess: onClose })}
    />
  );
}
