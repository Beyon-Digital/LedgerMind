import { type KeyboardEvent, type PointerEvent, useRef, useState } from "react";

import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { formatCredits } from "@/lib/credits";
import { formatCount } from "@/lib/format";

import { type Metric, type Period, formatValue, ratio, valueOf } from "./usage-summary";

/**
 * One column per day or week for the chosen measure, from a single baseline. Point, tap or
 * use the arrow keys to read a column; the line under the plot carries every figure for it.
 */
export function UsageTrend({
  items,
  unit,
  metric,
  label,
}: {
  items: Period[];
  unit: "day" | "week";
  metric: Metric;
  label: string;
}) {
  const frame = useRef<HTMLDivElement>(null);
  const [picked, setPicked] = useState<number | null>(null);
  const values = items.map((item) => valueOf(item, metric));
  const max = values.reduce((top, value) => (value > top ? value : top), 0n);
  // Until someone picks a column, read out the latest one that has anything in it.
  const latest = values.reduce((found, value, index) => (value > 0n ? index : found), -1);
  const index = Math.min(picked ?? (latest >= 0 ? latest : items.length - 1), items.length - 1);
  const current = items[index];

  const inspect = (event: PointerEvent) => {
    const box = frame.current?.getBoundingClientRect();
    if (!box || box.width === 0 || items.length === 0) return;
    const at = (event.clientX - box.left) / box.width;
    setPicked(Math.min(items.length - 1, Math.max(0, Math.floor(at * items.length))));
  };
  const step = (event: KeyboardEvent) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const delta = event.key === "ArrowLeft" ? -1 : 1;
    setPicked(Math.min(items.length - 1, Math.max(0, index + delta)));
  };

  return (
    <VStack gap={2}>
      <Text type="supporting" hasTabularNumbers>
        Peak {formatValue(max, metric)}
      </Text>
      <div
        className="usage-columns"
        ref={frame}
        role="group"
        tabIndex={0}
        aria-label={`${label}. Use the left and right arrow keys, or tap, to read a ${unit}.`}
        onPointerDown={inspect}
        onPointerMove={inspect}
        onKeyDown={step}
      >
        {items.map((item, at) => (
          <span
            key={item.day}
            className="usage-column"
            data-picked={at === index || undefined}
            aria-hidden="true"
          >
            <span
              className="usage-bar"
              data-empty={values[at] === 0n || undefined}
              style={{ height: `${ratio(values[at] ?? 0n, max) * 100}%` }}
            />
          </span>
        ))}
      </div>
      <HStack hAlign="between">
        <Text type="supporting">{items[0]?.day ?? ""}</Text>
        <Text type="supporting">{items[items.length - 1]?.day ?? ""}</Text>
      </HStack>
      {current ? (
        <Text type="body" hasTabularNumbers display="block" aria-live="polite">
          {unit === "week" ? `Week of ${current.day}` : current.day}:{" "}
          {formatCredits(current.credits)} credits, {formatCount(current.runs)} runs,{" "}
          {formatCount(current.prompt_tokens + current.completion_tokens)} tokens
        </Text>
      ) : null}
    </VStack>
  );
}
