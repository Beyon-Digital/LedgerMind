import * as React from "react";

import { sumMoney } from "@finops/api-client";

import { cn } from "../lib/utils";
import { formatAmount, toNumber } from "./report-format";

export type ReportChartKind = "bar" | "line" | "pie";

export interface ReportChartSeries {
  name: string;
  /** Exact decimal strings; parsed to numbers only to draw. */
  values: readonly string[];
}

export interface ReportChartData {
  kind: ReportChartKind;
  labels: readonly string[];
  series: readonly ReportChartSeries[];
  currency: string | null;
}

export const REPORT_CHART_MAX_LABELS = 60;
export const REPORT_CHART_MAX_SERIES = 4;

const KIND_WORDS: Record<ReportChartKind, string> = {
  bar: "Bar chart",
  line: "Line chart",
  pie: "Pie chart",
};

/* Swatches: the theme has no chart palette, so a mark is told apart by its fill
 * pattern (and, for lines, its dash and marker shape) as well as its colour. */
const COLORS = ["accent", "text-2", "text-3", "text"] as const;
const PATTERNS = ["solid", "diagonal", "dots", "cross"] as const;
const FILL = {
  accent: "fill-accent",
  "text-2": "fill-text-2",
  "text-3": "fill-text-3",
  text: "fill-text",
} as const;
const STROKE = {
  accent: "stroke-accent",
  "text-2": "stroke-text-2",
  "text-3": "stroke-text-3",
  text: "stroke-text",
} as const;
const DASH = [undefined, "6 4", "2 3", "8 3 2 3"] as const;

interface Swatch {
  color: (typeof COLORS)[number];
  pattern: (typeof PATTERNS)[number];
}
/** Eight distinct (colour, pattern) pairs: series use the first four, a pie's
 * slices up to eight. */
function swatchAt(index: number): Swatch {
  const i = index % 8;
  return {
    color: COLORS[i % 4] as Swatch["color"],
    pattern: PATTERNS[(i + (i >= 4 ? 1 : 0)) % 4] as Swatch["pattern"],
  };
}

const safeId = (raw: string): string => raw.replace(/[^a-zA-Z0-9_-]/g, "");

/** The definition a patterned fill points at; solid swatches need none. */
function SwatchDefs({ id, index }: { id: string; index: number }) {
  const { color, pattern } = swatchAt(index);
  if (pattern === "solid") return null;
  const stroke = STROKE[color];
  const fill = FILL[color];
  return (
    <pattern id={id} patternUnits="userSpaceOnUse" width="6" height="6">
      <rect width="6" height="6" className="fill-surface" />
      {pattern === "diagonal" ? (
        <path
          d="M-1 1 L1 -1 M0 6 L6 0 M5 7 L7 5"
          fill="none"
          strokeWidth="1.5"
          className={stroke}
        />
      ) : null}
      {pattern === "dots" ? <circle cx="3" cy="3" r="1.25" className={fill} /> : null}
      {pattern === "cross" ? (
        <path d="M0 3 H6 M3 0 V6" fill="none" strokeWidth="1.25" className={stroke} />
      ) : null}
    </pattern>
  );
}

/** What a mark is painted with: a solid colour class, or its pattern's url. */
function paint(swatch: Swatch, id: string): { className?: string; fill?: string } {
  return swatch.pattern === "solid"
    ? { className: FILL[swatch.color] }
    : { fill: `url(#${id})`, className: STROKE[swatch.color] };
}

function LegendSwatch({ index }: { index: number }) {
  const uid = safeId(React.useId());
  const id = `${uid}-legend`;
  const swatch = swatchAt(index);
  const painted = paint(swatch, id);
  return (
    <svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" className="shrink-0">
      <defs>
        <SwatchDefs id={id} index={index} />
      </defs>
      <rect
        x="1"
        y="1"
        width="14"
        height="14"
        rx="2"
        strokeWidth="1"
        className={cn(painted.className, STROKE[swatch.color])}
        fill={painted.fill}
      />
    </svg>
  );
}

function useWidth(fallback: number): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = React.useRef<HTMLDivElement | null>(null);
  const [width, setWidth] = React.useState(fallback);
  React.useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    const read = () => {
      const w = Math.floor(node.clientWidth);
      if (w > 0) setWidth((prev) => (prev === w ? prev : w));
    };
    read();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(read);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  return [ref, Math.max(width, 240)];
}

