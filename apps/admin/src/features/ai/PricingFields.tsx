import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";

import { creditCost, formatCredits, isUnpriced } from "@/lib/credits";

import type { Connection, ConnectionErrors } from "./ConnectionFields";

/** What one thousand tokens each way cost, or null while a figure is not a valid decimal. */
export function sampleCost(
  value: Pick<Connection, "inputCredits" | "outputCredits" | "creditMultiplier">,
): string | null {
  const cost = creditCost(
    { prompt: 1000, completion: 1000 },
    { input: value.inputCredits, output: value.outputCredits, multiplier: value.creditMultiplier },
  );
  if (cost === null) return null;
  return isUnpriced({ input: value.inputCredits, output: value.outputCredits })
    ? "Unpriced"
    : `${formatCredits(cost)} credits`;
}

interface PricingFieldsProps {
  value: Connection;
  onChange: (patch: Partial<Connection>) => void;
  errors: ConnectionErrors;
  isDisabled?: boolean;
}

/** Credit rates for one provider, with the cost of a sample request worked out as you type. */
export function PricingFields({ value, onChange, errors, isDisabled = false }: PricingFieldsProps) {
  const err = (message: string | undefined) =>
    message ? ({ type: "error", message } as const) : undefined;
  const cost = sampleCost(value);
  return (
    <VStack gap={3}>
      <Text type="label">Credits</Text>
      <HStack gap={3} wrap="wrap">
        <TextInput
          label="Input credits per 1k tokens"
          value={value.inputCredits}
          onChange={(inputCredits) => onChange({ inputCredits })}
          inputMode="decimal"
          isOptional
          isDisabled={isDisabled}
          hasSpellCheck={false}
          status={err(errors.inputCredits)}
          statusVariant="detached"
        />
        <TextInput
          label="Output credits per 1k tokens"
          value={value.outputCredits}
          onChange={(outputCredits) => onChange({ outputCredits })}
          inputMode="decimal"
          isOptional
          isDisabled={isDisabled}
          hasSpellCheck={false}
          status={err(errors.outputCredits)}
          statusVariant="detached"
        />
        <TextInput
          label="Multiplier"
          value={value.creditMultiplier}
          onChange={(creditMultiplier) => onChange({ creditMultiplier })}
          inputMode="decimal"
          isRequired
          isDisabled={isDisabled}
          hasSpellCheck={false}
          status={err(errors.creditMultiplier)}
          statusVariant="detached"
        />
      </HStack>
      <HStack gap={2} wrap="wrap" vAlign="center" role="status">
        <Text type="supporting">Cost for 1,000 prompt + 1,000 completion tokens</Text>
        <Text weight="medium" hasTabularNumbers>
          {cost ?? "Unavailable"}
        </Text>
      </HStack>
    </VStack>
  );
}
