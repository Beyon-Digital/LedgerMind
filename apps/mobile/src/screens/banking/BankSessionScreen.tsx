//! Bank matching session (native screen.bank workspace) — opened from
//! Banking → "Start a matching session", or deep-linked at
//! `/banking/session?session=<id>`. The session id is the resume handle.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  Choice,
  EmptyState,
  FormField,
  ListRow,
  MoneyText,
  NText,
  Notice,
  RowSkeleton,
  TextField,
  useTheme,
  SectionTitle,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { stale, workspaceKeys } from "../../lib/query";
import { usePrimaryBook } from "../../lib/finance";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  commandErrorText,
  defaultTolerancePolicy,
  extractUuid,
  fetchSession,
  fetchSessionLines,
  listCashAccounts,
  runV2Command,
  sessionClosePayload,
  sessionCloseReady,
  sessionMatches,
  sessionOpenPayload,
} from "../../lib/payments";
import { ScreenShell } from "../../components/shell";
import { formatMoney } from "@finops/api-client";

const MONEY_RE = /^-?\d+(\.\d{1,4})?$/;

/** A statement line's resolution in the words the app uses. */
function resolutionWords(resolution: string): string {
  if (resolution === "PENDING") return "To review";
  if (resolution === "PARKED") return "Set aside";
  if (resolution === "IGNORED") return "Excluded";
  return resolution.charAt(0) + resolution.slice(1).toLowerCase();
}

function SessionDashboard({
  sessionId,
}: {
  sessionId: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const qc = useQueryClient();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [actionError, setActionError] = useState<string | null>(null);

  const session = useQuery({
    queryKey: workspaceKeys.reconSession(sessionId, tenant),
    queryFn: ({ signal }) => fetchSession(sessionId, { signal }),
    staleTime: stale.feed,
  });
  const lines = useQuery({
    queryKey: workspaceKeys.reconLines(sessionId, tenant),
    queryFn: ({ signal }) => fetchSessionLines(sessionId, { signal }),
    enabled: !!session.data,
    staleTime: stale.feed,
  });
  const matches = useQuery({
    queryKey: workspaceKeys.reconMatches(sessionId, "open", tenant),
    queryFn: ({ signal }) => sessionMatches(sessionId, null, { signal }),
    enabled: !!session.data,
    staleTime: stale.feed,
  });

  const invalidate = async () => {
    await Promise.all([
      qc.invalidateQueries({
        queryKey: workspaceKeys.reconSession(sessionId, tenant),
      }),
      qc.invalidateQueries({
        queryKey: workspaceKeys.reconLines(sessionId, tenant),
      }),
      qc.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
    ]);
  };
  const generate = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.candidates.generate",
        {
          session_id: sessionId,
          policy: defaultTolerancePolicy(),
        },
        { bookId },
      ),
    onSuccess: invalidate,
    onError: (e) => setActionError(commandErrorText(e)),
  });
  const close = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.session.close",
        sessionClosePayload(sessionId, session.data?.row_version),
        { bookId },
      ),
    onSuccess: invalidate,
    onError: (e) => setActionError(commandErrorText(e)),
  });

  const s = session.data;
  const openMatches = matches.data?.items ?? [];

  return (
    <View style={{ gap: 12 }}>
      {s ? (
        <CardShell>
          <SectionTitle
            icon="calendar"
            title={`${s.window_start} → ${s.window_end}`}
            aside={
              <Badge tone={s.status === "OPEN" ? "info" : "neutral"}>
                {s.status}
              </Badge>
            }
          />
          <NText
            variant="small"
            color={colors.textSecondary}
            style={{ marginTop: 6 }}
          >
            <MoneyText
              amount={s.opening_balance}
              currency={s.currency}
              variant="small"
            />{" "}
            →{" "}
            <MoneyText
              amount={s.closing_balance}
              currency={s.currency}
              variant="small"
            />{" "}
            · {s.lines_resolved}/{s.lines_total} resolved
          </NText>
        </CardShell>
      ) : null}
      {session.isLoading ? <RowSkeleton /> : null}
      {session.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {session.error.message}
        </NText>
      ) : null}
      {s?.conclusion ? (
        <Notice tone="positive" title="Session closed">
          Balanced against the statement — every line is accounted for.
        </Notice>
      ) : null}
      {actionError ? (
        <Notice tone="danger" title="Action not recorded">
          {actionError}
        </Notice>
      ) : null}

      {s?.status === "OPEN" ? (
        <View style={{ flexDirection: "row", gap: 10 }}>
          <View style={{ flex: 1 }}>
            <Button
              variant="secondary"
              block
              onPress={() => generate.mutate()}
              loading={generate.isPending}
            >
              Find matches
            </Button>
          </View>
          <View style={{ flex: 1 }}>
            <Button
              variant="secondary"
              block
              disabled={!s || !sessionCloseReady(s) || close.isPending}
              loading={close.isPending}
              onPress={() => close.mutate()}
            >
              Close session
            </Button>
          </View>
        </View>
      ) : null}

      {openMatches.length ? (
        <CardShell icon="link" title="Suggested matches">
          {openMatches.map((m) => (
            <ListRow
              key={m.match_id}
              icon="link"
              title={m.rule.toLowerCase().replace(/_/g, " ")}
              subtitle={`diff ${formatMoney(m.difference, s?.currency)}`}
              status={{
                label: m.state === "CONFIRMED" ? "Confirmed" : "Suggested",
                tone: "info",
              }}
              onPress={() =>
                router.push(`/banking/match?match=${m.match_id}` as never)
              }
            />
          ))}
        </CardShell>
      ) : null}

      <CardShell icon="bank" title="Statement lines">
        {(lines.data?.items ?? []).map((l) => (
          <ListRow
            key={l.bank_line_id}
            icon={l.direction === "CREDIT" ? "money-in" : "money-out"}
            title={l.booking_date}
            subtitle={l.direction.toLowerCase()}
            status={{
              label: resolutionWords(l.resolution),
              tone: l.resolution === "PENDING" ? "warning" : "neutral",
            }}
            trailingTop={
              <MoneyText
                amount={l.amount}
                currency={l.currency}
                variant="small"
              />
            }
            onPress={
              l.resolution === "PENDING"
                ? () =>
                    router.push(
                      `/banking/match?session=${sessionId}&line=${l.bank_line_id}` as never,
                    )
                : undefined
            }
          />
        ))}
        {lines.isLoading ? <RowSkeleton /> : null}
        {s && (lines.data?.items ?? []).length === 0 ? (
          <EmptyState
            icon="bank"
            title="No lines in this window"
            body="Import a statement covering the window, then run Find matches."
          />
        ) : null}
      </CardShell>
    </View>
  );
}

