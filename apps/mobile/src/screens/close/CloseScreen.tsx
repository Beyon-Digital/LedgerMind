//! UX v2.0.1 lifecycle lane — the month-end close journey (native).
//!
//! Same contract as the web lane: `screen.close` / `close-blocked` /
//! `close-ready` / `close-confirm` / `close-closed` render the server's real
//! evaluation — blockers verbatim from `hard_blockers`/`results`, a denied
//! commit lands back on the blocked view, never a fake success.

import React, {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  Kv,
  ListRow,
  NIcon,
  Notice,
  NText,
  Skeleton,
  Spinner,
  Step,
  useTheme,
  type BadgeTone,
} from "@finops/ui-native";
import { ApiError, type FiscalPeriodRead } from "@finops/api-client";

import {
  advisoryChecks,
  blockingChecks,
  checkDetailText,
  checkTitle,
  commitClosePeriod,
  commitStages,
  conflictRunId,
  evaluateReadiness,
  getCloseRun,
  isBlocked,
  listCloseChecks,
  listCloseDefinitions,
  listFiscalPeriods,
  openCloseRun,
  pickClosePeriod,
  resolutionForCheck,
  verdictLabel,
  type CheckOutcome,
  type CloseDefinition,
  type CloseRun,
  type ReadinessResult,
} from "../../lib/close";
import { usePrimaryBook } from "../../lib/finance";
import { workspaceKeys } from "../../lib/query";
import { recoveryRoute } from "../../lib/settings";
import { queryError } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { ChecklistSetup, PeriodsCard } from "./CloseSetup";

const VERDICT_TONE: Record<string, BadgeTone> = {
  PASS: "success",
  WAIVED: "success",
  FAIL: "danger",
  STALE: "danger",
  UNAVAILABLE: "warning",
};

function OutcomeRow({
  outcome,
  onResolve,
}: {
  outcome: CheckOutcome;
  onResolve?: (route: string) => void;
}) {
  const { colors } = useTheme();
  const detail = checkDetailText(outcome.detail);
  const resolution = resolutionForCheck(outcome.kind);
  return (
    <View style={{ paddingVertical: 10 }}>
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: 8,
          flexWrap: "wrap",
        }}
      >
        <NText
          variant="strong"
          color={colors.textPrimary}
          style={{ flexShrink: 1 }}
        >
          {checkTitle(outcome)}
        </NText>
        <Badge tone={VERDICT_TONE[outcome.verdict] ?? "neutral"}>
          {verdictLabel(outcome.verdict)}
        </Badge>
        {outcome.level === "HARD" ? (
          <Badge tone="neutral">Blocking</Badge>
        ) : null}
      </View>
      <NText
        variant="small"
        color={colors.textTertiary}
        style={{ marginTop: 2 }}
      >
        {outcome.check_key}
      </NText>
      {detail ? (
        <NText
          variant="small"
          color={colors.textSecondary}
          style={{ marginTop: 4 }}
        >
          {detail}
        </NText>
      ) : null}
      {resolution && onResolve ? (
        <Button
          variant="secondary"
          size="sm"
          style={{ alignSelf: "flex-start", marginTop: 8 }}
          onPress={() => onResolve(resolution.href)}
        >
          {resolution.label}
        </Button>
      ) : null}
    </View>
  );
}

type CloseView = "overview" | "confirm" | "closed";

