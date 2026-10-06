//! `screen.audit` (expert-workbench) — the read-only provenance explorer:
//! workflow approvals/work-items/decisions, dead-letter jobs, control
//! definitions/findings, plus a command inspector that pulls a command's
//! receipt + audit events + effects by id (the trail auditors actually
//! follow). No mutations — auditors read.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, CardShell, Select, TextField } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  ScopeTabs,
  TableCard,
  Workbench,
  fmtDateTime,
  pick,
  refLabel,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import {
  getCommandReceipt,
  listApprovals,
  listCommandAudit,
  listCommandEffects,
  listControlDefinitions,
  listControlFindings,
  listDeadLetters,
  listPolicyDecisions,
  listWorkItems,
  type ApprovalRow,
  type AuditEventRow,
  type CommandEffectRow,
  type ControlDefinitionRow,
  type ControlFindingRow,
  type DeadLetterRow,
  type PolicyDecisionRow,
  type WorkItemRow,
} from "../../lib/workbench";

type AuditTab = "approvals" | "work" | "decisions" | "jobs" | "controls" | "command";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(v);

export function AuditPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [tab, setTab] = useState<AuditTab>("approvals");
  const [commandId, setCommandId] = useState("");
  const [approvalState, setApprovalState] = useState("");
  const [workStatus, setWorkStatus] = useState("");

  const approvals = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "approvals", approvalState],
    staleTime: stale.feed,
    enabled: tab === "approvals",
    queryFn: ({ signal }) => listApprovals(approvalState || null, 100, { signal }),
  });
  const workItems = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "work-items", workStatus],
    staleTime: stale.feed,
    enabled: tab === "work",
    queryFn: ({ signal }) =>
      listWorkItems({ status: workStatus || undefined, limit: 100 }, { signal }),
  });
  const decisions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "decisions"],
    staleTime: stale.feed,
    enabled: tab === "decisions",
    queryFn: ({ signal }) => listPolicyDecisions(100, { signal }),
  });
  const deadLetters = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "dead-letters"],
    staleTime: stale.feed,
    enabled: tab === "jobs",
    queryFn: ({ signal }) => listDeadLetters(100, { signal }),
  });
  const definitions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "control-definitions"],
    staleTime: stale.accounts,
    enabled: tab === "controls",
    queryFn: ({ signal }) => listControlDefinitions({ signal }),
  });
  const findings = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "control-findings"],
    staleTime: stale.feed,
    enabled: tab === "controls",
    queryFn: ({ signal }) => listControlFindings({ limit: 100 }, { signal }),
  });

  const commandQueryId = isUuid(commandId) ? commandId : null;
  const receipt = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "receipt", commandQueryId],
    staleTime: stale.accounts,
    enabled: tab === "command" && commandQueryId != null,
    queryFn: ({ signal }) => getCommandReceipt(commandQueryId as string, { signal }),
  });
  const auditEvents = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "events", commandQueryId],
    staleTime: stale.accounts,
    enabled: tab === "command" && commandQueryId != null,
    queryFn: ({ signal }) => listCommandAudit(commandQueryId as string, { signal }),
  });
  const effects = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "effects", commandQueryId],
    staleTime: stale.accounts,
    enabled: tab === "command" && commandQueryId != null,
    queryFn: ({ signal }) => listCommandEffects(commandQueryId as string, { signal }),
  });

  return (
    <Workbench
      title="Auditor workspace"
      subtitle="Approvals, work items, policy decisions and command trails — read-only."
      scope={
        <ScopeTabs<AuditTab>
          value={tab}
          onChange={setTab}
          options={[
            { value: "approvals", label: "Approvals" },
            { value: "work", label: "Work items" },
            { value: "decisions", label: "Decisions" },
            { value: "jobs", label: "Jobs" },
            { value: "controls", label: "Controls" },
            { value: "command", label: "Command trail" },
          ]}
        />
      }
    >
      {tab === "approvals" ? (
        <TableCard<ApprovalRow>
          title="Approvals"
          subtitle="Requested and decided command approvals."
          columns={[
            { label: "Operation", width: "1.6fr", render: (a) => a.operation },
            { label: "Requester", width: "1fr", render: (a) => refLabel(a.requester) },
            {
              label: "State",
              width: "100px",
              render: (a) => <Badge tone={statusTone(a.state)}>{titleCase(a.state)}</Badge>,
            },
            {
              label: "Amount",
              width: "120px",
              align: "right",
              render: (a) => (a.amount ? a.amount : "—"),
            },
            { label: "Requested", width: "140px", render: (a) => fmtDateTime(a.created_at) },
            { label: "Approval", width: "80px", render: (a) => shortId(a.approval_id) },
          ]}
          rows={approvals.data?.items ?? []}
          getKey={(a) => a.approval_id}
          onRowClick={(a) => {
            if (a.consumed_command_id) {
              setCommandId(a.consumed_command_id);
              setTab("command");
            }
          }}
          filter={{
            extra: (
              <Select
                size="md"
                value={approvalState}
                onChange={(e) => setApprovalState(e.currentTarget.value)}
                aria-label="Approval state"
              >
                <option value="">All states</option>
                <option value="requested">Requested</option>
                <option value="approved">Approved</option>
                <option value="rejected">Rejected</option>
                <option value="expired">Expired</option>
                <option value="revoked">Revoked</option>
              </Select>
            ),
          }}
          loading={approvals.isLoading}
          error={approvals.error ? queryError(approvals.error) : null}
          onRetry={() => void approvals.refetch()}
          emptyTitle="No approvals"
          emptyBody="No command approvals match this filter."
        />
      ) : null}

      {tab === "work" ? (
        <TableCard<WorkItemRow>
          title="Work items"
          subtitle="Queued review and control tasks."
          columns={[
            { label: "Title", width: "2fr", render: (w) => titleCase(w.title_key) },
            { label: "Queue", width: "110px", render: (w) => w.queue },
            {
              label: "Status",
              width: "100px",
              render: (w) => <Badge tone={statusTone(w.status)}>{titleCase(w.status)}</Badge>,
            },
            { label: "Priority", width: "70px", align: "right", render: (w) => String(w.priority) },
            { label: "Due", width: "140px", render: (w) => fmtDateTime(w.due_at) },
            { label: "Type", width: "120px", render: (w) => titleCase(w.item_type) },
          ]}
          rows={workItems.data?.items ?? []}
          getKey={(w) => w.work_item_id}
          filter={{
            extra: (
              <Select
                size="md"
                value={workStatus}
                onChange={(e) => setWorkStatus(e.currentTarget.value)}
                aria-label="Work item status"
              >
                <option value="">All statuses</option>
                <option value="open">Open</option>
                <option value="in_progress">In progress</option>
                <option value="blocked">Blocked</option>
                <option value="resolved">Resolved</option>
              </Select>
            ),
          }}
          loading={workItems.isLoading}
          error={workItems.error ? queryError(workItems.error) : null}
          onRetry={() => void workItems.refetch()}
          emptyTitle="No work items"
          emptyBody="No queued work matches this filter."
        />
      ) : null}

      {tab === "decisions" ? (
        <TableCard<PolicyDecisionRow>
          title="Policy decisions"
          subtitle="Recorded policy outcomes per command."
          columns={[
            { label: "Command type", width: "1.4fr", render: (d) => d.command_type },
            {
              label: "Outcome",
              width: "100px",
              render: (d) => <Badge tone={statusTone(d.outcome)}>{titleCase(d.outcome)}</Badge>,
            },
            { label: "Principal", width: "1fr", render: (d) => refLabel(d.principal) },
            { label: "Target", width: "1.4fr", render: (d) => refLabel(d.target) },
            { label: "Decided", width: "140px", render: (d) => fmtDateTime(d.created_at) },
          ]}
          rows={decisions.data?.items ?? []}
          getKey={(d) => d.decision_id}
          onRowClick={(d) => {
            if (d.command_id) {
              setCommandId(d.command_id);
              setTab("command");
            }
          }}
          loading={decisions.isLoading}
          error={decisions.error ? queryError(decisions.error) : null}
          onRetry={() => void decisions.refetch()}
          emptyTitle="No decisions"
          emptyBody="No policy decisions have been recorded."
        />
      ) : null}

      {tab === "jobs" ? (
        <TableCard<DeadLetterRow>
          title="Dead letters"
          subtitle="Permanent job failures awaiting operator review."
          columns={[
            {
              label: "Source",
              width: "1.4fr",
              render: (d) => `${d.source_kind} · ${shortId(d.source_id)}`,
            },
            { label: "Reason", width: "1.4fr", render: (d) => titleCase(d.reason_code) },
            { label: "Recorded", width: "140px", render: (d) => fmtDateTime(d.recorded_at) },
            {
              label: "State",
              width: "100px",
              render: (d) => (
                <Badge tone={d.resolved_at ? "success" : "warning"}>
                  {d.resolved_at ? "Resolved" : "Open"}
                </Badge>
              ),
            },
          ]}
          rows={deadLetters.data?.items ?? []}
          getKey={(d) => d.dead_letter_id}
          loading={deadLetters.isLoading}
          error={deadLetters.error ? queryError(deadLetters.error) : null}
          onRetry={() => void deadLetters.refetch()}
          emptyTitle="No dead letters"
          emptyBody="No permanent job failures are open."
        />
      ) : null}

      {tab === "controls" ? (
        <>
          <TableCard<ControlDefinitionRow>
            title="Control definitions"
            subtitle="Enabled controls and their severity."
            columns={[
              { label: "Key", width: "1.2fr", render: (c) => c.control_key },
              { label: "Name", width: "1.6fr", render: (c) => c.name },
              { label: "Queue", width: "100px", render: (c) => c.queue },
              {
                label: "Severity",
                width: "90px",
                render: (c) => <Badge tone={statusTone(c.severity)}>{titleCase(c.severity)}</Badge>,
              },
              {
                label: "Enabled",
                width: "80px",
                render: (c) => (c.enabled ? "Yes" : "No"),
              },
            ]}
            rows={definitions.data?.items ?? []}
            getKey={(c) => c.control_id}
            loading={definitions.isLoading}
            error={definitions.error ? queryError(definitions.error) : null}
            onRetry={() => void definitions.refetch()}
            emptyTitle="No controls"
            emptyBody="No control definitions are registered."
          />
          <TableCard<ControlFindingRow>
            title="Findings"
            columns={[
              { label: "Control", width: "1.2fr", render: (f) => pick(f.control_key) },
              {
                label: "State",
                width: "100px",
                render: (f) => <Badge tone={statusTone(f.state)}>{titleCase(f.state)}</Badge>,
              },
              { label: "Summary", width: "2fr", render: (f) => pick(f.summary) },
              { label: "Opened", width: "140px", render: (f) => fmtDateTime(f.opened_at) },
            ]}
            rows={findings.data?.items ?? []}
            getKey={(f, i) => f.finding_id ?? i}
            loading={findings.isLoading}
            error={findings.error ? queryError(findings.error) : null}
            onRetry={() => void findings.refetch()}
            emptyTitle="No findings"
            emptyBody="No control findings are open."
          />
        </>
      ) : null}

      {tab === "command" ? (
        <>
          <CardShell
            title="Command trail"
            subtitle="Paste a command id to inspect its receipt, audit events and effects. Journals, approvals and decisions link here automatically."
          >
            <div style={{ padding: "4px 12px 14px" }}>
              <TextField
                value={commandId}
                onChange={(e) => setCommandId(e.currentTarget.value)}
                placeholder="Command id (UUID)…"
                aria-label="Command id"
              />
            </div>
          </CardShell>
          {commandQueryId ? (
            <>
              {receipt.data ? (
                <FactGrid
                  facts={[
                    { label: "Operation", value: receipt.data.operation },
                    {
                      label: "State",
                      value: (
                        <Badge tone={statusTone(receipt.data.state)}>
                          {titleCase(receipt.data.state)}
                        </Badge>
                      ),
                    },
                    { label: "Idempotency key", value: receipt.data.idempotency_key },
                    {
                      label: "Principal",
                      value: `${receipt.data.principal_kind} · ${shortId(receipt.data.principal_id)}`,
                    },
                    { label: "Channel", value: receipt.data.channel },
                    { label: "Created", value: fmtDateTime(receipt.data.created_at) },
                    { label: "Completed", value: fmtDateTime(receipt.data.completed_at) },
                    {
                      label: "Error",
                      value: pick(receipt.data.error_code, receipt.data.error_reason),
                    },
                  ]}
                />
              ) : null}
              <TableCard<AuditEventRow>
                title="Audit events"
                loading={receipt.isLoading || auditEvents.isLoading}
                error={
                  receipt.error || auditEvents.error
                    ? queryError(receipt.error ?? auditEvents.error)
                    : null
                }
                onRetry={() => {
                  void receipt.refetch();
                  void auditEvents.refetch();
                }}
                emptyTitle="No audit events"
                emptyBody="The kernel recorded no audit events for this command."
                columns={[
                  { label: "Phase", width: "110px", render: (a) => titleCase(a.phase) },
                  {
                    label: "Outcome",
                    width: "110px",
                    render: (a) => (
                      <Badge tone={statusTone(a.outcome)}>{titleCase(a.outcome)}</Badge>
                    ),
                  },
                  { label: "Recorded", width: "150px", render: (a) => fmtDateTime(a.recorded_at) },
                  { label: "Principal", width: "1fr", render: (a) => a.principal_kind },
                  { label: "Channel", width: "90px", render: (a) => a.channel },
                ]}
                rows={auditEvents.data?.items ?? []}
                getKey={(a) => a.audit_id}
              />
              <TableCard<CommandEffectRow>
                title="Effects"
                loading={effects.isLoading}
                error={effects.error ? queryError(effects.error) : null}
                onRetry={() => void effects.refetch()}
                emptyTitle="No effects"
                emptyBody="This command produced no recorded effects."
                columns={[
                  { label: "#", width: "40px", align: "right", render: (e) => String(e.ordinal) },
                  { label: "Kind", width: "1fr", render: (e) => titleCase(e.effect_kind) },
                  { label: "Key", width: "1.4fr", render: (e) => e.effect_key },
                  { label: "Target", width: "1.4fr", render: (e) => refLabel(e.target) },
                  {
                    label: "Outcome",
                    width: "100px",
                    render: (e) => (
                      <Badge tone={statusTone(e.outcome)}>{titleCase(e.outcome)}</Badge>
                    ),
                  },
                ]}
                rows={effects.data?.items ?? []}
                getKey={(e) => e.effect_id}
              />
            </>
          ) : null}
        </>
      ) : null}
    </Workbench>
  );
}
