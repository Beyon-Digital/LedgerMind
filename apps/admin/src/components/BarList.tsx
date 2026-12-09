import { Link } from "@astryxdesign/core/Link";
import { Text } from "@astryxdesign/core/Text";
import type { LucideIcon } from "lucide-react";

export interface BarItem {
  key: string;
  name: string;
  icon?: LucideIcon;
  /** Length of the bar. A BigInt keeps exact credit figures out of floats. */
  value: bigint | number;
  /** The figure as shown. */
  display: string;
  /** Quiet second figure, such as a share. */
  note?: string;
  href?: string;
  /** Makes the row a toggle. */
  onSelect?: () => void;
  selected?: boolean;
}

function width(value: bigint, top: bigint): number {
  if (top <= 0n || value <= 0n) return 0;
  return Math.min(100, Number((value * 10_000n) / top) / 100);
}

const whole = (value: bigint | number) =>
  typeof value === "bigint" ? value : BigInt(Math.round(value));

/** Named horizontal bars scaled to the largest one. Every figure is also written out. */
export function BarList({ label, items }: { label: string; items: BarItem[] }) {
  const top = items.reduce((max, item) => (whole(item.value) > max ? whole(item.value) : max), 0n);
  return (
    <ul className="bar-list" aria-label={label}>
      {items.map((item) => {
        const Icon = item.icon;
        const body = (
          <>
            <span className="bar-head">
              <span className="bar-name">
                {Icon ? <Icon aria-hidden="true" /> : null}
                {item.href ? (
                  <Link href={item.href} color="accent">
                    {item.name}
                  </Link>
                ) : (
                  <Text wordBreak="break-all">{item.name}</Text>
                )}
              </span>
              <span className="bar-figure">
                <Text hasTabularNumbers weight="semibold">
                  {item.display}
                </Text>
                {item.note ? (
                  <Text type="supporting" hasTabularNumbers>
                    {item.note}
                  </Text>
                ) : null}
              </span>
            </span>
            <span className="bar-track" aria-hidden="true">
              <span className="bar-fill" style={{ width: `${width(whole(item.value), top)}%` }} />
            </span>
          </>
        );
        return (
          <li key={item.key}>
            {item.onSelect ? (
              <button
                type="button"
                className="bar-row bar-row-button"
                aria-pressed={item.selected ?? false}
                onClick={item.onSelect}
              >
                {body}
              </button>
            ) : (
              <span className="bar-row">{body}</span>
            )}
          </li>
        );
      })}
    </ul>
  );
}
