//! `screen.audit` (expert-workbench) — the read-only audit log: one list with
//! a type filter (approvals, inbox items, policy decisions, failed jobs,
//! controls, findings) plus a lookup that pulls a command's receipt, audit
//! events and effects by id (the trail auditors actually follow). Technical ids
//! sit behind a row's details. No mutations — auditors read.
//!
//! `AuditLog` is the log without a page around it, so it can sit inside another
//! screen (a Settings tab); `AuditPage` is the standalone route.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, Select, TextField } from "@finops/ui";
import { Button, Dialog, DialogContent, Disclosure } from "@finops/ui/primitives";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  fmtDateTime,
  pick,
  refLabel,
  shortId,
  statusTone,
  titleCase,
  type FactItem,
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
  type WireRef,
  type WorkItemRow,
} from "../../lib/workbench";
import { formatAmount } from "@finops/api-client";

type LogType = "approvals" | "work" | "decisions" | "jobs" | "controls" | "findings" | "command";

const LOG_TYPES: ReadonlyArray<{ value: LogType; label: string }> = [
  { value: "approvals", label: "Approvals" },
  { value: "work", label: "Inbox items" },
  { value: "decisions", label: "Policy decisions" },
  { value: "jobs", label: "Failed jobs" },
  { value: "controls", label: "Controls" },
  { value: "findings", label: "Findings" },
  { value: "command", label: "Look up by ID" },
];

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(v);

/** Who a ref points at, without its id (the id is in the row's details). */
const refKind = (ref: string | WireRef): string =>
  typeof ref === "object" && ref?.kind ? titleCase(ref.kind) : refLabel(ref);

const refId = (ref: string | WireRef): string =>
  typeof ref === "object" ? pick(ref?.id, ref?.membership_id) : pick(ref);

interface RowDetail {
  title: string;
  facts: Array<{ label: string; value: string }>;
  commandId?: string | null;
}

const asFacts = (facts: RowDetail["facts"]): FactItem[] =>
  facts.map((f) => ({
    label: f.label,
    value: <span className="break-all text-sm text-text">{f.value}</span>,
  }));