/** Round ticks that include zero. Never NaN, whatever the data. */
export function niceTicks(min: number, max: number): number[] {
  const lo = Math.min(0, min);
  let hi = Math.max(0, max);
  if (lo === hi) hi = lo + 1;
  const raw = (hi - lo) / 4;
  const magnitude = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / magnitude;
  const step = (norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 5 ? 5 : 10) * magnitude;
  const start = Math.floor(lo / step) * step;
  const end = Math.ceil(hi / step) * step;
  const ticks: number[] = [];
  for (let k = 0; start + k * step <= end + step / 2 && k < 12; k += 1) {
    ticks.push(Number((start + k * step).toPrecision(12)));
  }
  return ticks;
}

const clip = (text: string, max: number) =>
  text.length > max ? `${text.slice(0, max - 1)}…` : text;

interface Normalised {
  labels: string[];
  series: { name: string; raw: string[]; values: number[] }[];
}

function normalise(chart: ReportChartData): Normalised {
  const labels = chart.labels.slice(0, REPORT_CHART_MAX_LABELS);
  const series = chart.series.slice(0, REPORT_CHART_MAX_SERIES).map((s) => {
    const raw = labels.map((_, i) => String(s.values[i] ?? "0"));
    return { name: s.name, raw, values: raw.map(toNumber) };
  });
  return { labels, series };
}

const PLOT_HEIGHT = 220;
const PAD_TOP = 12;
const PAD_RIGHT = 12;
const PAD_BOTTOM = 28;

function Axes({
  ticks,
  currency,
  left,
  width,
  yOf,
}: {
  ticks: number[];
  currency: string | null;
  left: number;
  width: number;
  yOf: (v: number) => number;
}) {
  return (
    <g>
      {ticks.map((tick) => (
        <g key={tick}>
          <line
            x1={left}
            x2={width - PAD_RIGHT}
            y1={yOf(tick)}
            y2={yOf(tick)}
            strokeWidth="1"
            className={tick === 0 ? "stroke-border-strong" : "stroke-border"}
          />
          <text
            x={left - 8}
            y={yOf(tick)}
            textAnchor="end"
            dominantBaseline="central"
            className="fill-text-3 text-xs tabular-nums"
          >
            {formatAmount(tick, currency, "compact")}
          </text>
        </g>
      ))}
    </g>
  );
}

function CartesianChart({
  chart,
  data,
  uid,
  name,
}: {
  chart: ReportChartData;
  data: Normalised;
  uid: string;
  name: string;
}) {
  const [ref, width] = useWidth(560);
  const all = data.series.flatMap((s) => s.values);
  const ticks = niceTicks(Math.min(...all), Math.max(...all));
  const lo = ticks[0] ?? 0;
  const hi = ticks[ticks.length - 1] ?? 1;
  const tickText = ticks.map((t) => formatAmount(t, chart.currency, "compact"));
  const left = Math.max(...tickText.map((t) => t.length)) * 7 + 16;
  const plotW = Math.max(width - left - PAD_RIGHT, 1);
  const y1 = PLOT_HEIGHT - PAD_BOTTOM;
  const yOf = (v: number) => y1 - ((v - lo) / (hi - lo || 1)) * (y1 - PAD_TOP);
  const n = data.labels.length;
  const band = plotW / n;
  const every = Math.max(1, Math.ceil(56 / band));
  const zero = yOf(0);
  const marks = data.series.length;

  return (
    <div ref={ref} className="w-full">
      <svg
        role="img"
        aria-label={name}
        viewBox={`0 0 ${width} ${PLOT_HEIGHT}`}
        className="block h-auto w-full"
        data-slot="report-chart-svg"
        data-kind={chart.kind}
      >
        <defs>
          {data.series.map((s, i) => (
            <SwatchDefs key={s.name + i} id={`${uid}-s${i}`} index={i} />
          ))}
        </defs>
        <Axes ticks={ticks} currency={chart.currency} left={left} width={width} yOf={yOf} />
        {chart.kind === "bar"
          ? data.series.map((s, si) => {
              const painted = paint(swatchAt(si), `${uid}-s${si}`);
              const groupW = band * 0.7;
              const barW = Math.max(groupW / marks - 2, 1);
              return s.values.map((v, i) => {
                const x = left + band * i + (band - groupW) / 2 + si * (groupW / marks) + 1;
                const y = Math.min(yOf(v), zero);
                const h = Math.abs(yOf(v) - zero);
                return (
                  <rect
                    key={`${si}-${i}`}
                    data-mark="bar"
                    x={x}
                    y={y}
                    width={barW}
                    height={h}
                    strokeWidth="1"
                    className={painted.className}
                    fill={painted.fill}
                  >
                    <title>{`${data.labels[i]}, ${s.name}: ${formatAmount(s.raw[i] ?? "0", chart.currency)}`}</title>
                  </rect>
                );
              });
            })
          : data.series.map((s, si) => {
              const color = swatchAt(si).color;
              const points = s.values.map((v, i) => ({ x: left + band * (i + 0.5), y: yOf(v) }));
              const dots = n <= 24;
              return (
                <g key={s.name + si}>
                  {n > 1 ? (
                    <polyline
                      data-mark="line"
                      points={points.map((p) => `${p.x},${p.y}`).join(" ")}
                      fill="none"
                      strokeWidth="2"
                      strokeLinejoin="round"
                      strokeLinecap="round"
                      strokeDasharray={DASH[si]}
                      className={STROKE[color]}
                    />
                  ) : null}
                  {dots || n === 1
                    ? points.map((p, i) => (
                        <Marker
                          key={i}
                          shape={si}
                          x={p.x}
                          y={p.y}
                          className={FILL[color]}
                          label={`${data.labels[i]}, ${s.name}: ${formatAmount(s.raw[i] ?? "0", chart.currency)}`}
                        />
                      ))
                    : null}
                </g>
              );
            })}
        {data.labels.map((label, i) =>
          i % every === 0 ? (
            <text
              key={i}
              x={left + band * (i + 0.5)}
              y={PLOT_HEIGHT - 8}
              textAnchor="middle"
              className="fill-text-3 text-xs"
            >
              {clip(label, Math.max(Math.floor((band * every) / 7), 3))}
            </text>
          ) : null,
        )}
      </svg>
    </div>
  );
}

