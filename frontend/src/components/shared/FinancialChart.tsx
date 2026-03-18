import {
  BarChart, Bar, LineChart, Line, AreaChart, Area,
  XAxis, YAxis, CartesianGrid, Tooltip, ResponsiveContainer, Legend,
} from "recharts";

type ChartType = "bar" | "line" | "area" | "stacked-bar";

interface FinancialChartProps {
  type: ChartType;
  data: Record<string, unknown>[];
  xKey: string;
  yKeys: { key: string; color: string; label: string }[];
  height?: number;
}

function formatCurrency(value: number): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: "USD",
    minimumFractionDigits: 0,
    maximumFractionDigits: 0,
  }).format(value);
}

export function FinancialChart({ type, data, xKey, yKeys, height = 300 }: FinancialChartProps) {
  const commonProps = {
    data,
    margin: { top: 5, right: 20, left: 10, bottom: 5 },
  };

  const renderContent = () => {
    switch (type) {
      case "bar":
      case "stacked-bar":
        return (
          <BarChart {...commonProps}>
            <CartesianGrid strokeDasharray="3 3" />
            <XAxis dataKey={xKey} tick={{ fontSize: 12 }} />
            <YAxis tickFormatter={formatCurrency} tick={{ fontSize: 12 }} />
            <Tooltip formatter={(val: number) => formatCurrency(val)} />
            <Legend />
            {yKeys.map((y) => (
              <Bar
                key={y.key}
                dataKey={y.key}
                name={y.label}
                fill={y.color}
                stackId={type === "stacked-bar" ? "stack" : undefined}
              />
            ))}
          </BarChart>
        );
      case "line":
        return (
          <LineChart {...commonProps}>
            <CartesianGrid strokeDasharray="3 3" />
            <XAxis dataKey={xKey} tick={{ fontSize: 12 }} />
            <YAxis tickFormatter={formatCurrency} tick={{ fontSize: 12 }} />
            <Tooltip formatter={(val: number) => formatCurrency(val)} />
            <Legend />
            {yKeys.map((y) => (
              <Line key={y.key} dataKey={y.key} name={y.label} stroke={y.color} strokeWidth={2} />
            ))}
          </LineChart>
        );
      case "area":
        return (
          <AreaChart {...commonProps}>
            <CartesianGrid strokeDasharray="3 3" />
            <XAxis dataKey={xKey} tick={{ fontSize: 12 }} />
            <YAxis tickFormatter={formatCurrency} tick={{ fontSize: 12 }} />
            <Tooltip formatter={(val: number) => formatCurrency(val)} />
            <Legend />
            {yKeys.map((y) => (
              <Area key={y.key} dataKey={y.key} name={y.label} stroke={y.color} fill={y.color} fillOpacity={0.2} />
            ))}
          </AreaChart>
        );
    }
  };

  return (
    <ResponsiveContainer width="100%" height={height}>
      {renderContent()}
    </ResponsiveContainer>
  );
}
