//! UX v2.0.1 lifecycle lane — the month-end close journey (web).
//!
//! Maps `screen.close` / `close-blocked` / `close-ready` / `close-confirm` /
//! `close-closed` onto one route (`/app/tools/close`) as the flow's live
//! states: every view renders the server's actual evaluation — the blocker
//! list is the `hard_blockers`/`results` set verbatim, and a denied commit
//! lands back on the blocked state, never on a fake success.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  Icon,
  Kv,
  Notice,
  PageHeader,
  Select,
  Skeleton,
  Spinner,
  Step,
  Surface,
  Text,
} from "@finops/ui";
import { ApiError, type FiscalPeriodRead } from "@finops/api-client";
import { EmptyState as ActionEmptyState } from "@finops/ui/primitives";

import { routeCommandError } from "../common/RecoveryPages";
import { useBackStep } from "../../app/back-step";
import { usePrimaryBook } from "../../lib/finance";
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
import { stale, workspaceKeys } from "../../lib/query";
import { navigate, usePathname } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { ClosedPeriodsSection } from "./ClosedPeriodsSection";
import { FiscalYearsSection } from "./FiscalYearsSection";
import { ReopenPeriodDialog } from "./ReopenPeriodDialog";
import { SetupChecklistDialog } from "./SetupChecklistDialog";

// ---------------------------------------------------------------------------
// Scope resolution
// ---------------------------------------------------------------------------

function useCloseDefinitions(bookId: string | null | undefined) {
  return useQuery({
    queryKey: workspaceKeys.closeDefinitions(bookId ?? "none"),
    queryFn: ({ signal }) => listCloseDefinitions(bookId!, { signal }),
    enabled: Boolean(bookId),
    staleTime: stale.accounts,
  });
}

function useClosePeriods(bookId: string | null | undefined) {
  return useQuery({
    queryKey: workspaceKeys.closePeriods(bookId ?? "none"),
    queryFn: ({ signal }) => listFiscalPeriods(bookId!, { signal }),
    enabled: Boolean(bookId),
    staleTime: stale.accounts,
  });
}

function useCloseChecks(definition: CloseDefinition | null) {
  return useQuery({
    queryKey: workspaceKeys.closeChecks(
      definition?.definition_id ?? "none",
      definition?.version ?? 0,
    ),
    queryFn: ({ signal }) => listCloseChecks(definition!, { signal }),
    enabled: Boolean(definition),
    staleTime: stale.accounts,
  });
}

// ---------------------------------------------------------------------------
// Check rows
// ---------------------------------------------------------------------------

const VERDICT_TONE: Record<string, "success" | "danger" | "warning" | "neutral"> = {
  PASS: "success",
  WAIVED: "success",
  FAIL: "danger",
  STALE: "danger",
  UNAVAILABLE: "warning",
};

/** Semantic color token for the verdict glyph — independent of BadgeTone
 * (the badge calls green `success`; the token is `--lm-positive-*`). */
const VERDICT_COLOR: Record<string, string> = {
  PASS: "var(--lm-positive-default)",
  WAIVED: "var(--lm-positive-default)",
  FAIL: "var(--lm-danger-default)",
  STALE: "var(--lm-danger-default)",
  UNAVAILABLE: "var(--lm-warning-default)",
};

function CheckRow({
  outcome,
  onResolve,
}: {
  outcome: CheckOutcome;
  onResolve?: (href: string) => void;
}) {
  const detail = checkDetailText(outcome.detail);
  const resolution = resolutionForCheck(outcome.kind);
  return (
    <div
      className="fu-reset"
      style={{
        display: "flex",
        alignItems: "flex-start",
        gap: 12,
        padding: "10px 12px",
        borderBottom: "1px solid var(--lm-border-subtle)",
      }}
    >
      <span
        className="fu-reset"
        style={{ marginTop: 2, color: VERDICT_COLOR[outcome.verdict] ?? "var(--lm-text-tertiary)" }}
      >
        <Icon
          name={outcome.verdict === "PASS" || outcome.verdict === "WAIVED" ? "check" : "warning"}
          size={16}
        />
      </span>
      <div className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
        <div
          className="fu-reset"
          style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}
        >
          <Text variant="strong" color="primary">
            {checkTitle(outcome)}
          </Text>
          <Badge tone={VERDICT_TONE[outcome.verdict] ?? "neutral"}>
            {verdictLabel(outcome.verdict)}
          </Badge>
          {outcome.level === "HARD" ? <Badge tone="neutral">Blocking</Badge> : null}
        </div>
        <Text variant="small" color="tertiary" style={{ marginTop: 2 }}>
          {outcome.check_key}
        </Text>
        {detail ? (
          <Text variant="small" color="secondary" style={{ marginTop: 4 }}>
            {detail}
          </Text>
        ) : null}
      </div>
      {resolution && onResolve ? (
        <Button
          variant="secondary"
          size="sm"
          icon="arrow"
          onClick={() => onResolve(resolution.href)}
          style={{ flex: "none" }}
        >
          {resolution.label}
        </Button>
      ) : null}
    </div>
  );
}