/** A line point; its shape follows the series so it never relies on colour. */
function Marker({
  shape,
  x,
  y,
  className,
  label,
}: {
  shape: number;
  x: number;
  y: number;
  className: string;
  label: string;
}) {
  const title = <title>{label}</title>;
  if (shape === 1)
    return (
      <rect data-mark="point" x={x - 3.5} y={y - 3.5} width="7" height="7" className={className}>
        {title}
      </rect>
    );
  if (shape === 2)
    return (
      <polygon
        data-mark="point"
        points={`${x},${y - 4.5} ${x + 4.5},${y + 3.5} ${x - 4.5},${y + 3.5}`}
        className={className}
      >
        {title}
      </polygon>
    );
  if (shape === 3)
    return (
      <polygon
        data-mark="point"
        points={`${x},${y - 5} ${x + 5},${y} ${x},${y + 5} ${x - 5},${y}`}
        className={className}
      >
        {title}
      </polygon>
    );
  return (
    <circle data-mark="point" cx={x} cy={y} r="3.5" className={className}>
      {title}
    </circle>
  );
}

const MAX_SLICES = 8;
const PIE_SIZE = 160;

function polar(angle: number, r: number): [number, number] {
  return [PIE_SIZE / 2 + r * Math.cos(angle), PIE_SIZE / 2 + r * Math.sin(angle)];
}

