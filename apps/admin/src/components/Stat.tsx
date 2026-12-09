import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import type { LucideIcon } from "lucide-react";

import { IconChip } from "./Visual";

interface StatProps {
  label: string;
  value: string;
  hint?: string;
  icon?: LucideIcon;
}

/** One figure with its picture and label. Tabular numerals keep columns of figures aligned. */
export function Stat({ label, value, hint, icon }: StatProps) {
  return (
    <VStack gap={1} className="stat">
      {icon ? <IconChip icon={icon} size="sm" /> : null}
      <Text type="supporting">{label}</Text>
      {/* Keyed by value so a changed figure fades in again. */}
      <span className="stat-value" key={value}>
        <Text size="2xl" weight="semibold" hasTabularNumbers>
          {value}
        </Text>
      </span>
      {hint ? <Text type="supporting">{hint}</Text> : null}
    </VStack>
  );
}
