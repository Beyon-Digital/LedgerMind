//! screen.bank-match (decision) — "Match a bank transfer".
//!
//! Two entry shapes share the screen:
//!   `?match=<id>` — decide one match: Confirm + record (`recon.match.confirm`
//!   then `recon.match.commit`), or reject it (`recon.match.reject` + reason).
//!   `?session=<id>&line=<bank_line_id>` — a pending line: see the session's
//!   open matches that cover it, or park/ignore the line with a reason.
//!
//! Reject/park/ignore reasons go through verbatim; a committed match hands
//! off to `screen.bank-matched`.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Divider,
  EmptyState,
  FormField,
  Kv,
  MoneyText,
  PageHeader,
  RecordRow,
  RowSkeleton,
  Text,
  TextField,
} from "@finops/ui";

import { useCopilotRecord } from "../../app/copilot-context";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import { commandErrorText, runV2Command } from "../payments/paymentsLib";
import {
  fetchBankLine,
  fetchMatch,
  fetchSession,
  matchAllocations,
  matchCommitPayload,
  matchConfirmPayload,
  matchLeftLines,
  matchNeedsDecision,
  matchRejectPayload,
  lineIgnorePayload,
  lineParkPayload,
  rightAllocations,
  sessionMatches,
  type ReconMatch,
} from "./bankingLib";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

function matchTitle(m: ReconMatch): string {
  const left = matchAllocations(m).filter((a) => a.side === "left").length;
  const right = rightAllocations(m).length;
  const rule = m.rule.toLowerCase().replace(/_/g, " ");
  return `${rule} — ${left} bank line${left === 1 ? "" : "s"} ↔ ${right} record${right === 1 ? "" : "s"}`;
}