function PieChart({
  chart,
  data,
  uid,
  name,
}: {
  chart: ReportChartData;
  data: Normalised;
  uid: string;
  name: string;
}) {
  const first = data.series[0];
  const positives = data.labels
    .map((label, i) => ({ label, value: first?.values[i] ?? 0, raw: first?.raw[i] ?? "0" }))
    .filter((p) => p.value > 0);
  const otherTotal = positives.slice(MAX_SLICES - 1).reduce((sum, p) => sum + p.value, 0);
  const slices =
    positives.length > MAX_SLICES
      ? [
          ...positives.slice(0, MAX_SLICES - 1),
          {
            label: "Other",
            value: otherTotal,
            // Money is added as text; the float above only sizes the slice.
            raw: chart.currency
              ? sumMoney(positives.slice(MAX_SLICES - 1).map((p) => p.raw)).replaceAll(",", "")
              : String(otherTotal),
          },
        ]
      : positives;
  const total = slices.reduce((sum, p) => sum + p.value, 0) || 1;
  const percent = new Intl.NumberFormat("en-US", { style: "percent", maximumFractionDigits: 1 });
  let angle = -Math.PI / 2;

  return (
    <div className="flex flex-wrap items-center gap-4">
      <svg
        role="img"
        aria-label={name}
        viewBox={`0 0 ${PIE_SIZE} ${PIE_SIZE}`}
        width={PIE_SIZE}
        height={PIE_SIZE}
        className="block max-w-full shrink-0"
        data-slot="report-chart-svg"
        data-kind="pie"
      >
        <defs>
          {slices.map((s, i) => (
            <SwatchDefs key={s.label + i} id={`${uid}-s${i}`} index={i} />
          ))}
        </defs>
        {slices.map((s, i) => {
          const painted = paint(swatchAt(i), `${uid}-s${i}`);
          const sweep = (s.value / total) * Math.PI * 2;
          const title = (
            <title>{`${s.label}: ${formatAmount(s.raw, chart.currency)} (${percent.format(s.value / total)})`}</title>
          );
          const common = {
            "data-mark": "slice",
            strokeWidth: 2,
            className: cn(painted.className, "stroke-surface"),
            fill: painted.fill,
          } as const;
          if (slices.length === 1) {
            return (
              <circle key={i} cx={PIE_SIZE / 2} cy={PIE_SIZE / 2} r={PIE_SIZE / 2 - 2} {...common}>
                {title}
              </circle>
            );
          }
          const [x0, y0] = polar(angle, PIE_SIZE / 2 - 2);
          angle += sweep;
          const [x1, y1] = polar(angle, PIE_SIZE / 2 - 2);
          const d = `M${PIE_SIZE / 2},${PIE_SIZE / 2} L${x0},${y0} A${PIE_SIZE / 2 - 2},${PIE_SIZE / 2 - 2} 0 ${sweep > Math.PI ? 1 : 0} 1 ${x1},${y1} Z`;
          return (
            <path key={i} d={d} {...common}>
              {title}
            </path>
          );
        })}
      </svg>
      <ul className="m-0 flex min-w-0 flex-1 list-none flex-col gap-1 p-0 text-sm text-text-2">
        {slices.map((s, i) => (
          <li key={s.label + i} className="flex min-w-0 items-center gap-2">
            <LegendSwatch index={i} />
            <span className="min-w-0 flex-1 truncate">{s.label}</span>
            <span className="shrink-0 text-text tabular-nums">
              {formatAmount(s.raw, chart.currency)}
            </span>
            <span className="w-12 shrink-0 text-right text-text-3 tabular-nums">
              {percent.format(s.value / total)}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function summary(title: string, chart: ReportChartData, data: Normalised): string {
  const all = data.series.flatMap((s) => s.values);
  const points = data.labels.length;
  const rows = data.series.flatMap((s) => s.raw.map((raw, i) => ({ raw, v: s.values[i] ?? 0 })));
  const min = rows.reduce((a, b) => (b.v < a.v ? b : a), rows[0] as (typeof rows)[number]);
  const max = rows.reduce((a, b) => (b.v > a.v ? b : a), rows[0] as (typeof rows)[number]);
  const unit = chart.kind === "pie" ? "slice" : "point";
  const count = chart.kind === "pie" ? all.filter((v) => v > 0).length : points;
  const names = data.series.length > 1 ? ` and ${data.series.length} series` : "";
  return `${title}. ${KIND_WORDS[chart.kind]} with ${count} ${unit}${count === 1 ? "" : "s"}${names}, from ${formatAmount(min.raw, chart.currency)} to ${formatAmount(max.raw, chart.currency)}.`;
}

/** A report's chart as inline SVG: bars, lines or a pie. No chart library; the
 * data is also in a visually hidden table for assistive technology. */
export function ReportChart({
  title,
  chart,
  className,
}: {
  title: string;
  chart: ReportChartData;
  className?: string;
}): React.JSX.Element {
  const uid = safeId(React.useId());
  const data = normalise(chart);
  const empty =
    data.labels.length === 0 ||
    data.series.length === 0 ||
    (chart.kind === "pie" && !(data.series[0]?.values ?? []).some((v) => v > 0));
  if (empty) {
    return (
      <div
        role="img"
        aria-label={`${title}. ${KIND_WORDS[chart.kind]}, no data.`}
        data-slot="report-chart"
        data-state="empty"
        className={cn("text-sm text-text-3", className)}
      >
        No data
      </div>
    );
  }
  const name = summary(title, chart, data);
  const multi = data.series.length > 1 && chart.kind !== "pie";
  const body =
    chart.kind === "pie" ? (
      <PieChart chart={chart} data={data} uid={uid} name={name} />
    ) : (
      <CartesianChart chart={chart} data={data} uid={uid} name={name} />
    );
  return (
    <figure data-slot="report-chart" className={cn("m-0 flex min-w-0 flex-col gap-2", className)}>
      {body}
      {multi ? (
        <ul
          data-slot="report-chart-legend"
          className="m-0 flex list-none flex-wrap gap-x-4 gap-y-1 p-0 text-xs text-text-2"
        >
          {data.series.map((s, i) => (
            <li key={s.name + i} className="flex items-center gap-1">
              <LegendSwatch index={i} />
              {s.name}
            </li>
          ))}
        </ul>
      ) : null}
      <table className="sr-only" data-slot="report-chart-data">
        <caption>{title}</caption>
        <thead>
          <tr>
            <th scope="col">Category</th>
            {data.series.map((s, i) => (
              <th key={s.name + i} scope="col">
                {s.name}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data.labels.map((label, i) => (
            <tr key={i}>
              <th scope="row">{label}</th>
              {data.series.map((s, si) => (
                <td key={si}>{formatAmount(s.raw[i] ?? "0", chart.currency)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </figure>
  );
}
