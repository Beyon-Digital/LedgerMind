//! screen.bank-match (native) — decide a match (confirm → commit / reject),
//! or dispose a pending line (set aside / exclude). Mirrors the web decision flow;
//! reasons render verbatim.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  FormField,
  Kv,
  ListRow,
  MoneyText,
  Notice,
  RowSkeleton,
  TextField,
  SectionTitle,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { usePrimaryBook } from "../../lib/finance";
import {
  commandErrorText,
  fetchBankLine,
  fetchMatch,
  matchAllocations,
  matchCommitPayload,
  matchConfirmPayload,
  matchNeedsDecision,
  matchRejectPayload,
  lineIgnorePayload,
  lineParkPayload,
  rightAllocations,
  runV2Command,
  sessionMatches,
} from "../../lib/payments";
import { AskCopilotButton } from "../../components/ask-copilot-button";
import { ScreenShell } from "../../components/shell";
import { formatMoney } from "@finops/api-client";

/** The kind of a reconciliation allocation that is an imported bank line. */
const BANK_LINE_KIND = "bank.statement_line";

function MatchDecision({ matchId }: { matchId: string }): React.JSX.Element {
  const router = useRouter();
  const qc = useQueryClient();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);

  const matchQ = useQuery({
    queryKey: workspaceKeys.reconMatch(matchId, tenant),
    queryFn: ({ signal }) => fetchMatch(matchId, { signal }),
    staleTime: stale.feed,
  });
  const m = matchQ.data;
  const open = matchNeedsDecision(m?.state);

  const invalidate = async () => {
    await Promise.all([
      qc.invalidateQueries({
        queryKey: workspaceKeys.reconMatch(matchId, tenant),
      }),
      qc.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
    ]);
  };
  const commit = useMutation({
    mutationFn: async () => {
      const confirmed = await runV2Command(
        "recon.match.confirm",
        matchConfirmPayload(matchId, m!.row_version),
        { bookId },
      );
      const v =
        typeof (confirmed.result as { row_version?: unknown }).row_version ===
        "number"
          ? (confirmed.result as { row_version: number }).row_version
          : null;
      return runV2Command(
        "recon.match.commit",
        matchCommitPayload(matchId, v),
        { bookId },
      );
    },
    onSuccess: async () => {
      await invalidate();
      router.replace(`/banking/matched?match=${matchId}` as never);
    },
    onError: (e) => setError(commandErrorText(e)),
  });
  const reject = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.match.reject",
        matchRejectPayload(matchId, reason.trim() || null),
        { bookId },
      ),
    onSuccess: async () => {
      await invalidate();
      router.replace(
        `/banking/session?session=${m?.session_id ?? ""}` as never,
      );
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  if (matchQ.isLoading || !m) return <RowSkeleton />;
  const right = rightAllocations(m);
  const left = matchAllocations(m).filter((a) => a.side === "left");
  // Copilot can be asked about the one bank line a match covers; a match over
  // several lines has no single record to name.
  const lines = left.filter((a) => a.kind === BANK_LINE_KIND);
  const only = lines.length === 1 ? lines[0] : undefined;

  return (
    <View style={{ gap: 14 }}>
      {error ? (
        <Notice tone="danger" title="Not recorded">
          {error}
        </Notice>
      ) : null}
      <CardShell>
        <SectionTitle
          icon="link"
          title={m.rule.toLowerCase().replace(/_/g, " ")}
          aside={<Badge tone={open ? "warning" : "neutral"}>{m.state}</Badge>}
        />
        <View style={{ marginTop: 10 }}>
          <Kv
            label="Difference"
            value={
              <MoneyText
                amount={m.difference}
                currency={left[0]?.currency ?? null}
                variant="strong"
              />
            }
          />
          <Kv label="Bank lines" value={String(left.length)} />
          <Kv label="Ledger records" value={String(right.length)} />
          <Kv label="Policy" value={`${m.policy_id}/${m.policy_version}`} />
        </View>
      </CardShell>
      <AskCopilotButton
        record={
          only
            ? {
                kind: "bank_line",
                id: only.id,
                label: `Bank line of ${formatMoney(only.amount, only.currency)}`,
              }
            : null
        }
      />
      {right.length ? (
        <CardShell icon="accounting" title="Ledger records">
          {right.map((a) => (
            <ListRow
              key={`${a.kind}:${a.id}`}
              icon="document"
              title={`${a.kind} ${a.id.slice(0, 8)}…`}
              trailingTop={
                <MoneyText
                  amount={a.amount}
                  currency={a.currency}
                  variant="small"
                />
              }
            />
          ))}
        </CardShell>
      ) : null}
      {open ? (
        <>
          {rejecting ? (
            <FormField label="Reason">
              <TextField
                value={reason}
                onChangeText={setReason}
                placeholder="Why doesn't this match?"
              />
            </FormField>
          ) : null}
          <View style={{ flexDirection: "row", gap: 10 }}>
            <View style={{ flex: 1 }}>
              <Button
                variant="danger"
                block
                disabled={commit.isPending || reject.isPending}
                loading={reject.isPending}
                onPress={() =>
                  rejecting ? reject.mutate() : setRejecting(true)
                }
              >
                {rejecting ? "Confirm reject" : "Reject"}
              </Button>
            </View>
            <View style={{ flex: 1 }}>
              <Button
                block
                loading={commit.isPending}
                disabled={commit.isPending || reject.isPending}
                onPress={() => commit.mutate()}
              >
                Record match
              </Button>
            </View>
          </View>
        </>
      ) : null}
    </View>
  );
}

