import { Text } from "@astryxdesign/core/Text";
import { Bot, Boxes, Cable, Coins, Gauge, KeyRound, type LucideIcon } from "lucide-react";

import type { Column } from "@/components/DataTable";
import type { Provider } from "@/lib/types";

const FACT_ICONS: Record<string, LucideIcon> = {
  kind: Boxes,
  wire_api: Cable,
  limits: Gauge,
  credits: Coins,
  models: Bot,
  key: KeyRound,
};

/**
 * One card per provider on wide screens, where eight columns do not fit side by side. It
 * draws the same cells as the list on a phone, and every field has its picture.
 */
export function ProviderCards({
  columns,
  rows,
}: {
  columns: Column<Provider>[];
  rows: Provider[];
}) {
  const cell = (key: string) => columns.find((column) => column.key === key);
  const facts = columns.filter((column) => column.key in FACT_ICONS);

  return (
    <ul className="card-grid provider-cards" aria-label="AI providers">
      {rows.map((provider) => (
        <li key={provider.id} className="usage-panel">
          <div className="provider-head">
            {cell("label")?.render(provider)}
            {cell("status")?.render(provider)}
          </div>
          <dl className="provider-facts">
            {facts.map((column) => {
              const Icon = FACT_ICONS[column.key] ?? Boxes;
              return (
                <div key={column.key}>
                  <dt>
                    <Icon aria-hidden="true" />
                    <Text type="supporting">{column.header}</Text>
                  </dt>
                  <dd>{column.render(provider)}</dd>
                </div>
              );
            })}
          </dl>
          <div className="provider-actions">{cell("actions")?.render(provider)}</div>
        </li>
      ))}
    </ul>
  );
}
