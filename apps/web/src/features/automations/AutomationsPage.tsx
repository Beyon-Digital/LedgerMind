//! `screen.automations` (expert-workbench) — "Review your automations":
//! the registered automation rules (copilot/list_automations), each
//! opening its detail card with recent jobs (copilot/automation_jobs) —
//! the review surface for automation policy. Above them, the triggers the AI
//! starts by itself (`TriggersPanel`) are turned on and paused.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, Button, Modal } from "@finops/ui";
import { listAutomations, type AutomationRead } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  fmtDateTime,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import { getAutomation, listAutomationJobs, type AutomationJobRow } from "../../lib/workbench";
import { TriggersPanel } from "./TriggersPanel";

function AutomationDetail({
  automationId,
  onClose,
}: {
  automationId: string;
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: [...workspaceKeys.automations(tenant), "detail", automationId],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getAutomation(automationId, { signal }),
  });
  const jobs = useQuery({
    queryKey: [...workspaceKeys.automations(tenant), "jobs", automationId],
    staleTime: stale.feed,
    queryFn: ({ signal }) => listAutomationJobs(automationId, { signal }),
  });
  const d = (detail.data ?? {}) as Record<string, unknown>;
  return (
    <Modal
      open
      title={typeof d.name === "string" ? d.name : "Automation"}
      description="Registered policy and recent runs."
      onClose={onClose}
      width={640}
    >
      {detail.data ? (
        <FactGrid
          facts={[
            { label: "Automation", value: automationId },
            {
              label: "State",
              value: (
                <Badge tone={statusTone(String(d.state ?? ""))}>
                  {titleCase(String(d.state ?? ""))}
                </Badge>
              ),
            },
            { label: "Schedule", value: pick(d.schedule_kind as string) },
            { label: "Approval mode", value: pick(d.approval_mode as string) },
            { label: "Profile", value: pick(d.profile_id as string) },
            { label: "Next due", value: fmtDateTime(d.next_due_at as string) },
            { label: "Runs", value: String(d.runs_count ?? "—") },
          ]}
        />
      ) : null}
      <TableCard<AutomationJobRow>
        title="Recent jobs"
        loading={detail.isLoading || jobs.isLoading}
        error={detail.error || jobs.error ? queryError(detail.error ?? jobs.error) : null}
        onRetry={() => {
          void detail.refetch();
          void jobs.refetch();
        }}
        emptyTitle="No jobs yet"
        emptyBody="This automation has not run any jobs."
        columns={[
          { label: "Job", width: "90px", render: (j) => shortId(j.job_id) },
          { label: "Kind", width: "1fr", render: (j) => pick(j.kind) },
          {
            label: "State",
            width: "100px",
            render: (j) => <Badge tone={statusTone(j.state)}>{titleCase(j.state)}</Badge>,
          },
          { label: "Scheduled", width: "140px", render: (j) => fmtDateTime(j.scheduled_for) },
          { label: "Finished", width: "140px", render: (j) => fmtDateTime(j.finished_at) },
        ]}
        rows={jobs.data?.items ?? []}
        getKey={(j, i) => j.job_id ?? i}
      />
    </Modal>
  );
}

export function AutomationsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [selected, setSelected] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const automations = useQuery({
    queryKey: workspaceKeys.automations(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listAutomations({ signal }),
  });
  const rows = (automations.data ?? []).filter(
    (a) =>
      !search.trim() ||
      `${a.name} ${a.schedule_kind} ${a.approval_mode} ${a.state}`
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
  );
  return (
    <Workbench
      title="Review your automations"
      subtitle="Rules, reminders and agent activity — review before they act."
      actions={
        <Button icon="sparkles" onClick={() => navigate("/app/ask")}>
          Ask LedgerMind
        </Button>
      }
    >
      <TriggersPanel />
      <TableCard<AutomationRead>
        title="Rules"
        columns={[
          { label: "Name", width: "2fr", render: (a) => a.name },
          { label: "Schedule", width: "1fr", render: (a) => titleCase(a.schedule_kind) },
          { label: "Approval", width: "1fr", render: (a) => titleCase(a.approval_mode) },
          {
            label: "State",
            width: "100px",
            render: (a) => <Badge tone={statusTone(a.state)}>{titleCase(a.state)}</Badge>,
          },
          { label: "Next due", width: "140px", render: (a) => fmtDateTime(a.next_due_at) },
          { label: "Runs", width: "60px", align: "right", render: (a) => String(a.runs_count) },
        ]}
        rows={rows}
        getKey={(a, i) => a.automation_id ?? i}
        onRowClick={(a) => a.automation_id && setSelected(a.automation_id)}
        filter={{ search, onSearchChange: setSearch, searchPlaceholder: "Search rules…" }}
        loading={automations.isLoading}
        error={automations.error ? queryError(automations.error) : null}
        onRetry={() => void automations.refetch()}
        emptyTitle="No automations yet"
        emptyBody="Ask LedgerMind to draft a rule — every automation it proposes lands here."
        emptyAction={
          <Button variant="secondary" onClick={() => navigate("/app/ask")}>
            Ask LedgerMind
          </Button>
        }
      />
      {selected ? (
        <AutomationDetail automationId={selected} onClose={() => setSelected(null)} />
      ) : null}
    </Workbench>
  );
}
