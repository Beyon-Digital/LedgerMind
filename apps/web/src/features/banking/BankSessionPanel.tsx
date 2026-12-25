//! screen.bank (workspace) — "Reconcile": the recon session surface on
//! the Banking page. Opening a session (`recon.session.open`) binds a bank
//! account + statement window + asserted opening/closing balances; pending
//! lines list for matching; proposed/confirmed matches deep-link into
//! `screen.bank-match`; when every line resolves, `recon.session.close`
//! renders the server-verified conclusion.
//!
//! The session id lives in the URL (`/app/money/bank?session=<id>`) — there
//! is no list-sessions read, so the link itself is the resume handle.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  DataCard,
  Divider,
  EmptyState,
  FormField,
  MoneyText,
  Notice,
  RecordRow,
  Select,
  Text,
  TextField,
} from "@finops/ui";

import { Disclosure, SectionTitle } from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { ErrorState } from "../common/States";
import { commandErrorText, extractUuid, runV2Command } from "../payments/paymentsLib";
import { listBankAccounts, suiteKeys } from "../suite/api";
import {
  candidatesPayload,
  directionIcon,
  fetchSession,
  fetchSessionLines,
  sessionClosePayload,
  sessionCloseReady,
  sessionMatches,
  sessionOpenPayload,
  type SessionLine,
} from "./bankingLib";
import { formatAmount } from "@finops/api-client";

function sessionParam(): string | null {
  return new URLSearchParams(window.location.search).get("session");
}

const MONEY_RE = /^-?\d+(\.\d{1,4})?$/;

/** Session-open form — bank account (from the bank account register),
 * window dates, asserted balances. Errors render the server reason; a
 * `session_already_open:<id>` conflict offers a jump to that session. */