function OpenSessionForm(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const cash = useQuery({
    queryKey: workspaceKeys.cashAccounts(tenant, bookId),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    staleTime: stale.accounts,
  });
  const [accountId, setAccountId] = useState("");
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [opening, setOpening] = useState("");
  const [closing, setClosing] = useState("");
  const [error, setError] = useState<string | null>(null);

  const open = useMutation({
    mutationFn: () =>
      runV2Command(
        "recon.session.open",
        sessionOpenPayload({
          bank_account_id: accountId,
          window_start: start,
          window_end: end,
          opening_balance: opening,
          closing_balance: closing,
        }),
        { bookId },
      ),
    onSuccess: (out) => {
      const id =
        typeof out.result.session_id === "string"
          ? out.result.session_id
          : null;
      if (id) router.setParams({ session: id } as never);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  const existing = extractUuid(error);
  const accounts = (cash.data ?? []).filter((a) => a.bank_account_id);
  const valid =
    !!accountId &&
    !!start &&
    !!end &&
    MONEY_RE.test(opening) &&
    MONEY_RE.test(closing);

  return (
    <View style={{ gap: 12 }}>
      {error ? (
        <Notice tone="danger" title="Session not opened">
          {error}
          {existing ? (
            <NText
              variant="small"
              color={colors.accentStrong}
              onPress={() => router.setParams({ session: existing } as never)}
            >
              {"\n"}Open that session →
            </NText>
          ) : null}
        </Notice>
      ) : null}
      <CardShell icon="calendar" title="Statement window">
        {accounts.map((a) => (
          <Choice
            key={a.bank_account_id!}
            icon="bank"
            title={a.cash_key}
            subtitle={a.currency}
            selected={accountId === a.bank_account_id}
            onPress={() => setAccountId(a.bank_account_id!)}
            style={{ marginTop: 6 }}
          />
        ))}
        {accounts.length === 0 && !cash.isLoading ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ marginTop: 4 }}
          >
            No bank-linked accounts yet — treasury setup maps a cash account to
            a bank account.
          </NText>
        ) : null}
        <FormField label="Statement start">
          <DateField
            label="Statement start"
            value={start}
            max={end || undefined}
            onChange={setStart}
          />
        </FormField>
        <FormField label="Statement end">
          <DateField
            label="Statement end"
            value={end}
            min={start || undefined}
            onChange={setEnd}
          />
        </FormField>
        <FormField label="Opening balance">
          <TextField
            inputMode="decimal"
            placeholder="0.0000"
            value={opening}
            onChangeText={setOpening}
          />
        </FormField>
        <FormField label="Closing balance">
          <TextField
            inputMode="decimal"
            placeholder="0.0000"
            value={closing}
            onChangeText={setClosing}
          />
        </FormField>
      </CardShell>
      <Button
        block
        size="lg"
        disabled={!valid || open.isPending}
        loading={open.isPending}
        onPress={() => open.mutate()}
      >
        Start matching session
      </Button>
    </View>
  );
}

export function BankSessionScreen(): React.JSX.Element {
  const { session } = useLocalSearchParams<{ session?: string }>();
  return (
    <ScreenShell route="/banking/session" title="Reconcile" scroll>
      {session ? <SessionDashboard sessionId={session} /> : <OpenSessionForm />}
    </ScreenShell>
  );
}

export default BankSessionScreen;