function LineDecision({
  sessionId,
  lineId,
}: {
  sessionId: string;
  lineId: string;
}): React.JSX.Element {
  const router = useRouter();
  const qc = useQueryClient();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [disposition, setDisposition] = useState<"park" | "ignore" | null>(
    null,
  );
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);

  const lineQ = useQuery({
    queryKey: workspaceKeys.bankLine(lineId, tenant),
    queryFn: ({ signal }) => fetchBankLine(lineId, { signal }),
    staleTime: stale.feed,
  });
  const matches = useQuery({
    queryKey: workspaceKeys.reconMatches(sessionId, "open", tenant),
    queryFn: ({ signal }) => sessionMatches(sessionId, null, { signal }),
    staleTime: stale.feed,
  });
  const covering = (matches.data?.items ?? []).filter((m) =>
    matchAllocations(m).some((a) => a.side === "left" && a.id === lineId),
  );

  const done = async () => {
    await qc.invalidateQueries({
      queryKey: workspaceKeys.reconLines(sessionId, tenant),
    });
    router.replace(`/banking/session?session=${sessionId}` as never);
  };
  const park = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.line.park",
        lineParkPayload(sessionId, lineId, reason.trim() || null),
        { bookId },
      ),
    onSuccess: done,
    onError: (e) => setError(commandErrorText(e)),
  });
  const ignore = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.line.ignore",
        lineIgnorePayload(sessionId, lineId, reason.trim()),
        { bookId },
      ),
    onSuccess: done,
    onError: (e) => setError(commandErrorText(e)),
  });

  const l = lineQ.data;
  return (
    <View style={{ gap: 14 }}>
      <AskCopilotButton
        record={
          l
            ? {
                kind: "bank_line",
                id: lineId,
                label: `${l.description ?? l.payee ?? l.reference ?? "Bank line"}, ${l.booking_date}`,
              }
            : null
        }
      />
      {error ? (
        <Notice tone="danger" title="Not recorded">
          {error}
        </Notice>
      ) : null}
      {lineQ.isLoading ? <RowSkeleton /> : null}
      {l ? (
        <CardShell>
          <Kv
            label="Amount"
            value={
              <MoneyText
                amount={l.amount}
                currency={l.currency}
                variant="strong"
              />
            }
          />
          <Kv label="Booking date" value={l.booking_date} />
          <Kv
            label="Description"
            value={l.description ?? l.payee ?? l.reference ?? "—"}
          />
        </CardShell>
      ) : null}
      {covering.length ? (
        <CardShell icon="link" title="Suggested matches">
          {covering.map((m) => (
            <ListRow
              key={m.match_id}
              icon="link"
              title={m.rule.toLowerCase().replace(/_/g, " ")}
              subtitle={`diff ${formatMoney(m.difference, l?.currency)}`}
              onPress={() =>
                router.push(`/banking/match?match=${m.match_id}` as never)
              }
            />
          ))}
        </CardShell>
      ) : null}
      {disposition ? (
        <FormField
          label={disposition === "ignore" ? "Reason (required)" : "Reason"}
        >
          <TextField value={reason} onChangeText={setReason} />
        </FormField>
      ) : null}
      <View style={{ flexDirection: "row", gap: 10 }}>
        <View style={{ flex: 1 }}>
          <Button
            variant="secondary"
            block
            loading={park.isPending}
            disabled={park.isPending || ignore.isPending}
            onPress={() =>
              disposition === "park" ? park.mutate() : setDisposition("park")
            }
          >
            {disposition === "park" ? "Confirm set aside" : "Set aside"}
          </Button>
        </View>
        <View style={{ flex: 1 }}>
          <Button
            variant="danger"
            block
            loading={ignore.isPending}
            disabled={
              park.isPending ||
              ignore.isPending ||
              (disposition === "ignore" && !reason.trim())
            }
            onPress={() =>
              disposition === "ignore"
                ? ignore.mutate()
                : setDisposition("ignore")
            }
          >
            {disposition === "ignore" ? "Confirm exclude" : "Exclude"}
          </Button>
        </View>
      </View>
    </View>
  );
}

export function BankMatchScreen(): React.JSX.Element {
  const { match, session, line } = useLocalSearchParams<{
    match?: string;
    session?: string;
    line?: string;
  }>();
  return (
    <ScreenShell route="/banking" title="Match transfer" scroll>
      {match ? (
        <MatchDecision matchId={match} />
      ) : session && line ? (
        <LineDecision sessionId={session} lineId={line} />
      ) : (
        <CardShell>
          <EmptyState
            icon="link"
            title="Nothing to match"
            body="Pick a pending line or suggested match from a matching session."
          />
        </CardShell>
      )}
    </ScreenShell>
  );
}

export default BankMatchScreen;
