//! `screen.projects` (expert-workbench) — "Project profitability": a list of
//! projects (searchable, filterable by status) and, on click, the project's
//! detail. The person never types an id: the detail opens from the row.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { CardShell } from "@finops/ui";
import { Badge, Button, InlineError, Skeleton } from "@finops/ui/primitives";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { FactGrid, Workbench, fmtDate, fmtDateTime } from "../workbench/Workbench";
import { getProject } from "../../lib/workbench";
import type { ProjectRow } from "../suite/api";
import { ProjectsList, lifecycleLabel, lifecycleTone } from "./ProjectsList";

function ProjectDetail({
  row,
  onBack,
}: {
  row: ProjectRow;
  onBack: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const project = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "project", row.project_id],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getProject(row.project_id, { signal }),
  });
  const p = project.data;

  return (
    <div className="flex flex-col gap-4">
      <div>
        <Button variant="ghost" onClick={onBack}>
          All projects
        </Button>
      </div>
      {project.isPending ? (
        <div role="status" aria-label="Loading project" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      ) : project.isError ? (
        <InlineError
          message={`Couldn’t load this project. ${queryError(project.error)}`}
          action={
            <Button size="compact" onClick={() => void project.refetch()}>
              Try again
            </Button>
          }
        />
      ) : p ? (
        <CardShell
          title={`${p.code} — ${p.name}`}
          subtitle={`Status: ${lifecycleLabel(p.lifecycle)}`}
          aside={<Badge tone={lifecycleTone(p.lifecycle)}>{lifecycleLabel(p.lifecycle)}</Badge>}
        >
          <FactGrid
            facts={[
              { label: "Customer", value: row.customer_name ?? "—" },
              { label: "Currency", value: p.currency },
              { label: "Start", value: fmtDate(p.start_date) },
              { label: "End", value: fmtDate(p.end_date) },
              { label: "Privacy", value: p.privacy ? lifecycleLabel(p.privacy) : "—" },
              { label: "Created", value: fmtDateTime(p.created_at) },
            ]}
          />
        </CardShell>
      ) : null}
    </div>
  );
}

export function ProjectsPage(): React.JSX.Element {
  const [selected, setSelected] = useState<ProjectRow | null>(null);

  return (
    <Workbench
      title="Project profitability"
      subtitle="Every project with its customer, status and dates. Open one for its details."
    >
      {selected ? (
        <ProjectDetail row={selected} onBack={() => setSelected(null)} />
      ) : (
        <ProjectsList onOpen={setSelected} />
      )}
    </Workbench>
  );
}
