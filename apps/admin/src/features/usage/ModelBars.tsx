import { Bot } from "lucide-react";

import { BarList } from "@/components/BarList";

import { type Metric, type ModelSums, formatValue, percent, valueOf } from "./usage-summary";

const SHOWN = 8;

/** Each model's share, largest first. Choosing one filters the page to it. */
export function ModelBars({
  models,
  metric,
  selected,
  onSelect,
}: {
  models: ModelSums[];
  metric: Metric;
  selected: string;
  onSelect: (modelId: string) => void;
}) {
  const whole = models.reduce((sum, model) => sum + valueOf(model, metric), 0n);
  const rest = models.slice(SHOWN);
  const bar = (key: string, name: string, value: bigint) => ({
    key,
    name,
    icon: Bot,
    value,
    display: formatValue(value, metric),
    note: percent(value, whole),
  });

  return (
    <BarList
      label="Usage by model"
      items={[
        ...models.slice(0, SHOWN).map((model) => {
          const id = model.model_id;
          const item = bar(id ?? "", id ?? "Unknown model", valueOf(model, metric));
          return id === null
            ? item
            : {
                ...item,
                selected: selected === id,
                onSelect: () => onSelect(selected === id ? "" : id),
              };
        }),
        ...(rest.length > 0
          ? [
              bar(
                "more",
                `${rest.length} more models`,
                rest.reduce((sum, model) => sum + valueOf(model, metric), 0n),
              ),
            ]
          : []),
      ]}
    />
  );
}