export function CloseScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  const definitions = useQuery({
    queryKey: workspaceKeys.closeDefinitions(bookId ?? "none"),
    queryFn: ({ signal }) => listCloseDefinitions(bookId!, { signal }),
    enabled: Boolean(bookId),
  });
  const periods = useQuery({
    queryKey: workspaceKeys.closePeriods(bookId ?? "none"),
    queryFn: ({ signal }) => listFiscalPeriods(bookId!, { signal }),
    enabled: Boolean(bookId),
  });
  const definition: CloseDefinition | null = useMemo(
    () => definitions.data?.find((d) => d.status === "ACTIVE") ?? null,
    [definitions.data],
  );
  const checks = useQuery({
    queryKey: workspaceKeys.closeChecks(
      definition?.definition_id ?? "none",
      definition?.version ?? 0,
    ),
    queryFn: ({ signal }) => listCloseChecks(definition!, { signal }),
    enabled: Boolean(definition),
  });

  const period: FiscalPeriodRead | null = useMemo(
    () => pickClosePeriod(periods.data ?? []),
    [periods.data],
  );
  const closedPeriod = useMemo(
    () =>
      (periods.data ?? [])
        .filter((p) => p.state === "CLOSED" || p.state === "LOCKED")
        .sort((a, b) => b.start_date.localeCompare(a.start_date))[0] ?? null,
    [periods.data],
  );

  const [view, setView] = useState<CloseView>("overview");
  const [run, setRun] = useState<CloseRun | null>(null);
  const [evaluation, setEvaluation] = useState<ReadinessResult | null>(null);
  const [denial, setDenial] = useState<string | null>(null);
  const [error, setError] = useState<Error | null>(null);
  const [busy, setBusy] = useState<"evaluate" | "commit" | null>(null);
  const [commitStep, setCommitStep] = useState(0);
  const autoRan = useRef<string | null>(null);

  const runEvaluation = useCallback(async () => {
    if (!bookId || !definition || !period) return;
    setBusy("evaluate");
    setError(null);
    setDenial(null);
    try {
      let activeRun: CloseRun;
      try {
        activeRun = await openCloseRun(
          bookId,
          definition.definition_id,
          period.id,
        );
      } catch (e) {
        const adoptedId = conflictRunId(e);
        if (!adoptedId) throw e;
        const adopted = await getCloseRun(adoptedId);
        if (!adopted) throw e;
        activeRun = adopted;
      }
      setRun(activeRun);
      let result: ReadinessResult;
      try {
        result = await evaluateReadiness(
          bookId,
          activeRun.run_id,
          activeRun.row_version,
        );
      } catch (e) {
        if (!(e instanceof ApiError) || e.code !== "VERSION_CONFLICT") throw e;
        const fresh = await getCloseRun(activeRun.run_id);
        if (!fresh) throw e;
        setRun(fresh);
        result = await evaluateReadiness(
          bookId,
          fresh.run_id,
          fresh.row_version,
        );
      }
      setEvaluation(result);
    } catch (e) {
      const recovery = recoveryRoute(e, { back: "/close" });
      if (recovery) router.push(recovery as never);
      else setError(e instanceof Error ? e : new Error(String(e)));
    } finally {
      setBusy(null);
    }
  }, [bookId, definition, period, router]);

  // The designed screen.close shows the blocker set on entry — evaluate once
  // per (definition, period) so the first render is the real state.
  useEffect(() => {
    const key =
      period && definition ? `${period.id}:${definition.definition_id}` : null;
    if (!key || autoRan.current === key || busy || evaluation) return;
    if (definitions.data && periods.data && checks.data !== undefined) {
      autoRan.current = key;
      void runEvaluation();
    }
  }, [
    period,
    definition,
    definitions.data,
    periods.data,
    checks.data,
    busy,
    evaluation,
    runEvaluation,
  ]);

  const commitPeriod = useCallback(async () => {
    if (!bookId || !run || !period) return;
    setBusy("commit");
    setError(null);
    setDenial(null);
    setCommitStep(0);
    try {
      const stages = commitStages(period.state);
      for (let i = 0; i < stages.length; i++) {
        setCommitStep(i);
        // Re-read the version — each stage CAS-bumps row_version.
        const fresh = await getCloseRun(run.run_id);
        if (!fresh)
          throw new Error("The close run no longer exists in this workspace.");
        await commitClosePeriod(
          bookId,
          run.run_id,
          stages[i]!,
          fresh.row_version,
        );
      }
      setView("closed");
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.closePeriods(bookId),
      });
    } catch (e) {
      const recovery = recoveryRoute(e, { back: "/close" });
      if (recovery) {
        setView("overview");
        router.push(recovery as never);
      } else if (
        e instanceof ApiError &&
        (e.code === "FORBIDDEN" || e.code === "VERSION_CONFLICT")
      ) {
        setDenial(e.code === "FORBIDDEN" ? e.message : null);
        setView("overview");
        setEvaluation(null);
        autoRan.current = null;
        void runEvaluation();
      } else {
        setError(e instanceof Error ? e : new Error(String(e)));
        setView("overview");
      }
    } finally {
      setBusy(null);
    }
  }, [bookId, run, period, queryClient, runEvaluation, router]);

  const scopeLoading =
    book.isPending ||
    (Boolean(bookId) && (definitions.isPending || periods.isPending));
  const scopeError =
    definitions.error ?? periods.error ?? checks.error ?? book.error;

  if (scopeLoading) {
    return (
      <ScreenShell route="/close" title="Close books">
        <Skeleton height={88} radius={16} />
        <Skeleton height={220} radius={16} style={{ marginTop: 12 }} />
      </ScreenShell>
    );
  }

  if (!bookId) {
    return (
      <ScreenShell route="/close" title="Close books">
        <EmptyState
          icon="book"
          title="No accounting book yet"
          body="This workspace has no primary book — close becomes available once the ledger is provisioned."
        />
      </ScreenShell>
    );
  }

  if (scopeError) {
    return (
      <ScreenShell route="/close" title="Close books">
        <Notice tone="danger" title="Couldn't load the close workspace">
          {queryError(scopeError)}
        </Notice>
      </ScreenShell>
    );
  }

  if (!definition) {
    return (
      <ScreenShell route="/close" title="Close books">
        <Notice tone="warning">No close checklist yet.</Notice>
        <ChecklistSetup bookId={bookId} />
        <PeriodsCard bookId={bookId} periods={periods.data ?? []} />
      </ScreenShell>
    );
  }

  const stages = period ? commitStages(period.state) : [];
  const blockers = evaluation ? blockingChecks(evaluation) : [];
  const advisories = evaluation ? advisoryChecks(evaluation) : [];
  const blocked = evaluation ? isBlocked(evaluation) : false;

  // screen.close-closed
  if (view === "closed" || (!period && closedPeriod)) {
    const shown = view === "closed" ? period : closedPeriod;
    return (
      <ScreenShell route="/close" title="Close books">
        <CardShell>
          <View style={{ alignItems: "center", paddingVertical: 16 }}>
            <View
              style={{
                width: 48,
                height: 48,
                borderRadius: 24,
                backgroundColor: colors.positiveSubtle,
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <NIcon name="check" size={22} color={colors.positiveDefault} />
            </View>
            <NText
              variant="heading"
              color={colors.textPrimary}
              style={{ marginTop: 12 }}
            >
              {shown ? `${shown.name} is closed` : "The period is closed"}
            </NText>
            <NText
              variant="small"
              color={colors.textSecondary}
              style={{ marginTop: 4, textAlign: "center" }}
            >
              Postings into this period are now locked. Reports and the audit
              trail stay available.
            </NText>
          </View>
          {shown ? (
            <Kv
              label="Period"
              value={`${shown.name} · ${shown.start_date} → ${shown.end_date}`}
            />
          ) : null}
          {run ? <Kv label="Close run" value={run.run_id} stacked /> : null}
        </CardShell>
        <Button
          variant="primary"
          block
          onPress={() => router.back()}
          style={{ marginTop: 16 }}
        >
          Done
        </Button>
        <Notice
          tone="neutral"
          title="Need to reopen the period?"
          style={{ marginTop: 12 }}
        >
          Reopening a closed period requires a bound approval — ask an approver
          to authorize it first; there is no self-serve reopen in this build.
        </Notice>
        <PeriodsCard bookId={bookId} periods={periods.data ?? []} />
      </ScreenShell>
    );
  }

  if (!period) {
    return (
      <ScreenShell route="/close" title="Close books">
        <EmptyState
          icon="check"
          title="Nothing waiting to close"
          body="No open or soft-closed period exists on the primary book."
        />
      </ScreenShell>
    );
  }

  // screen.close-confirm — decision layout: fresh preview + sticky commit.
  if (view === "confirm") {
    const confirmBlockers = evaluation ? blockingChecks(evaluation) : [];
    return (
      <ScreenShell route="/close" title="Close confirm">
        <NText variant="small" color={colors.textSecondary}>
          {period.name} · {period.start_date} → {period.end_date}
        </NText>
        {busy === "commit" ? (
          <CardShell
            icon="clock"
            title="Closing the period"
            subtitle="The gate re-checks every rule under the period lock."
            style={{ marginTop: 12 }}
          >
            {stages.map((stage, index) => (
              <Step
                key={stage}
                index={index + 1}
                title={
                  stage === "SOFT_CLOSED"
                    ? "Soft-close the period"
                    : "Close the period"
                }
                meta={
                  index < commitStep
                    ? "Done"
                    : index === commitStep
                      ? "Evaluating under lock…"
                      : "Waiting"
                }
                state={
                  index < commitStep
                    ? "done"
                    : index === commitStep
                      ? "current"
                      : "todo"
                }
              />
            ))}
          </CardShell>
        ) : evaluation ? (
          <>
            <View style={{ marginTop: 12 }}>
              {confirmBlockers.length > 0 ? (
                <Notice tone="warning" title="This preview found blockers">
                  The period cannot close while these checks fail — the commit
                  will be denied.
                </Notice>
              ) : (
                <Notice tone="positive" title="Fresh close preview is clear">
                  Every check passed on the latest evaluation. Closing{" "}
                  {period.name} is final — postings into the period stop after
                  this.
                </Notice>
              )}
            </View>
            <CardShell
              icon="search"
              title="Close preview"
              subtitle="The exact check set the commit gate re-evaluates"
              style={{ marginTop: 12 }}
            >
              {evaluation.results.map((outcome) => (
                <OutcomeRow key={outcome.check_key} outcome={outcome} />
              ))}
            </CardShell>
            {error ? (
              <Notice
                tone="danger"
                title="The close didn't complete"
                style={{ marginTop: 12 }}
              >
                {queryError(error)}
              </Notice>
            ) : null}
            <View style={{ gap: 10, marginTop: 16 }}>
              <Button
                variant="primary"
                block
                onPress={() => void commitPeriod()}
                disabled={confirmBlockers.length > 0}
              >
                Close {period.name}
              </Button>
              <Button
                variant="secondary"
                block
                loading={busy === "evaluate"}
                onPress={() => void runEvaluation()}
              >
                Refresh preview
              </Button>
              <Button variant="ghost" block onPress={() => setView("overview")}>
                Back
              </Button>
            </View>
          </>
        ) : (
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              gap: 10,
              marginTop: 24,
            }}
          >
            <Spinner />
            <NText variant="body" color={colors.textSecondary}>
              Running a fresh close preview…
            </NText>
          </View>
        )}
      </ScreenShell>
    );
  }

  // Overview — screen.close / close-blocked / close-ready.
  const confirmEntry = () => {
    setDenial(null);
    setError(null);
    setEvaluation(null);
    autoRan.current = null;
    setView("confirm");
  };

  return (
    <ScreenShell
      route="/close"
      title={blocked ? "Close needs attention" : "Close books"}
    >
      <NText variant="small" color={colors.textSecondary}>
        {period.name} · {period.start_date} → {period.end_date} ·{" "}
        {definition.name} v{definition.version}
      </NText>

      {denial ? (
        <Notice
          tone="danger"
          title="The close was denied"
          style={{ marginTop: 12 }}
        >
          {denial} — the period stays open; resolve the exceptions and run the
          checks again.
        </Notice>
      ) : null}

      {blocked ? (
        <Notice
          tone="warning"
          title="Period stays open"
          style={{ marginTop: 12 }}
        >
          {blockers.length === 1
            ? "One blocking check failed — resolve the exception before a new close preview."
            : `${blockers.length} blocking checks failed — resolve the exceptions before a new close preview.`}
        </Notice>
      ) : null}

      {advisories.length > 0 && !blocked ? (
        <Notice
          tone="warning"
          title="Advisory findings"
          style={{ marginTop: 12 }}
        >
          {advisories.length === 1
            ? "One advisory check needs a look — it won't stop the close."
            : `${advisories.length} advisory checks need a look — they won't stop the close.`}
        </Notice>
      ) : null}

      {evaluation && !blocked ? (
        <Notice tone="positive" title="Close ready" style={{ marginTop: 12 }}>
          All checks pass for {period.name}. Review the preview and confirm to
          close the books.
        </Notice>
      ) : null}

      {error ? (
        <Notice
          tone="danger"
          title="The close couldn't run"
          style={{ marginTop: 12 }}
        >
          {queryError(error)}
        </Notice>
      ) : null}

      <CardShell
        icon="tasks"
        title={evaluation ? "Check results" : "Close checklist"}
        subtitle={
          evaluation
            ? blocked
              ? "Every blocker the gate reported, verbatim"
              : "The latest evaluation of every check"
            : `v${definition.version} · ${checks.data?.length ?? 0} checks`
        }
        style={{ marginTop: 12 }}
      >
        {evaluation
          ? evaluation.results.map((outcome) => (
              <OutcomeRow
                key={outcome.check_key}
                outcome={outcome}
                onResolve={(route) => router.push(route as never)}
              />
            ))
          : (checks.data ?? []).map((check) => (
              <ListRow
                key={check.check_key}
                icon={check.level === "HARD" ? "shield" : "tasks"}
                title={checkTitle({
                  check_key: check.check_key,
                  kind: check.kind,
                })}
                subtitle={check.check_key}
                status={
                  check.level === "HARD"
                    ? { label: "Blocking", tone: "neutral" }
                    : {
                        label: check.waivable ? "Waivable" : "Required",
                        tone: "neutral",
                      }
                }
              />
            ))}
        {!evaluation && (busy === "evaluate" || !checks.data) ? (
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              gap: 10,
              paddingVertical: 10,
            }}
          >
            <Spinner />
            <NText variant="body" color={colors.textSecondary}>
              {checks.data
                ? "Running the close checks…"
                : "Loading the checklist…"}
            </NText>
          </View>
        ) : null}
      </CardShell>

      <View style={{ gap: 10, marginTop: 16 }}>
        {evaluation && !blocked ? (
          <Button
            variant="primary"
            block
            onPress={confirmEntry}
            disabled={busy !== null}
          >
            Review and close
          </Button>
        ) : null}
        <Button
          variant={evaluation && !blocked ? "secondary" : "primary"}
          block
          loading={busy === "evaluate"}
          disabled={busy !== null}
          onPress={() => void runEvaluation()}
        >
          {evaluation ? "Re-run the checks" : "Run the close checks"}
        </Button>
      </View>

      {blocked ? (
        <NText
          variant="small"
          color={colors.textTertiary}
          style={{ marginTop: 12 }}
        >
          Close stays unavailable until every blocking check passes — resolving
          a blocker opens the surface it lives on.
        </NText>
      ) : null}
      <PeriodsCard bookId={bookId} periods={periods.data ?? []} />
    </ScreenShell>
  );
}