export function AuditLog(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [type, setType] = useState<LogType>("approvals");
  const [commandId, setCommandId] = useState("");
  const [approvalState, setApprovalState] = useState("");
  const [workStatus, setWorkStatus] = useState("");
  const [detail, setDetail] = useState<RowDetail | null>(null);

  const approvals = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "approvals", approvalState],
    staleTime: stale.feed,
    enabled: type === "approvals",
    queryFn: ({ signal }) => listApprovals(approvalState || null, 100, { signal }),
  });
  const workItems = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "work-items", workStatus],
    staleTime: stale.feed,
    enabled: type === "work",
    queryFn: ({ signal }) =>
      listWorkItems({ status: workStatus || undefined, limit: 100 }, { signal }),
  });
  const decisions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "decisions"],
    staleTime: stale.feed,
    enabled: type === "decisions",
    queryFn: ({ signal }) => listPolicyDecisions(100, { signal }),
  });
  const deadLetters = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "dead-letters"],
    staleTime: stale.feed,
    enabled: type === "jobs",
    queryFn: ({ signal }) => listDeadLetters(100, { signal }),
  });
  const definitions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "control-definitions"],
    staleTime: stale.accounts,
    enabled: type === "controls",
    queryFn: ({ signal }) => listControlDefinitions({ signal }),
  });
  const findings = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "control-findings"],
    staleTime: stale.feed,
    enabled: type === "findings",
    queryFn: ({ signal }) => listControlFindings({ limit: 100 }, { signal }),
  });

  const commandQueryId = isUuid(commandId) ? commandId : null;
  const lookingUp = type === "command" && commandQueryId != null;
  const receipt = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "receipt", commandQueryId],
    staleTime: stale.accounts,
    enabled: lookingUp,
    queryFn: ({ signal }) => getCommandReceipt(commandQueryId as string, { signal }),
  });
  const auditEvents = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "events", commandQueryId],
    staleTime: stale.accounts,
    enabled: lookingUp,
    queryFn: ({ signal }) => listCommandAudit(commandQueryId as string, { signal }),
  });
  const effects = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "audit", "effects", commandQueryId],
    staleTime: stale.accounts,
    enabled: lookingUp,
    queryFn: ({ signal }) => listCommandEffects(commandQueryId as string, { signal }),
  });

  const openHistory = (id: string) => {
    setCommandId(id);
    setType("command");
    setDetail(null);
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Select
          size="md"
          value={type}
          onChange={(e) => setType(e.currentTarget.value as LogType)}
          aria-label="Type"
        >
          {LOG_TYPES.map((t) => (
            <option key={t.value} value={t.value}>
              {t.label}
            </option>
          ))}
        </Select>
        {type === "approvals" ? (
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
        ) : null}
        {type === "work" ? (
          <Select
            size="md"
            value={workStatus}
            onChange={(e) => setWorkStatus(e.currentTarget.value)}
            aria-label="Inbox item status"
          >
            <option value="">All statuses</option>
            <option value="open">Open</option>
            <option value="in_progress">In progress</option>
            <option value="blocked">Blocked</option>
            <option value="resolved">Resolved</option>
          </Select>
        ) : null}
        {type === "command" ? (
          <TextField
            value={commandId}
            onChange={(e) => setCommandId(e.currentTarget.value)}
            placeholder="Command ID (UUID)…"
            aria-label="Command ID"
          />
        ) : null}
      </div>

      {type === "approvals" ? (
        <TableCard<ApprovalRow>
          title="Approvals"
          columns={[
            { label: "Operation", width: "1.6fr", render: (a) => a.operation },
            { label: "Requester", width: "1fr", render: (a) => refKind(a.requester) },
            {
              label: "State",
              width: "100px",
              render: (a) => <Badge tone={statusTone(a.state)}>{titleCase(a.state)}</Badge>,
            },
            {
              label: "Amount",
              width: "120px",
              align: "right",
              render: (a) => (a.amount ? formatAmount(a.amount, a.currency) : "—"),
            },
            { label: "Requested", width: "140px", render: (a) => fmtDateTime(a.created_at) },
          ]}
          rows={approvals.data?.items ?? []}
          getKey={(a) => a.approval_id}
          onRowClick={(a) =>
            setDetail({
              title: a.operation,
              facts: [
                { label: "Approval ID", value: a.approval_id },
                { label: "Requester ID", value: refId(a.requester) },
                { label: "Command ID", value: pick(a.consumed_command_id) },
              ],
              commandId: a.consumed_command_id,
            })
          }
          loading={approvals.isLoading}
          error={approvals.error ? queryError(approvals.error) : null}
          onRetry={() => void approvals.refetch()}
          emptyTitle="No approvals"
          icon="check"
        />
      ) : null}

      {type === "work" ? (
        <TableCard<WorkItemRow>
          title="Inbox items"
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
          onRowClick={(w) =>
            setDetail({
              title: titleCase(w.title_key),
              facts: [
                { label: "Item ID", value: w.work_item_id },
                { label: "Source ID", value: pick(w.source_id) },
              ],
            })
          }
          loading={workItems.isLoading}
          error={workItems.error ? queryError(workItems.error) : null}
          onRetry={() => void workItems.refetch()}
          emptyTitle="No inbox items"
          icon="tasks"
        />
      ) : null}

      {type === "decisions" ? (
        <TableCard<PolicyDecisionRow>
          title="Policy decisions"
          columns={[
            { label: "Command type", width: "1.4fr", render: (d) => d.command_type },
            {
              label: "Outcome",
              width: "100px",
              render: (d) => <Badge tone={statusTone(d.outcome)}>{titleCase(d.outcome)}</Badge>,
            },
            { label: "Principal", width: "1fr", render: (d) => refKind(d.principal) },
            { label: "Target", width: "1fr", render: (d) => refKind(d.target) },
            { label: "Decided", width: "140px", render: (d) => fmtDateTime(d.created_at) },
          ]}
          rows={decisions.data?.items ?? []}
          getKey={(d) => d.decision_id}
          onRowClick={(d) =>
            setDetail({
              title: d.command_type,
              facts: [
                { label: "Decision ID", value: d.decision_id },
                { label: "Principal ID", value: refId(d.principal) },
                { label: "Target ID", value: refId(d.target) },
                { label: "Command ID", value: pick(d.command_id) },
              ],
              commandId: d.command_id,
            })
          }
          loading={decisions.isLoading}
          error={decisions.error ? queryError(decisions.error) : null}
          onRetry={() => void decisions.refetch()}
          emptyTitle="No decisions"
          icon="shield"
        />
      ) : null}

      {type === "jobs" ? (
        <TableCard<DeadLetterRow>
          title="Failed jobs"
          columns={[
            { label: "Source", width: "1fr", render: (d) => d.source_kind },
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
          onRowClick={(d) =>
            setDetail({
              title: titleCase(d.reason_code),
              facts: [
                { label: "Job ID", value: d.dead_letter_id },
                { label: "Source ID", value: d.source_id },
              ],
            })
          }
          loading={deadLetters.isLoading}
          error={deadLetters.error ? queryError(deadLetters.error) : null}
          onRetry={() => void deadLetters.refetch()}
          emptyTitle="No failed jobs"
          icon="warning"
        />
      ) : null}

      {type === "controls" ? (
        <TableCard<ControlDefinitionRow>
          title="Controls"
          columns={[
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
          onRowClick={(c) =>
            setDetail({
              title: c.name,
              facts: [
                { label: "Key", value: c.control_key },
                { label: "Control ID", value: c.control_id },
              ],
            })
          }
          loading={definitions.isLoading}
          error={definitions.error ? queryError(definitions.error) : null}
          onRetry={() => void definitions.refetch()}
          emptyTitle="No controls"
          icon="audit"
        />
      ) : null}

      {type === "findings" ? (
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
          onRowClick={(f) =>
            setDetail({
              title: pick(f.summary, f.control_key),
              facts: [
                { label: "Finding ID", value: pick(f.finding_id) },
                { label: "Subject ID", value: pick(f.subject_id) },
              ],
            })
          }
          loading={findings.isLoading}
          error={findings.error ? queryError(findings.error) : null}
          onRetry={() => void findings.refetch()}
          emptyTitle="No findings"
          icon="search"
        />
      ) : null}

      {lookingUp ? (
        <>
          {receipt.data ? (
            <>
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
                  { label: "Channel", value: receipt.data.channel },
                  { label: "Created", value: fmtDateTime(receipt.data.created_at) },
                  { label: "Completed", value: fmtDateTime(receipt.data.completed_at) },
                  {
                    label: "Error",
                    value: pick(receipt.data.error_code, receipt.data.error_reason),
                  },
                ]}
              />
              <Disclosure summary="IDs">
                <FactGrid
                  facts={asFacts([
                    { label: "Idempotency key", value: receipt.data.idempotency_key },
                    {
                      label: "Principal",
                      value: `${receipt.data.principal_kind} · ${shortId(receipt.data.principal_id)}`,
                    },
                  ])}
                />
              </Disclosure>
            </>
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
            icon="audit"
            columns={[
              { label: "Phase", width: "110px", render: (a) => titleCase(a.phase) },
              {
                label: "Outcome",
                width: "110px",
                render: (a) => <Badge tone={statusTone(a.outcome)}>{titleCase(a.outcome)}</Badge>,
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
            icon="automation"
            columns={[
              { label: "#", width: "40px", align: "right", render: (e) => String(e.ordinal) },
              { label: "Kind", width: "1fr", render: (e) => titleCase(e.effect_kind) },
              { label: "Key", width: "1.4fr", render: (e) => e.effect_key },
              { label: "Target", width: "1.4fr", render: (e) => refLabel(e.target) },
              {
                label: "Outcome",
                width: "100px",
                render: (e) => <Badge tone={statusTone(e.outcome)}>{titleCase(e.outcome)}</Badge>,
              },
            ]}
            rows={effects.data?.items ?? []}
            getKey={(e) => e.effect_id}
          />
        </>
      ) : null}

      <Dialog open={detail !== null} onOpenChange={(open) => !open && setDetail(null)}>
        {detail ? (
          <DialogContent
            title={detail.title}
            footer={
              detail.commandId ? (
                <Button variant="primary" onClick={() => openHistory(detail.commandId!)}>
                  View history
                </Button>
              ) : undefined
            }
          >
            <FactGrid facts={asFacts(detail.facts)} />
          </DialogContent>
        ) : null}
      </Dialog>
    </div>
  );
}

export function AuditPage(): React.JSX.Element {
  return (
    <Workbench title="Audit log">
      <AuditLog />
    </Workbench>
  );
}
