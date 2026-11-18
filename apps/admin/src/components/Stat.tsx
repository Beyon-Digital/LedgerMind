import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

interface StatProps {
  label: string;
  value: string;
  hint?: string;
}

/** One figure with its label. Tabular numerals keep columns of figures aligned. */
export function Stat({ label, value, hint }: StatProps) {
  return (
    <VStack gap={1} className="stat">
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
