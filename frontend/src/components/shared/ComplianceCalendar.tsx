import type { TaxDeadline } from "@/types";
import { clsx } from "clsx";

interface ComplianceCalendarProps {
  deadlines: TaxDeadline[];
}

const statusColors: Record<TaxDeadline["status"], string> = {
  upcoming: "bg-blue-100 text-blue-800",
  due_soon: "bg-yellow-100 text-yellow-800",
  overdue: "bg-red-100 text-red-800",
  filed: "bg-green-100 text-green-800",
};

export function ComplianceCalendar({ deadlines }: ComplianceCalendarProps) {
  const sorted = [...deadlines].sort(
    (a, b) => new Date(a.dueDate).getTime() - new Date(b.dueDate).getTime(),
  );

  return (
    <div className="rounded-lg border border-gray-200 bg-white">
      <div className="border-b border-gray-200 px-4 py-3">
        <h3 className="text-sm font-semibold text-gray-900">Tax & Compliance Calendar</h3>
      </div>
      <div className="divide-y divide-gray-100">
        {sorted.length === 0 && (
          <p className="px-4 py-6 text-center text-sm text-gray-400">No upcoming deadlines</p>
        )}
        {sorted.map((d) => (
          <div key={d.id} className="flex items-center justify-between px-4 py-3">
            <div>
              <p className="text-sm font-medium text-gray-900">{d.name}</p>
              <p className="text-xs text-gray-500">
                {d.jurisdiction} · {new Date(d.dueDate).toLocaleDateString()}
              </p>
            </div>
            <span
              className={clsx(
                "rounded-full px-2 py-0.5 text-xs font-medium",
                statusColors[d.status],
              )}
            >
              {d.status.replace("_", " ")}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
