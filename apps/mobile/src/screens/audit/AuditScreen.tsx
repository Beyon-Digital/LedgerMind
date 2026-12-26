import React, { useState } from "react";
import { Pressable, View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  Kv,
  ListRow,
  NText,
  TextField,
  useTheme,
  NIcon,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDateTime,
  getCommandReceipt,
  listApprovals,
  listCommandAudit,
  listCommandEffects,
  listControlFindings,
  listDeadLetters,
  listPolicyDecisions,
  listWorkItems,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";
import { stateIcon } from "../../lib/row-icons";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(
    v.trim(),
  );

type Tab = "approvals" | "work" | "decisions" | "jobs" | "controls" | "command";
const TABS: { value: Tab; label: string; icon: IconName }[] = [
  { value: "approvals", label: "Approvals", icon: "check" },
  { value: "work", label: "Work", icon: "tasks" },
  { value: "decisions", label: "Decisions", icon: "shield" },
  { value: "jobs", label: "Jobs", icon: "refresh" },
  { value: "controls", label: "Controls", icon: "audit" },
  { value: "command", label: "Command", icon: "search" },
];

/** `screen.audit` — the auditor workspace: a read-only provenance
 * explorer over `commands/*`, `workflow/*` and `jobs/*` reads, plus a
 * command-id inspector that stitches receipt + audit trail + effects. */
export function AuditScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [tab, setTab] = useState<Tab>("approvals");
  const [cmdInput, setCmdInput] = useState("");
  const [commandId, setCommandId] = useState<string | null>(null);

  const approvals = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "approvals"],
    staleTime: stale.feed,
    enabled: tab === "approvals",
    queryFn: ({ signal }) => listApprovals(null, 50, { signal }),
  });
  const workItems = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "work-items"],
    staleTime: stale.feed,
    enabled: tab === "work",
    queryFn: ({ signal }) => listWorkItems({ limit: 50 }, { signal }),
  });
  const decisions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "policy-decisions"],
    staleTime: stale.feed,
    enabled: tab === "decisions",
    queryFn: ({ signal }) => listPolicyDecisions(50, { signal }),
  });
  const deadLetters = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "dead-letters"],
    staleTime: stale.feed,
    enabled: tab === "jobs",
    queryFn: ({ signal }) => listDeadLetters(50, { signal }),
  });
  const findings = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "control-findings"],
    staleTime: stale.feed,
    enabled: tab === "controls",
    queryFn: ({ signal }) => listControlFindings({ limit: 50 }, { signal }),
  });
  const receipt = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "receipt", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) => getCommandReceipt(commandId as string, { signal }),
  });
  const audit = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "command-audit", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) => listCommandAudit(commandId as string, { signal }),
  });
  const effects = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "command-effects", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) =>
      listCommandEffects(commandId as string, { signal }),
  });
  const r = receipt.data;

  return (
    <ScreenShell route="/audit" title="Audit log">
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
        {TABS.map((t) => (
          <Pressable
            key={t.value}
            accessibilityRole="tab"
            accessibilityState={{ selected: tab === t.value }}
            onPress={() => setTab(t.value)}
            style={{
              flexDirection: "row",
              alignItems: "center",
              gap: 6,
              paddingHorizontal: 12,
              paddingVertical: 8,
              borderRadius: 999,
              borderWidth: 2,
              borderColor:
                tab === t.value ? colors.accentStrong : "transparent",
              backgroundColor:
                tab === t.value ? colors.accentSubtle : colors.surfaceSecondary,
            }}
          >
            <NIcon
              name={t.icon}
              size={14}
              color={
                tab === t.value ? colors.accentStrong : colors.textTertiary
              }
            />
            <NText
              variant="label"
              color={
                tab === t.value ? colors.accentStrong : colors.textTertiary
              }
            >
              {t.label}
            </NText>
          </Pressable>
        ))}
      </View>

      {tab === "approvals" ? (
        <DataCard
          icon="check"
          title="Approvals"
          subtitle="Every approval decision — the audit trail's first stop."
          loading={approvals.isLoading}
          error={
            approvals.error ? { message: queryError(approvals.error) } : null
          }
          onRetry={() => void approvals.refetch()}
          empty={{
            title: "No approvals",
            body: "Nothing has needed a decision yet.",
          }}
        >
          {(approvals.data?.items ?? []).map((a) => (
            <ListRow
              key={a.approval_id}
              icon={stateIcon(statusTone(a.state))}
              title={a.operation}
              subtitle={`${pick(a.source_kind)} ${shortId(a.source_id)} · ${fmtDateTime(a.created_at)}`}
              status={{ label: titleCase(a.state), tone: statusTone(a.state) }}
              onPress={() => {
                if (a.consumed_command_id && isUuid(a.consumed_command_id)) {
                  setCommandId(a.consumed_command_id);
                  setCmdInput(a.consumed_command_id);
                  setTab("command");
                }
              }}
            />
          ))}
        </DataCard>
      ) : null}

      {tab === "work" ? (
        <DataCard
          icon="tasks"
          title="Follow-ups"
          loading={workItems.isLoading}
          error={
            workItems.error ? { message: queryError(workItems.error) } : null
          }
          onRetry={() => void workItems.refetch()}
          empty={{ title: "No follow-ups", body: "Nothing is queued." }}
        >
          {(workItems.data?.items ?? []).map((w) => (
            <ListRow
              key={w.work_item_id}
              icon={stateIcon(statusTone(w.status))}
              title={w.title_key}
              subtitle={`${titleCase(w.queue)} · due ${fmtDateTime(w.due_at)}`}
              status={{
                label: titleCase(w.status),
                tone: statusTone(w.status),
              }}
            />
          ))}
        </DataCard>
      ) : null}

      {tab === "decisions" ? (
        <DataCard
          icon="shield"
          title="Policy decisions"
          loading={decisions.isLoading}
          error={
            decisions.error ? { message: queryError(decisions.error) } : null
          }
          onRetry={() => void decisions.refetch()}
          empty={{
            title: "No decisions",
            body: "No policy decisions recorded yet.",
          }}
        >
          {(decisions.data?.items ?? []).map((d) => (
            <ListRow
              key={d.decision_id}
              icon={stateIcon(statusTone(d.outcome))}
              title={d.command_type}
              subtitle={`${titleCase(d.outcome)} · ${fmtDateTime(d.created_at)}`}
              status={{
                label: titleCase(d.outcome),
                tone: statusTone(d.outcome),
              }}
              onPress={() => {
                if (d.command_id && isUuid(d.command_id)) {
                  setCommandId(d.command_id);
                  setCmdInput(d.command_id);
                  setTab("command");
                }
              }}
            />
          ))}
        </DataCard>
      ) : null}

      {tab === "jobs" ? (
        <DataCard
          icon="refresh"
          title="Failed deliveries"
          subtitle="Need an operator."
          loading={deadLetters.isLoading}
          error={
            deadLetters.error
              ? { message: queryError(deadLetters.error) }
              : null
          }
          onRetry={() => void deadLetters.refetch()}
          empty={{
            title: "No failed deliveries",
            body: "Every job delivered or resolved.",
          }}
        >
          {(deadLetters.data?.items ?? []).map((j) => (
            <ListRow
              key={j.dead_letter_id}
              icon={j.resolution ? "success" : "warning"}
              title={j.reason_code}
              subtitle={`${j.source_kind} ${shortId(j.source_id)} · ${fmtDateTime(j.recorded_at)}`}
              status={{
                label: pick(j.resolution ?? "open"),
                tone: j.resolution ? "success" : "danger",
              }}
            />
          ))}
        </DataCard>
      ) : null}

      {tab === "controls" ? (
        <DataCard
          icon="audit"
          title="Control findings"
          loading={findings.isLoading}
          error={
            findings.error ? { message: queryError(findings.error) } : null
          }
          onRetry={() => void findings.refetch()}
          empty={{
            title: "No findings",
            body: "No control findings are open.",
          }}
        >
          {(findings.data?.items ?? []).map((f) => (
            <ListRow
              key={f.finding_id ?? f.control_key ?? "finding"}
              icon={stateIcon(statusTone(f.state))}
              title={pick(f.control_key)}
              subtitle={`${titleCase(f.severity)} · ${fmtDateTime(f.opened_at)}`}
              status={{ label: titleCase(f.state), tone: statusTone(f.state) }}
            />
          ))}
        </DataCard>
      ) : null}

      {tab === "command" ? (
        <>
          <CardShell
            icon="search"
            title="Inspect a command"
            subtitle="Receipt, audit trail and effects for one command id."
          >
            <View>
              <TextField
                accessibilityLabel="Command id"
                value={cmdInput}
                onChangeText={(v) => {
                  setCmdInput(v);
                  if (isUuid(v)) setCommandId(v.trim());
                }}
                placeholder="Command id (UUID)…"
                autoCapitalize="none"
              />
            </View>
          </CardShell>
          {r ? (
            <CardShell
              icon="document"
              title={r.operation}
              subtitle={`${titleCase(r.state)} · ${fmtDateTime(r.created_at)}`}
            >
              <Kv label="Command" value={r.command_id} />
              <Kv label="State" value={titleCase(r.state)} />
              <Kv
                label="Principal"
                value={`${r.principal_kind} ${shortId(r.principal_id)}`}
              />
              <Kv label="Book" value={shortId(r.book_id)} />
              <Kv label="Idempotency" value={r.idempotency_key} />
              <Kv label="Completed" value={fmtDateTime(r.completed_at)} />
              {r.error_code ? (
                <Kv
                  label="Error"
                  value={`${r.error_code}: ${pick(r.error_reason)}`}
                />
              ) : null}
            </CardShell>
          ) : commandId ? (
            <DataCard
              icon="receipt"
              title="Receipt"
              loading={receipt.isLoading}
              error={
                receipt.error ? { message: queryError(receipt.error) } : null
              }
              onRetry={() => void receipt.refetch()}
              empty={{
                title: "No receipt",
                body: "This command id has no recorded receipt.",
              }}
            >
              {null}
            </DataCard>
          ) : null}
          {commandId ? (
            <>
              <DataCard
                icon="audit"
                title="Audit trail"
                loading={audit.isLoading}
                error={
                  audit.error ? { message: queryError(audit.error) } : null
                }
                onRetry={() => void audit.refetch()}
                empty={{
                  title: "No audit events",
                  body: "Nothing recorded for this command.",
                }}
              >
                {(audit.data?.items ?? []).map((a) => (
                  <ListRow
                    key={a.audit_id}
                    icon="audit"
                    title={`${titleCase(a.phase)} — ${a.operation}`}
                    subtitle={`${titleCase(a.outcome)} · ${fmtDateTime(a.recorded_at)}`}
                    status={{
                      label: titleCase(a.outcome),
                      tone: a.outcome === "FAILED" ? "danger" : "neutral",
                    }}
                  />
                ))}
              </DataCard>
              <DataCard
                icon="arrow"
                title="Effects"
                loading={effects.isLoading}
                error={
                  effects.error ? { message: queryError(effects.error) } : null
                }
                onRetry={() => void effects.refetch()}
                empty={{
                  title: "No effects",
                  body: "This command produced no recorded effects.",
                }}
              >
                {(effects.data?.items ?? []).map((e) => (
                  <ListRow
                    key={e.effect_id}
                    icon="arrow"
                    title={titleCase(e.effect_kind)}
                    subtitle={`${e.effect_key} · ${shortId(e.target)}`}
                    status={{
                      label: titleCase(e.outcome),
                      tone: e.outcome === "FAILED" ? "danger" : "neutral",
                    }}
                  />
                ))}
              </DataCard>
            </>
          ) : null}
        </>
      ) : null}
    </ScreenShell>
  );
}
