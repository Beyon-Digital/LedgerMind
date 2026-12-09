import { type KeyboardEvent, type PointerEvent, useRef, useState } from "react";

import { Icon } from "@astryxdesign/core/Icon";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { VisuallyHidden } from "@astryxdesign/core/VisuallyHidden";
import { Building2, Users } from "lucide-react";

import { formatCount } from "@/lib/format";
import type { CountSeriesPoint } from "@/lib/types";

interface SignupsChartProps {
  tenants: CountSeriesPoint[];
  users: CountSeriesPoint[];
}

const WIDTH = 100;
const HEIGHT = 40;

function toPoints(series: CountSeriesPoint[], max: number): string {
  if (series.length === 0) return "";
  const step = series.length > 1 ? WIDTH / (series.length - 1) : 0;
  return series
    .map((point, index) => {
      const x = series.length > 1 ? index * step : WIDTH / 2;
      const y = HEIGHT - (max === 0 ? 0 : (point.count / max) * HEIGHT);
      return `${x.toFixed(2)},${y.toFixed(2)}`;
    })
    .join(" ");
}

function total(series: CountSeriesPoint[]): number {
  return series.reduce((sum, point) => sum + point.count, 0);
}

/**
 * Two-line signups chart drawn as SVG. Series differ by dash pattern as well as colour,
 * the legend names them, and a visually hidden table carries every value for screen readers.
 */
/** Put both series on the union of their dates so a gap in one cannot shift the other. */
function align(a: CountSeriesPoint[], b: CountSeriesPoint[]) {
  const dates = [...new Set([...a, ...b].map((point) => point.date))].sort();
  const lookup = (series: CountSeriesPoint[]) => {
    const byDate = new Map(series.map((point) => [point.date, point.count]));
    return dates.map((date) => ({ date, count: byDate.get(date) ?? 0 }));
  };
  return { dates, tenants: lookup(a), users: lookup(b) };
}

export function SignupsChart({ tenants: rawTenants, users: rawUsers }: SignupsChartProps) {
  const { dates, tenants, users } = align(rawTenants, rawUsers);
  const max = Math.max(1, ...tenants.map((p) => p.count), ...users.map((p) => p.count));
  const first = dates[0];
  const last = dates[dates.length - 1];
  const frame = useRef<HTMLDivElement>(null);
  const [picked, setPicked] = useState<number | null>(null);
  const index = Math.min(picked ?? dates.length - 1, dates.length - 1);
  const markerX = dates.length > 1 ? (index / (dates.length - 1)) * WIDTH : WIDTH / 2;

  // Tap, click or drag along the plot to read a day's values. No hover required.
  const inspect = (event: PointerEvent) => {
    const box = frame.current?.getBoundingClientRect();
    if (!box || box.width === 0 || dates.length === 0) return;
    const ratio = Math.min(1, Math.max(0, (event.clientX - box.left) / box.width));
    setPicked(Math.round(ratio * (dates.length - 1)));
  };
  const step = (event: KeyboardEvent) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const delta = event.key === "ArrowLeft" ? -1 : 1;
    setPicked(Math.min(dates.length - 1, Math.max(0, index + delta)));
  };
  const summary = `Daily signups from ${first ?? "start"} to ${last ?? "end"}. Tenants: ${formatCount(
    total(tenants),
  )} in total. Users: ${formatCount(total(users))} in total. Peak ${formatCount(max)} per day.`;

  return (
    <VStack gap={2}>
      <HStack gap={4} wrap="wrap">
        <span className="legend-item">
          <svg className="legend-swatch" viewBox="0 0 12 4" aria-hidden="true">
            <line x1="0" y1="2" x2="12" y2="2" className="series-tenants" />
          </svg>
          <Icon icon={Building2} size="sm" color="secondary" />
          <Text type="supporting">Tenants {formatCount(total(tenants))}</Text>
        </span>
        <span className="legend-item">
          <svg className="legend-swatch" viewBox="0 0 12 4" aria-hidden="true">
            <line x1="0" y1="2" x2="12" y2="2" className="series-users" />
          </svg>
          <Icon icon={Users} size="sm" color="secondary" />
          <Text type="supporting">Users {formatCount(total(users))}</Text>
        </span>
      </HStack>
      <div
        className="chart-frame"
        ref={frame}
        role="group"
        tabIndex={0}
        aria-label="Signups chart. Use the left and right arrow keys, or tap, to read a day."
        onPointerDown={inspect}
        onPointerMove={(event) => event.buttons > 0 && inspect(event)}
        onKeyDown={step}
      >
        <span className="chart-max">
          <Text type="supporting" hasTabularNumbers>
            {formatCount(max)}
          </Text>
        </span>
        <span className="chart-min">
          <Text type="supporting" hasTabularNumbers>
            0
          </Text>
        </span>
        <svg
          className="chart-plot"
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          preserveAspectRatio="none"
          role="img"
          aria-label={summary}
        >
          <line x1="0" y1={HEIGHT} x2={WIDTH} y2={HEIGHT} className="chart-axis" />
          <line x1="0" y1="0" x2={WIDTH} y2="0" className="chart-grid" />
          <line x1={markerX} y1="0" x2={markerX} y2={HEIGHT} className="chart-marker" />
          <g className="chart-series">
            <polyline className="series-tenants" fill="none" points={toPoints(tenants, max)} />
            <polyline className="series-users" fill="none" points={toPoints(users, max)} />
          </g>
        </svg>
      </div>
      <Text type="body" hasTabularNumbers display="block" aria-live="polite">
        {dates[index] ?? ""}: {tenants[index]?.count ?? 0} tenants, {users[index]?.count ?? 0} users
      </Text>
      <HStack hAlign="between">
        <Text type="supporting">{first ?? ""}</Text>
        <Text type="supporting">{last ?? ""}</Text>
      </HStack>
      <VisuallyHidden>
        <table>
          <caption>Daily signups</caption>
          <thead>
            <tr>
              <th scope="col">Date</th>
              <th scope="col">Tenants</th>
              <th scope="col">Users</th>
            </tr>
          </thead>
          <tbody>
            {dates.map((date, index) => (
              <tr key={date}>
                <th scope="row">{date}</th>
                <td>{tenants[index]?.count ?? 0}</td>
                <td>{users[index]?.count ?? 0}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </VisuallyHidden>
    </VStack>
  );
}