/** `?match=` — the decision on one proposed/confirmed match. */
function MatchDecision({ matchId }: { matchId: string }): React.JSX.Element {
  const qc = useQueryClient();
  const [reason, setReason] = useState("");
  const [rejecting, setRejecting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const matchQ = useQuery({
    queryKey: workspaceKeys.reconMatch(matchId),
    queryFn: ({ signal }) => fetchMatch(matchId, { signal }),
    staleTime: stale.feed,
  });
  const leftQ = useQuery({
    queryKey: [...workspaceKeys.reconMatch(matchId), "left"],
    queryFn: ({ signal }) => matchLeftLines(matchId, { signal }),
    enabled: !!matchQ.data,
    staleTime: stale.feed,
  });

  const invalidate = async (sessionId?: string) => {
    const tasks = [
      qc.invalidateQueries({ queryKey: workspaceKeys.reconMatch(matchId) }),
      qc.invalidateQueries({ queryKey: workspaceKeys.banking() }),
    ];
    if (sessionId)
      tasks.push(qc.invalidateQueries({ queryKey: workspaceKeys.reconSession(sessionId) }));
    await Promise.all(tasks);
  };

  const decide = useMutation({
    mutationFn: async (op: "confirm_commit" | "reject") => {
      const m = matchQ.data!;
      if (op === "reject") {
        return { kind: "reject" as const };
      }
      // Confirm, then commit — two bounded commands, never one silent write.
      const confirmed = await runV2Command(
        "recon.match.confirm",
        matchConfirmPayload(matchId, m.row_version),
        { back: `/app/money/bank/match?match=${matchId}` },
      );
      const v =
        typeof (confirmed.result as { row_version?: unknown }).row_version === "number"
          ? (confirmed.result as { row_version: number }).row_version
          : null;
      const committed = await runV2Command("recon.match.commit", matchCommitPayload(matchId, v), {
        back: `/app/money/bank/match?match=${matchId}`,
      });
      return { kind: "commit" as const, out: committed };
    },
    onSuccess: async (res, op) => {
      setError(null);
      await invalidate(matchQ.data?.session_id);
      if (op === "confirm_commit") navigate(`/app/money/bank/matched?match=${matchId}`);
      else navigate(`/app/money/bank?session=${matchQ.data?.session_id ?? ""}`);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  const reject = useMutation({
    mutationFn: async () =>
      runV2Command("recon.match.reject", matchRejectPayload(matchId, reason.trim() || null), {
        back: `/app/money/bank/match?match=${matchId}`,
      }),
    onSuccess: async () => {
      await invalidate(matchQ.data?.session_id);
      navigate(`/app/money/bank?session=${matchQ.data?.session_id ?? ""}`);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  const m = matchQ.data;
  if (matchQ.error) return <ErrorState error={matchQ.error} onRetry={() => matchQ.refetch()} />;
  if (matchQ.isLoading || !m) {
    return (
      <Card>
        <RowSkeleton />
      </Card>
    );
  }

  const left = matchAllocations(m).filter((a) => a.side === "left");
  const right = rightAllocations(m);
  const open = matchNeedsDecision(m.state);
  const lines = leftQ.data ?? [];

  return (
    <DecisionScaffold
      title={matchTitle(m)}
      body={
        open
          ? "Confirming writes the match to the ledger — the line stops counting as unexplained."
          : `This match is ${m.state.toLowerCase()}.`
      }
      status={m.state}
      statusTone={open ? "accent" : m.state === "COMMITTED" ? "success" : "neutral"}
      notice={error ? { tone: "danger", title: "Not recorded", body: error } : null}
      actions={[
        {
          label: "Back",
          onPress: () => navigate(`/app/money/bank?session=${m.session_id}`),
          variant: "ghost",
        },
        {
          label: rejecting ? "Confirm rejection" : "Reject match",
          onPress: () => (rejecting ? reject.mutate() : setRejecting(true)),
          variant: "danger",
          disabled: !open || decide.isPending || reject.isPending,
          loading: reject.isPending,
        },
        {
          label: "Confirm & record match",
          onPress: () => decide.mutate("confirm_commit"),
          variant: "primary",
          disabled: !open || decide.isPending || reject.isPending,
          loading: decide.isPending,
        },
      ]}
    >
      <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
        <DecisionKv
          label="Difference"
          value={
            <MoneyText amount={m.difference} currency={left[0]?.currency ?? ""} variant="strong" />
          }
        />
        <DecisionKv label="Rule" value={m.rule} />
        <DecisionKv label="Policy" value={`${m.policy_id} / ${m.policy_version}`} />
      </div>

      <Divider style={{ margin: "14px 0" }} />
      <Text variant="small" color="tertiary" style={{ display: "block", marginBottom: 6 }}>
        Bank lines
      </Text>
      {lines.length
        ? lines.map((l) => (
            <RecordRow
              key={l.bank_line_id}
              icon="bank"
              title={l.description ?? l.payee ?? l.reference ?? "Bank line"}
              subtitle={`${l.booking_date} · ${l.direction.toLowerCase()}`}
              trailingTop={
                <MoneyText amount={l.amount} currency={l.currency} variant="smallMedium" />
              }
            />
          ))
        : left.map((a) => (
            <Kv
              key={a.id}
              label="Bank line"
              value={
                <Text variant="small" color="primary" className="fu-mono">
                  {a.id.slice(0, 12)}… · {a.amount} {a.currency}
                </Text>
              }
            />
          ))}

      <Divider style={{ margin: "14px 0" }} />
      <Text variant="small" color="tertiary" style={{ display: "block", marginBottom: 6 }}>
        Ledger records
      </Text>
      {right.map((a) => (
        <Kv
          key={`${a.kind}:${a.id}`}
          label={
            a.kind === "open_item"
              ? "Open item"
              : a.kind === "book.journal_line"
                ? "Journal line"
                : a.kind
          }
          value={
            <Text variant="small" color="primary" className="fu-mono">
              {a.id.slice(0, 12)}…
            </Text>
          }
        />
      ))}

      {rejecting ? (
        <FormField label="Reason" hint="Recorded on the match." style={{ marginTop: 12 }}>
          <TextField
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            placeholder="Why doesn't this match?"
            aria-label="Reject reason"
          />
        </FormField>
      ) : null}
    </DecisionScaffold>
  );
}

/** `?session=&line=` — a pending bank line: the session's open matches that
 * cover it, plus the park/ignore dispositions. */
function LineDecision({
  sessionId,
  lineId,
}: {
  sessionId: string;
  lineId: string;
}): React.JSX.Element {
  const qc = useQueryClient();
  const [disposition, setDisposition] = useState<"park" | "ignore" | null>(null);
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);

  const session = useQuery({
    queryKey: workspaceKeys.reconSession(sessionId),
    queryFn: ({ signal }) => fetchSession(sessionId, { signal }),
    staleTime: stale.feed,
  });
  const line = useQuery({
    queryKey: workspaceKeys.bankLine(lineId),
    queryFn: ({ signal }) => fetchBankLine(lineId, { signal }),
    staleTime: stale.feed,
  });
  const matches = useQuery({
    queryKey: workspaceKeys.reconMatches(sessionId, "open"),
    queryFn: ({ signal }) => sessionMatches(sessionId, null, { signal }),
    enabled: !!session.data,
    staleTime: stale.feed,
  });

  const invalidate = async () => {
    await Promise.all([
      qc.invalidateQueries({ queryKey: workspaceKeys.reconLines(sessionId) }),
      qc.invalidateQueries({ queryKey: workspaceKeys.reconSession(sessionId) }),
      qc.invalidateQueries({ queryKey: workspaceKeys.banking() }),
    ]);
  };

  const park = useMutation({
    mutationFn: () =>
      runV2Command("recon.line.park", lineParkPayload(sessionId, lineId, reason.trim() || null), {
        back: `/app/money/bank/match?session=${sessionId}&line=${lineId}`,
      }),
    onSuccess: async () => {
      await invalidate();
      navigate(`/app/money/bank?session=${sessionId}`);
    },
    onError: (e) => setError(commandErrorText(e)),
  });
  const ignore = useMutation({
    mutationFn: () =>
      runV2Command("recon.line.ignore", lineIgnorePayload(sessionId, lineId, reason.trim()), {
        back: `/app/money/bank/match?session=${sessionId}&line=${lineId}`,
      }),
    onSuccess: async () => {
      await invalidate();
      navigate(`/app/money/bank?session=${sessionId}`);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  const covering = (matches.data?.items ?? []).filter((m) =>
    matchAllocations(m).some((a) => a.side === "left" && a.id === lineId),
  );
  const l = line.data;
  // Copilot can be asked about this bank line once it has loaded (requirement 7.3).
  useCopilotRecord(
    l
      ? {
          kind: "bank_line",
          id: lineId,
          label: `${l.description ?? l.payee ?? l.reference ?? "Bank line"}, ${l.booking_date}`,
        }
      : null,
  );

  return (
    <DecisionScaffold
      title="Unmatched bank line"
      body="Pick a suggested match, park this line for later, or ignore it with a reason."
      status="Pending"
      statusTone="warning"
      notice={error ? { tone: "danger", title: "Not recorded", body: error } : null}
      actions={[
        {
          label: "Back",
          onPress: () => navigate(`/app/money/bank?session=${sessionId}`),
          variant: "ghost",
        },
        {
          label: disposition === "park" ? "Confirm park" : "Park for review",
          onPress: () => (disposition === "park" ? park.mutate() : setDisposition("park")),
          variant: "secondary",
          disabled: park.isPending || ignore.isPending,
          loading: park.isPending,
        },
        {
          label: disposition === "ignore" ? "Confirm ignore" : "Ignore line",
          onPress: () => (disposition === "ignore" ? ignore.mutate() : setDisposition("ignore")),
          variant: "danger",
          disabled:
            park.isPending || ignore.isPending || (disposition === "ignore" && !reason.trim()),
          loading: ignore.isPending,
        },
      ]}
    >
      {line.isLoading ? <RowSkeleton /> : null}
      {line.error ? <ErrorState error={line.error} onRetry={() => line.refetch()} /> : null}
      {l ? (
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
          <DecisionKv
            label="Amount"
            value={<MoneyText amount={l.amount} currency={l.currency} variant="strong" />}
          />
          <DecisionKv label="Booking date" value={l.booking_date} />
          <DecisionKv label="Direction" value={l.direction.toLowerCase()} />
          <DecisionKv label="Description" value={l.description ?? l.payee ?? l.reference ?? "—"} />
        </div>
      ) : null}

      {covering.length ? (
        <>
          <Divider style={{ margin: "14px 0" }} />
          <Text variant="small" color="tertiary" style={{ display: "block", marginBottom: 6 }}>
            Suggested matches covering this line
          </Text>
          {covering.map((m) => (
            <RecordRow
              key={m.match_id}
              icon="check"
              title={matchTitle(m)}
              subtitle={`diff ${m.difference}`}
              status={{
                label: m.state === "CONFIRMED" ? "Confirmed" : "Suggested",
                tone: "accent",
              }}
              onClick={() => navigate(`/app/money/bank/match?match=${m.match_id}`)}
            />
          ))}
        </>
      ) : null}

      {disposition ? (
        <FormField
          label={disposition === "ignore" ? "Reason (required)" : "Reason"}
          hint={
            disposition === "park"
              ? "Parked lines become work items for review."
              : "Ignored lines close the balance without a ledger entry."
          }
          style={{ marginTop: 12 }}
        >
          <TextField
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            aria-label="Disposition reason"
          />
        </FormField>
      ) : null}
    </DecisionScaffold>
  );
}

export function BankMatchPage(): React.JSX.Element {
  const p = params();
  const matchId = p.get("match");
  const sessionId = p.get("session");
  const lineId = p.get("line");

  return (
    <div className="lm-page">
      <PageHeader
        title="Match a bank transfer"
        subtitle="Match imported bank lines to the ledger — the statement explains itself."
      />
      {matchId ? (
        <MatchDecision matchId={matchId} />
      ) : sessionId && lineId ? (
        <LineDecision sessionId={sessionId} lineId={lineId} />
      ) : (
        <Card>
          <EmptyState
            icon="bank"
            title="Nothing to match"
            body="Open a session from Bank activity and pick a pending line or a suggested match."
            action={
              <Button size="sm" onClick={() => navigate("/app/money/bank")}>
                Open bank activity
              </Button>
            }
          />
        </Card>
      )}
    </div>
  );
}
