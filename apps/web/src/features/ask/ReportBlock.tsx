//! A report the Copilot built: its chart above its table, in one quiet card.

import { Download } from "@finops/ui/icons";
import { ReportChart, ReportTable, tableToCsv } from "@finops/ui/ai-elements";
import { Button, Disclosure } from "@finops/ui/primitives";

import type { ReportView } from "./report-view";

/** A file name from the report's title: letters, digits and dashes. */
function csvName(title: string): string {
  const slug = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return `${slug || "report"}.csv`;
}

function downloadCsv(name: string, csv: string): void {
  const url = URL.createObjectURL(new Blob([csv], { type: "text/csv;charset=utf-8" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

export function ReportBlock({ view }: { view: ReportView }): React.JSX.Element {
  const { chart, table, title } = view;
  const shown = table ? Math.min(table.rows.length, 50) : 0;
  const rowWords =
    view.rowCount > shown
      ? `first ${shown} of ${view.rowCount} rows`
      : `${shown} ${shown === 1 ? "row" : "rows"}`;
  return (
    <section
      data-slot="report-block"
      aria-label={title}
      className="mt-2 flex min-w-0 flex-col gap-3 rounded-card border border-border bg-surface p-4"
    >
      <div className="flex min-w-0 items-center justify-between gap-2">
        <h3 className="m-0 min-w-0 truncate text-sm font-medium text-text">{title}</h3>
        {table ? (
          <Button
            variant="ghost"
            size="icon"
            aria-label="Download CSV"
            title="Download CSV"
            onClick={() => downloadCsv(csvName(title), tableToCsv(table))}
          >
            <Download aria-hidden="true" />
          </Button>
        ) : null}
      </div>
      {chart ? <ReportChart title={title} chart={chart} /> : null}
      {table ? (
        <Disclosure summary={`Table, ${rowWords}`} defaultOpen={!chart}>
          <ReportTable title={title} table={table} currency={chart?.currency ?? null} />
        </Disclosure>
      ) : null}
    </section>
  );
}
