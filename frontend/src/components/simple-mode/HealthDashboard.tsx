import { clsx } from "clsx";
import { DollarSign, AlertTriangle, Calendar, ArrowLeftRight } from "lucide-react";

interface HealthIndicator {
  label: string;
  value: string;
  status: "green" | "yellow" | "red";
  icon: React.ElementType;
}

interface HealthDashboardProps {
  indicators?: HealthIndicator[];
}

const defaultIndicators: HealthIndicator[] = [
  { label: "Cash Runway", value: "6.2 months", status: "green", icon: DollarSign },
  { label: "Overdue Invoices", value: "3 invoices", status: "yellow", icon: AlertTriangle },
  { label: "Next Tax Deadline", value: "14 days", status: "yellow", icon: Calendar },
  { label: "Reconciliation Lag", value: "2 days", status: "green", icon: ArrowLeftRight },
];

const statusStyles = {
  green: { bg: "bg-green-50", border: "border-green-200", dot: "bg-ledger-green", text: "text-green-800" },
  yellow: { bg: "bg-yellow-50", border: "border-yellow-200", dot: "bg-yellow-400", text: "text-yellow-800" },
  red: { bg: "bg-red-50", border: "border-red-200", dot: "bg-ledger-red", text: "text-red-800" },
};

export function HealthDashboard({ indicators = defaultIndicators }: HealthDashboardProps) {
  return (
    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
      {indicators.map((ind) => {
        const Icon = ind.icon;
        const style = statusStyles[ind.status];
        return (
          <div key={ind.label} className={clsx("rounded-xl border p-4", style.bg, style.border)}>
            <div className="flex items-center justify-between">
              <Icon className="h-5 w-5 text-gray-500" />
              <span className={clsx("h-2.5 w-2.5 rounded-full", style.dot)} />
            </div>
            <p className="mt-3 text-2xl font-bold text-gray-900">{ind.value}</p>
            <p className={clsx("mt-1 text-sm font-medium", style.text)}>{ind.label}</p>
          </div>
        );
      })}
    </div>
  );
}
