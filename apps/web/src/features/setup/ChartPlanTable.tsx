//! A chart plan, row by row, with what applying it would do in words. Rows with
//! a problem come first; rows nothing happens to are one tap away.

import { useState } from "react";
import {
  chartTypeLabel,
  type ChartPlanCounts,
  type ChartPlanRow,
  type ChartRowAction,
} from "@finops/api-client";
import {
  Badge,
  EmptyState,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@finops/ui/primitives";

import { useViewport } from "../../app/viewport";

type View = "invalid" | "changes" | "keep" | "unchanged";

const VIEWS: ReadonlyArray<{ id: View; label: string; actions: readonly ChartRowAction[] }> = [
  { id: "invalid", label: "Problems", actions: ["invalid"] },
  { id: "changes", label: "Changes", actions: ["create", "update"] },
  { id: "keep", label: "Left as they are", actions: ["keep"] },
  { id: "unchanged", label: "Already there", actions: ["unchanged"] },
];

function actionWords(row: ChartPlanRow): string {
  switch (row.action) {
    case "create":
      return "New";
    case "update":
      return `Changes ${row.changes.join(" and ") || "the account"}`;
    case "invalid":
      return "Problem";
    case "keep":
      return "Left as it is";
    default:
      return "Already there";
  }
}

function Outcome({ row }: { row: ChartPlanRow }): React.JSX.Element {
  return <Badge tone={row.action === "invalid" ? "danger" : "neutral"}>{actionWords(row)}</Badge>;
}

export function ChartPlanTable({
  label,
  rows,
  counts,
  fromFile = false,
}: {
  label: string;
  rows: readonly ChartPlanRow[];
  counts: ChartPlanCounts;
  /** The rows are a spreadsheet's, so a problem names its row. */
  fromFile?: boolean;
}): React.JSX.Element {
  const { compact } = useViewport();
  const count = (actions: readonly ChartRowAction[]) =>
    actions.reduce((sum, action) => sum + counts[action], 0);
  const views = VIEWS.filter((view) => count(view.actions) > 0);
  const [picked, setPicked] = useState<View | null>(null);
  const current = views.find((view) => view.id === picked) ?? views[0];
  if (!current) return <EmptyState icon="accounting" message="No accounts." />;
  const shown = rows.filter((row) => current.actions.includes(row.action));

  return (
    <Tabs
      value={current.id}
      onValueChange={(next) => setPicked(next as View)}
      className="flex flex-col gap-3"
    >
      <TabsList aria-label="Rows">
        {views.map((view) => (
          <TabsTrigger key={view.id} value={view.id}>
            {`${view.label} · ${count(view.actions)}`}
          </TabsTrigger>
        ))}
      </TabsList>
      <TabsContent value={current.id}>
        <Table aria-label={label}>
          <TableHeader>
            <TableRow>
              <TableHead>Code</TableHead>
              <TableHead>Account</TableHead>
              {compact ? null : (
                <>
                  <TableHead>Type</TableHead>
                  <TableHead>Under</TableHead>
                  <TableHead>Outcome</TableHead>
                </>
              )}
            </TableRow>
          </TableHeader>
          <TableBody>
            {shown.map((row) => (
              <TableRow key={`${row.row}-${row.code}`}>
                <TableCell className="whitespace-nowrap align-top tabular-nums">
                  {row.code || "—"}
                </TableCell>
                <TableCell className="align-top">
                  <div className="flex flex-col gap-1">
                    <span className="font-medium">{row.name || "—"}</span>
                    {compact ? (
                      <span className="text-xs text-text-2">
                        {[chartTypeLabel(row.type), row.parent ? `Under ${row.parent}` : null]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                    ) : null}
                    {row.messages.map((message) => (
                      <span
                        key={message}
                        className={row.action === "invalid" ? "text-danger" : "text-text-2"}
                      >
                        {message}
                      </span>
                    ))}
                    {fromFile && row.action === "invalid" ? (
                      <span className="text-xs text-text-3">{`Row ${row.row}`}</span>
                    ) : null}
                    {compact ? (
                      <span>
                        <Outcome row={row} />
                      </span>
                    ) : null}
                  </div>
                </TableCell>
                {compact ? null : (
                  <>
                    <TableCell className="align-top">{chartTypeLabel(row.type)}</TableCell>
                    <TableCell className="align-top tabular-nums">{row.parent ?? "—"}</TableCell>
                    <TableCell className="align-top">
                      <Outcome row={row} />
                    </TableCell>
                  </>
                )}
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </TabsContent>
    </Tabs>
  );
}