function OpenSessionForm({ onOpened }: { onOpened: (sessionId: string) => void }) {
  const cash = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    queryFn: ({ signal }) => listBankAccounts({ signal }),
    staleTime: stale.accounts,
  });
  const [chosenAccountId, setAccountId] = useState("");
  const [windowStart, setWindowStart] = useState("");
  const [windowEnd, setWindowEnd] = useState("");
  const [opening, setOpening] = useState("");
  const [closing, setClosing] = useState("");
  const [reference, setReference] = useState("");
  const [error, setError] = useState<string | null>(null);

  const existingSession = extractUuid(error);
  const bankAccounts = cash.data ?? [];
  // With one account there is nothing to choose: it is the account.
  const soleAccount = bankAccounts.length === 1 ? bankAccounts[0]! : null;
  const accountId = chosenAccountId || soleAccount?.bank_account_id || "";

  const attempt = useAttempt("BankSessionPanel");
  const open = useMutation({
    mutationFn: async () =>
      runV2Command(
        "recon.session.open",
        sessionOpenPayload({
          bank_account_id: accountId,
          window_start: windowStart,
          window_end: windowEnd,
          opening_balance: opening,
          closing_balance: closing,
          statement_reference: reference.trim() || null,
        }),
        attempt,
        { back: "/app/money/bank" },
      ),
    onSuccess: (out) => {
      const id = typeof out.result.session_id === "string" ? out.result.session_id : null;
      if (id) onOpened(id);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  const valid =
    !!accountId && !!windowStart && !!windowEnd && MONEY_RE.test(opening) && MONEY_RE.test(closing);

  if (cash.error) return <ErrorState error={cash.error} onRetry={() => cash.refetch()} />;

  return (
    <div>
      {error ? (
        <Notice tone="danger" title="Session not opened" style={{ marginBottom: 10 }}>
          <span>
            {error}
            {existingSession ? (
              <>
                {" "}
                <a
                  href={`/app/money/bank?session=${existingSession}`}
                  onClick={(e) => {
                    e.preventDefault();
                    onOpened(existingSession);
                  }}
                  className="fu-link"
                >
                  Open that session
                </a>
              </>
            ) : null}
          </span>
        </Notice>
      ) : null}
      {soleAccount ? null : (
        <FormField label="Bank account" required>
          <Select
            value={accountId}
            onChange={(e) => setAccountId(e.target.value)}
            aria-label="Bank account"
          >
            <option value="">Choose…</option>
            {bankAccounts.map((a) => (
              <option key={a.bank_account_id} value={a.bank_account_id}>
                {a.display_name} · {a.currency}
              </option>
            ))}
          </Select>
        </FormField>
      )}
      {accountId ? (
        <div style={{ display: "flex", flexDirection: "column", gap: 12, marginTop: 12 }}>
          <div
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))",
              gap: 12,
            }}
          >
            <FormField label="Statement start" required>
              <TextField
                type="date"
                value={windowStart}
                onChange={(e) => setWindowStart(e.target.value)}
              />
            </FormField>
            <FormField label="Statement end" required>
              <TextField
                type="date"
                value={windowEnd}
                onChange={(e) => setWindowEnd(e.target.value)}
              />
            </FormField>
            <FormField label="Opening balance" required>
              <TextField
                inputMode="decimal"
                value={opening}
                onChange={(e) => setOpening(e.target.value)}
                placeholder="0.0000"
                error={!!opening && !MONEY_RE.test(opening)}
              />
            </FormField>
            <FormField label="Closing balance" required>
              <TextField
                inputMode="decimal"
                value={closing}
                onChange={(e) => setClosing(e.target.value)}
                placeholder="0.0000"
                error={!!closing && !MONEY_RE.test(closing)}
              />
            </FormField>
          </div>
          <Disclosure summary="More details">
            <FormField label="Statement reference">
              <TextField value={reference} onChange={(e) => setReference(e.target.value)} />
            </FormField>
          </Disclosure>
          <div>
            <Button
              size="md"
              icon="plus"
              onClick={() => open.mutate()}
              disabled={!valid || open.isPending}
              loading={open.isPending}
            >
              Start matching session
            </Button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

/** The words for a line's state, where the server's own are not the usual ones. */
const RESOLUTION_WORDS: Record<string, string> = { PARKED: "set aside", IGNORED: "excluded" };

const RESOLUTION_TONE: Record<string, "neutral" | "success" | "warning" | "danger" | "info"> = {
  PENDING: "warning",
  COMMITTED: "success",
  IGNORED: "neutral",
  PARKED: "info",
  ADJUSTED: "neutral",
};

function SessionDashboard({ sessionId }: { sessionId: string }) {
  const qc = useQueryClient();
  const [actionError, setActionError] = useState<string | null>(null);

  const session = useQuery({
    queryKey: workspaceKeys.reconSession(sessionId),
    queryFn: ({ signal }) => fetchSession(sessionId, { signal }),
    staleTime: stale.feed,
  });
  const lines = useQuery({
    queryKey: workspaceKeys.reconLines(sessionId),
    queryFn: ({ signal }) => fetchSessionLines(sessionId, { signal }),
    enabled: !!session.data,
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
      qc.invalidateQueries({ queryKey: workspaceKeys.reconSession(sessionId) }),
      qc.invalidateQueries({ queryKey: workspaceKeys.reconLines(sessionId) }),
      qc.invalidateQueries({ queryKey: workspaceKeys.banking() }),
    ]);
  };

  const attempt = useAttempt("recon.session");
  const generate = useMutation({
    mutationFn: () =>
      runV2Command("recon.candidates.generate", candidatesPayload(sessionId), attempt, {
        back: `/app/money/bank?session=${sessionId}`,
      }),
    onSuccess: async () => {
      setActionError(null);
      await invalidate();
    },
    onError: (e) => setActionError(commandErrorText(e)),
  });
  const close = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.session.close",
        sessionClosePayload(sessionId, session.data?.row_version),
        attempt,
        {
          back: `/app/money/bank?session=${sessionId}`,
        },
      ),
    onSuccess: async () => {
      setActionError(null);
      await invalidate();
    },
    onError: (e) => setActionError(commandErrorText(e)),
  });

  const s = session.data;
  const openMatches = matches.data?.items ?? [];
  const closeReady = s ? sessionCloseReady(s) : false;

  return (
    <>
      {s ? (
        <>
          <div style={{ display: "flex", gap: 18, flexWrap: "wrap", marginBottom: 10 }}>
            <Text variant="small" color="secondary">
              Window {s.window_start} → {s.window_end} · {s.currency} ·{" "}
              <MoneyText amount={s.opening_balance} currency={s.currency} variant="small" /> →{" "}
              <MoneyText amount={s.closing_balance} currency={s.currency} variant="small" />
            </Text>
            <Badge tone={s.status === "OPEN" ? "accent" : "neutral"}>{s.status}</Badge>
            <Text variant="small" color="tertiary">
              {s.lines_resolved}/{s.lines_total} resolved
            </Text>
          </div>
          {s.conclusion ? (
            <Notice tone="positive" title="Session closed" style={{ marginBottom: 10 }}>
              {`Balanced · ${s.lines_total} lines`}
            </Notice>
          ) : null}
          {actionError ? (
            <Notice tone="danger" title="Action not recorded" style={{ marginBottom: 10 }}>
              {actionError}
            </Notice>
          ) : null}
          <div style={{ display: "flex", gap: 8, marginBottom: 12, flexWrap: "wrap" }}>
            <Button
              variant="secondary"
              size="sm"
              icon="search"
              onClick={() => generate.mutate()}
              disabled={s.status !== "OPEN" || generate.isPending}
              loading={generate.isPending}
            >
              Find matches
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => close.mutate()}
              disabled={!closeReady || close.isPending}
              loading={close.isPending}
              title={closeReady ? undefined : "Every line needs a resolution first"}
            >
              Close session
            </Button>
          </div>
        </>
      ) : session.isLoading ? (
        <Text variant="small" color="tertiary">
          Loading…
        </Text>
      ) : null}
      {session.error ? (
        <ErrorState error={session.error} onRetry={() => session.refetch()} />
      ) : null}
      {lines.error ? <ErrorState error={lines.error} onRetry={() => lines.refetch()} /> : null}
      {matches.error ? (
        <ErrorState error={matches.error} onRetry={() => matches.refetch()} />
      ) : null}

      {openMatches.length ? (
        <>
          <Divider style={{ margin: "10px 0" }} />
          <SectionTitle icon="link" as="h3" className="mb-2">
            Suggested matches
          </SectionTitle>
          {openMatches.map((m) => (
            <RecordRow
              key={m.match_id}
              icon={m.state === "CONFIRMED" ? "success" : "link"}
              title="Match"
              subtitle={`Difference ${formatAmount(m.difference, s?.currency)}`}
              status={{
                label: m.state === "CONFIRMED" ? "Confirmed" : "Suggested",
                tone: m.state === "CONFIRMED" ? "info" : "accent",
              }}
              onClick={() => navigate(`/app/money/bank/match?match=${m.match_id}`)}
            />
          ))}
        </>
      ) : null}

      <Divider style={{ margin: "10px 0" }} />
      <SectionTitle icon="bank" as="h3" className="mb-2">
        Statement lines
      </SectionTitle>
      {(lines.data?.items ?? []).map((l: SessionLine) => (
        <RecordRow
          key={l.bank_line_id}
          icon={directionIcon(l.direction)}
          title={l.booking_date}
          subtitle={l.direction === "CREDIT" ? "Money in" : "Money out"}
          status={{
            label: RESOLUTION_WORDS[l.resolution] ?? l.resolution.toLowerCase(),
            tone: RESOLUTION_TONE[l.resolution] ?? "neutral",
          }}
          trailingTop={<MoneyText amount={l.amount} currency={l.currency} variant="smallMedium" />}
          onClick={
            l.resolution === "PENDING"
              ? () => navigate(`/app/money/bank/match?session=${sessionId}&line=${l.bank_line_id}`)
              : undefined
          }
        />
      ))}
      {s && (lines.data?.items ?? []).length === 0 ? (
        <EmptyState icon="bank" title="No lines in this window" />
      ) : null}
    </>
  );
}

export function BankSessionPanel(): React.JSX.Element | null {
  const sessionId = sessionParam();
  const showForm = !sessionId;
  const accounts = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    queryFn: ({ signal }) => listBankAccounts({ signal }),
    staleTime: stale.accounts,
  });
  // Without an account there is nothing to match against, so nothing to show:
  // the accounts list above already offers to open one.
  if (showForm && !accounts.error && (accounts.isLoading || (accounts.data ?? []).length === 0)) {
    return null;
  }

  const openSession = (id: string) => navigate(`/app/money/bank?session=${id}`);

  return (
    <DataCard
      icon="inbox"
      title="Reconcile"
      loading={false}
      error={null}
      empty={null}
      footer={
        sessionId ? (
          <a
            href="/app/money/bank?view=reconcile"
            className="fu-link"
            onClick={(e) => {
              e.preventDefault();
              navigate("/app/money/bank?view=reconcile");
            }}
          >
            Start a different session
          </a>
        ) : undefined
      }
    >
      {showForm ? (
        <OpenSessionForm onOpened={openSession} />
      ) : (
        <SessionDashboard sessionId={sessionId!} />
      )}
    </DataCard>
  );
}