function ResultsCard({
  title,
  results,
  onResolve,
}: {
  title: string;
  results: CheckOutcome[];
  onResolve?: (href: string) => void;
}) {
  return (
    <CardShell title={title}>
      {results.length === 0 ? (
        <Text variant="small" color="tertiary" style={{ padding: "4px 12px 8px" }}>
          No checks recorded
        </Text>
      ) : (
        <div className="fu-reset" style={{ margin: "0 -4px" }}>
          {results.map((outcome) => (
            <CheckRow key={outcome.check_key} outcome={outcome} onResolve={onResolve} />
          ))}
        </div>
      )}
    </CardShell>
  );
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

type CloseView = "overview" | "confirm" | "closed";

export function ClosePage(): React.JSX.Element {
  const pathname = usePathname();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  const definitions = useCloseDefinitions(bookId);
  const periods = useClosePeriods(bookId);
  const definition = useMemo(
    () => definitions.data?.find((d) => d.status === "ACTIVE") ?? null,
    [definitions.data],
  );
  const checks = useCloseChecks(definition);

  const closablePeriods = useMemo(
    () => (periods.data ?? []).filter((p) => commitStages(p.state).length > 0),
    [periods.data],
  );
  const [periodId, setPeriodId] = useState<string | null>(null);
  const period: FiscalPeriodRead | null = useMemo(() => {
    const all = periods.data ?? [];
    if (periodId) return all.find((p) => p.id === periodId) ?? null;
    return pickClosePeriod(all);
  }, [periods.data, periodId]);
  /** Latest terminal period for the closed-state fallback. */
  const closedPeriod = useMemo(() => {
    const closed = (periods.data ?? [])
      .filter((p) => p.state === "CLOSED" || p.state === "LOCKED")
      .sort((a, b) => b.start_date.localeCompare(a.start_date));
    return closed[0] ?? null;
  }, [periods.data]);

  const [view, setView] = useState<CloseView>("overview");
  const [run, setRun] = useState<CloseRun | null>(null);
  const [evaluation, setEvaluation] = useState<ReadinessResult | null>(null);
  const [denial, setDenial] = useState<string | null>(null);
  const [error, setError] = useState<Error | null>(null);
  const [busy, setBusy] = useState<"evaluate" | "commit" | null>(null);
  // Back leaves the confirm step first, and does nothing while a close commits.
  useBackStep(
    view === "confirm"
      ? () => {
          if (busy !== "commit") setView("overview");
        }
      : null,
  );
  const [commitStep, setCommitStep] = useState(0);
  const [reopenedNotice, setReopenedNotice] = useState<string | null>(null);
  const autoRan = useRef<string | null>(null);

  const resetRun = useCallback(() => {
    setRun(null);
    setEvaluation(null);
    setDenial(null);
    autoRan.current = null;
  }, []);

  const runEvaluation = useCallback(async () => {
    if (!bookId || !definition || !period) return;
    setBusy("evaluate");
    setError(null);
    setDenial(null);
    try {
      let activeRun: CloseRun;
      try {
        activeRun = await openCloseRun(bookId, definition.definition_id, period.id);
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
        result = await evaluateReadiness(bookId, activeRun.run_id, activeRun.row_version);
      } catch (e) {
        // row_version moved under us (a commit/reopen landed) — refetch once.
        if (!(e instanceof ApiError) || e.code !== "VERSION_CONFLICT") throw e;
        const fresh = await getCloseRun(activeRun.run_id);
        if (!fresh) throw e;
        setRun(fresh);
        result = await evaluateReadiness(bookId, fresh.run_id, fresh.row_version);
      }
      setEvaluation(result);
    } catch (e) {
      if (e instanceof ApiError && (e.code === "PERIOD_CLOSED" || e.code === "OUTCOME_UNKNOWN")) {
        routeCommandError(e, { operation: "close.run.open", back: pathname });
        return;
      }
      setError(e instanceof Error ? e : new Error(String(e)));
    } finally {
      setBusy(null);
    }
  }, [bookId, definition, period, pathname]);

  // The designed screen.close already shows the blocker set — evaluate on
  // entry so the first render is the real state, then let the user re-run.
  useEffect(() => {
    // Only a period that can still close is evaluated (a just-reopened one
    // may still read CLOSED until the periods refetch lands).
    const closable = period ? commitStages(period.state).length > 0 : false;
    const key =
      period && definition && closable ? `${period.id}:${definition.definition_id}` : null;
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
    setReopenedNotice(null);
    setError(null);
    setDenial(null);
    setCommitStep(0);
    try {
      const stages = commitStages(period.state);
      for (let i = 0; i < stages.length; i++) {
        setCommitStep(i);
        // Re-read for the current row_version — the commit CAS-bumps it, so
        // the second stage must never reuse the first stage's version.
        const fresh = await getCloseRun(run.run_id);
        if (!fresh) throw new Error("The close run no longer exists in this workspace.");
        await commitClosePeriod(bookId, run.run_id, stages[i]!, fresh.row_version);
      }
      // Keep the period that just closed selected: once the periods refetch
      // lands, the earliest-open default would point at the next month.
      setPeriodId(period.id);
      setView("closed");
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.closePeriods(bookId) });
    } catch (e) {
      // A gate denial is FORBIDDEN with the reason verbatim; land back on the
      // blocked state with a fresh evaluation so the list is the server's.
      if (e instanceof ApiError && e.code === "PERIOD_CLOSED") {
        routeCommandError(e, {
          operation: "close.period.commit",
          back: pathname,
        });
        return;
      }
      if (e instanceof ApiError && (e.code === "FORBIDDEN" || e.code === "VERSION_CONFLICT")) {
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
  }, [bookId, run, period, pathname, queryClient, runEvaluation]);

  const handleReopened = useCallback(
    (reopenedId: string) => {
      const name = periods.data?.find((p) => p.id === reopenedId)?.name ?? "The period";
      setReopenedNotice(`${name} is open again.`);
      setPeriodId(reopenedId);
      setView("overview");
      setError(null);
      resetRun();
    },
    [periods.data, resetRun],
  );

  // -------------------------------------------------------------------------
  // Resolve-phase render
  // -------------------------------------------------------------------------
  const scopeLoading =
    book.isPending || (Boolean(bookId) && (definitions.isPending || periods.isPending));
  const scopeError = definitions.error ?? periods.error ?? checks.error ?? book.error;

  if (scopeLoading) {
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader title="Close the month" />
        <div style={{ display: "grid", gap: 12 }}>
          <Skeleton height={88} radius={16} />
          <Skeleton height={220} radius={16} />
        </div>
      </div>
    );
  }

  if (!bookId) {
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader title="Close the month" />
        <EmptyState icon="book" title="No accounting book yet" />
      </div>
    );
  }

  if (scopeError) {
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader title="Close the month" />
        <Notice tone="danger" title="Couldn't load the close workspace">
          {queryError(scopeError)}
        </Notice>
      </div>
    );
  }

  if (!definition) {
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader title="Close the month" />
        <ActionEmptyState
          message="No close checklist yet."
          action={<SetupChecklistDialog bookId={bookId} />}
        />
        <FiscalYearsSection bookId={bookId} periods={periods.data ?? []} />
      </div>
    );
  }

  const stages = period ? commitStages(period.state) : [];
  const blockers = evaluation ? blockingChecks(evaluation) : [];
  const advisories = evaluation ? advisoryChecks(evaluation) : [];
  const blocked = evaluation ? isBlocked(evaluation) : false;

  // -------------------------------------------------------------------------
  // screen.close-closed — also the fallback when the target period is already
  // closed/locked.
  // -------------------------------------------------------------------------
  if (view === "closed" || (!period && closedPeriod)) {
    const shown = view === "closed" ? period : closedPeriod;
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader title="Close the month" />
        <Surface tone="primary" radius="xl" bordered elevation="md" style={{ padding: 28 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
            <span
              className="fu-reset"
              style={{
                display: "inline-flex",
                alignItems: "center",
                justifyContent: "center",
                width: 44,
                height: 44,
                borderRadius: 999,
                background: "var(--lm-positive-subtle)",
                color: "var(--lm-positive-default)",
                flex: "none",
              }}
            >
              <Icon name="check" size={20} />
            </span>
            <div style={{ minWidth: 0 }}>
              <Text variant="headingSm" color="primary">
                {shown ? `${shown.name} is closed` : "The period is closed"}
              </Text>
            </div>
          </div>
          <div
            style={{ marginTop: 18, borderTop: "1px solid var(--lm-border-subtle)", paddingTop: 8 }}
          >
            {shown ? (
              <Kv
                label="Period"
                value={`${shown.name} · ${shown.start_date} → ${shown.end_date}`}
              />
            ) : null}
            {shown ? <Kv label="State" value={view === "closed" ? "CLOSED" : shown.state} /> : null}
            {run ? <Kv label="Close run" value={run.run_id} /> : null}
          </div>
          <div style={{ display: "flex", gap: 10, marginTop: 20, flexWrap: "wrap" }}>
            <Button variant="secondary" onClick={() => navigate("/app/home")}>
              Go home
            </Button>
          </div>
        </Surface>
        {shown && shown.state === "CLOSED" ? (
          <div className="mt-4">
            <ReopenPeriodDialog bookId={bookId} period={shown} onReopened={handleReopened} />
          </div>
        ) : shown && shown.state === "LOCKED" ? (
          <p className="mt-4 text-sm text-text-2">{shown.name} is locked and cannot be reopened.</p>
        ) : null}
        <FiscalYearsSection bookId={bookId} periods={periods.data ?? []} />
      </div>
    );
  }

  if (!period) {
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader title="Close the month" />
        <EmptyState icon="check" title="Nothing waiting to close" />
        <FiscalYearsSection bookId={bookId} periods={periods.data ?? []} />
      </div>
    );
  }

  // -------------------------------------------------------------------------
  // screen.close-confirm — decision layout: fresh preview, then commit.
  // -------------------------------------------------------------------------
  if (view === "confirm") {
    const confirmBlockers = evaluation ? blockingChecks(evaluation) : [];
    return (
      <div className="fu-reset" style={{ maxWidth: 920 }}>
        <PageHeader
          title="Close confirm"
          subtitle={`${period.name} · ${period.start_date} → ${period.end_date}`}
        />
        {busy === "commit" ? (
          <CardShell title="Closing the period">
            <div style={{ padding: "4px 12px 10px" }}>
              {stages.map((stage, index) => (
                <Step
                  key={stage}
                  index={index + 1}
                  title={stage === "SOFT_CLOSED" ? "Soft-close the period" : "Close the period"}
                  meta={
                    index < commitStep ? "Done" : index === commitStep ? "Evaluating…" : "Waiting"
                  }
                  state={index < commitStep ? "done" : index === commitStep ? "current" : "todo"}
                />
              ))}
            </div>
          </CardShell>
        ) : evaluation ? (
          <>
            {confirmBlockers.length > 0 ? (
              <Notice tone="warning" title="This preview found blockers" />
            ) : (
              <Notice tone="positive" title="Fresh close preview is clear">
                Closing {period.name} is final.
              </Notice>
            )}
            <ResultsCard title="Close preview" results={evaluation.results} />
            {error ? (
              <Notice tone="danger" title="The close didn't complete">
                {queryError(error)}
              </Notice>
            ) : null}
          </>
        ) : (
          <Spinner size={18} />
        )}
        <div style={{ display: "flex", gap: 8, marginTop: 16, flexWrap: "wrap" }}>
          {busy !== "commit" && evaluation ? (
            <>
              <Button
                variant="primary"
                onClick={() => void commitPeriod()}
                disabled={confirmBlockers.length > 0}
              >
                Close {period.name}
              </Button>
              <Button variant="secondary" icon="refresh" onClick={() => void runEvaluation()}>
                Refresh preview
              </Button>
            </>
          ) : null}
          <Button variant="ghost" onClick={() => setView("overview")} disabled={busy === "commit"}>
            Back
          </Button>
          {busy === "evaluate" && evaluation ? <Spinner size={18} /> : null}
        </div>
      </div>
    );
  }

  // -------------------------------------------------------------------------
  // Overview — screen.close before evaluation, screen.close-blocked with
  // blockers, screen.close-ready once every check is green.
  // -------------------------------------------------------------------------
  const confirmEntry = () => {
    setDenial(null);
    setError(null);
    setEvaluation(null);
    // The all-clear must prove itself on a FRESH preview — clearing the
    // evaluation lets the mount effect run one fresh `readiness.evaluate`.
    autoRan.current = null;
    setView("confirm");
  };

  return (
    <div className="fu-reset" style={{ maxWidth: 920 }}>
      <PageHeader
        title={blocked ? "Close needs attention" : "Close the month"}
        subtitle={`${period.name} · ${period.start_date} → ${period.end_date}`}
      />

      {closablePeriods.length > 1 ? (
        <div className="mb-3">
          <Select
            aria-label="Period"
            value={period.id}
            onChange={(e) => {
              setPeriodId(e.target.value);
              resetRun();
            }}
            style={{ minWidth: 180 }}
          >
            {closablePeriods.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} ({p.state === "SOFT_CLOSED" ? "soft-closed" : "open"})
              </option>
            ))}
          </Select>
        </div>
      ) : null}

      {reopenedNotice ? (
        <Notice tone="positive" title="Period reopened" style={{ marginBottom: 12 }}>
          {reopenedNotice}
        </Notice>
      ) : null}

      {denial ? (
        <Notice tone="danger" title="The close was denied" style={{ marginBottom: 12 }}>
          {denial} — the period stays open; resolve the exceptions and run the checks again.
        </Notice>
      ) : null}

      {blocked ? (
        <Notice tone="warning" title="Period stays open" style={{ marginBottom: 12 }}>
          {blockers.length === 1
            ? "Resolve one blocking check before closing."
            : `Resolve ${blockers.length} blocking checks before closing.`}
        </Notice>
      ) : null}

      {advisories.length > 0 && !blocked ? (
        <Notice tone="warning" title="Advisory findings" style={{ marginBottom: 12 }} />
      ) : null}

      {evaluation && !blocked ? (
        <Notice tone="positive" title="Close ready" style={{ marginBottom: 12 }} />
      ) : null}

      {error ? (
        <Notice tone="danger" title="The close couldn't run" style={{ marginBottom: 12 }}>
          {queryError(error)}
        </Notice>
      ) : null}

      <CardShell
        title={definition.name || "Close checklist"}
        subtitle={`Checklist v${definition.version} · ${checks.data?.length ?? 0} checks`}
      >
        {evaluation ? (
          <ResultsCard
            title={blocked ? "Blocking checks" : "Check results"}
            results={evaluation.results}
            onResolve={(href) => navigate(href)}
          />
        ) : (
          <div className="fu-reset" style={{ margin: "0 -4px" }}>
            {(checks.data ?? []).map((check) => (
              <div
                key={check.check_key}
                className="fu-reset"
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 12,
                  padding: "10px 12px",
                  borderBottom: "1px solid var(--lm-border-subtle)",
                }}
              >
                <Text variant="strong" color="primary" style={{ flex: 1, minWidth: 0 }}>
                  {checkTitle({ check_key: check.check_key, kind: check.kind })}
                </Text>
                {check.level === "HARD" ? <Badge tone="neutral">Blocking</Badge> : null}
                <Badge tone="neutral">{check.waivable ? "Waivable" : "Required"}</Badge>
              </div>
            ))}
            {busy === "evaluate" || !checks.data ? (
              <div style={{ padding: "16px 12px" }}>
                <Spinner size={18} />
              </div>
            ) : null}
          </div>
        )}
      </CardShell>

      <div style={{ display: "flex", gap: 10, marginTop: 16, flexWrap: "wrap" }}>
        {evaluation && !blocked ? (
          <Button
            variant="primary"
            icon="close-period"
            onClick={confirmEntry}
            disabled={busy !== null}
          >
            Review and close
          </Button>
        ) : null}
        <Button
          variant={evaluation && !blocked ? "secondary" : "primary"}
          icon={evaluation ? "refresh" : "tasks"}
          onClick={() => void runEvaluation()}
          disabled={busy !== null}
        >
          {evaluation ? "Re-run the checks" : "Run the close checks"}
        </Button>
        {busy === "evaluate" ? <Spinner size={18} /> : null}
      </div>

      <ClosedPeriodsSection
        bookId={bookId}
        periods={periods.data ?? []}
        onReopened={handleReopened}
      />
      <FiscalYearsSection bookId={bookId} periods={periods.data ?? []} />
    </div>
  );
}
