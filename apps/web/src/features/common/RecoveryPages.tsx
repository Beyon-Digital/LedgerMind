import { useQuery } from "@tanstack/react-query";
import { ApiError, financeV2, unwrapV2Read, type JsonRecord } from "@finops/api-client";
import { Button, EmptyState, PageHeader, Spinner, Text } from "@finops/ui";

import { navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { Card } from "./States";

/** screen.unknown + screen.period-blocked — the shared recovery surfaces.
 * Every command surface reuses these: a lost response routes here with the
 * idempotency key, and a PERIOD_CLOSED posting failure lands on the locked
 * period screen. Neither screen ever re-submits the command. */

function queryParams(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

interface ReceiptRecord {
  state?: string;
  error_code?: string | null;
  error_reason?: string | null;
  operation?: string;
  completed_at?: string | null;
  business_ids?: JsonRecord;
}

const TERMINAL = new Set(["SUCCEEDED", "FAILED", "DENIED"]);

function receiptOf(raw: unknown): ReceiptRecord | null {
  if (!raw || typeof raw !== "object") return null;
  return raw as ReceiptRecord;
}

/** Poll `commands/read_receipt` by (operation, idempotency_key) until the
 * recorded outcome is definitive. This is the ONLY thing this surface does —
 * it never re-issues the command. */
function useCommandReceipt(
  operation: string | null,
  idempotencyKey: string | null,
): {
  receipt: ReceiptRecord | null;
  settled: boolean;
  error: unknown;
} {
  const query = useQuery({
    queryKey: [...workspaceKeys.tenant(), "command-receipt", operation, idempotencyKey],
    queryFn: async () =>
      receiptOf(
        unwrapV2Read<unknown>(
          await financeV2.reads.readCommandsReadReceipt({
            operation: operation ?? "",
            idempotency_key: idempotencyKey ?? "",
          }),
        ),
      ),
    enabled: !!operation && !!idempotencyKey,
    refetchInterval: (q) => {
      const receipt = receiptOf(q.state.data);
      return receipt && TERMINAL.has(receipt.state ?? "") ? false : 3000;
    },
  });
  const receipt = receiptOf(query.data);
  return {
    receipt,
    settled: !!receipt && TERMINAL.has(receipt.state ?? ""),
    error: query.error,
  };
}

/** screen.unknown — "Checking the outcome" workspace. Route params (query):
 * `op` (command operation), `key` (idempotency key), `back` (return path,
 * default /app/home). Polls the receipt ledger until the outcome is
 * recorded, then renders it verbatim. */
export function OutcomeRecoveryPage(): React.JSX.Element {
  const params = queryParams();
  const operation = params.get("op");
  const key = params.get("key");
  const back = params.get("back") ?? "/app/home";
  const { receipt, settled, error } = useCommandReceipt(operation, key);

  const state = receipt?.state ?? null;
  const failed = state === "FAILED" || state === "DENIED";

  return (
    <div className="lm-page">
      <PageHeader
        title="Checking the outcome"
        subtitle={operation ? `Recorded command: ${operation}` : undefined}
      />
      <Card>
        {!settled && !error ? (
          <>
            <Spinner />
            <Text variant="heading" color="primary" style={{ display: "block", marginTop: 14 }}>
              Still checking
            </Text>
            <Text variant="body" color="secondary" style={{ display: "block", marginTop: 6 }}>
              We couldn't confirm what happened, so we're reading the recorded result rather than
              repeating the action. Nothing is being submitted again.
            </Text>
            {key ? (
              <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 10 }}>
                Idempotency key: {key}
              </Text>
            ) : null}
          </>
        ) : null}
        {settled && state === "SUCCEEDED" ? (
          <EmptyState
            icon="check"
            title="The action is recorded"
            body="The command completed — the receipt below is the authoritative record."
            action={
              <Button size="sm" onClick={() => navigate(back)}>
                Back
              </Button>
            }
          />
        ) : null}
        {settled && failed ? (
          <EmptyState
            icon="warning"
            title={
              state === "DENIED" ? "The action was not allowed" : "The action did not complete"
            }
            body={
              receipt?.error_reason ??
              receipt?.error_code ??
              "The recorded result says the command did not take effect."
            }
            action={
              <Button size="sm" onClick={() => navigate(back)}>
                Back
              </Button>
            }
          />
        ) : null}
        {error instanceof ApiError ? (
          <EmptyState
            icon="warning"
            title="Couldn't read the receipt"
            body={`${error.message}. The action was not repeated — try again in a moment.`}
            action={
              <Button size="sm" onClick={() => navigate(back)}>
                Back
              </Button>
            }
          />
        ) : null}
      </Card>
    </div>
  );
}

/** screen.period-blocked — "This month is locked". Rendered when a posting
 * command returns PERIOD_CLOSED: the server reason is shown verbatim and
 * the only exit is back to the record or into the close checklist — there
 * is no retry from here. Route params (query): `reason`, `back`. */
export function PeriodBlockedPage(): React.JSX.Element {
  const params = queryParams();
  const reason = params.get("reason");
  const back = params.get("back") ?? "/app/home";
  return (
    <div className="lm-page">
      <PageHeader
        title="This month is locked"
        subtitle="The accounting period covering this entry is closed."
      />
      <Card>
        <EmptyState
          icon="clock"
          title="Posting is blocked"
          body={
            reason ??
            "The period covering this entry is closed. Post into an open period or ask someone with close access for an authorized adjustment."
          }
          action={
            <div style={{ display: "flex", gap: 8 }}>
              <Button size="sm" variant="secondary" onClick={() => navigate(back)}>
                Back
              </Button>
              <Button size="sm" onClick={() => navigate("/app/tools/close")}>
                Open close checklist
              </Button>
            </div>
          }
        />
      </Card>
    </div>
  );
}

/** Route a command error to the shared recovery surface when it carries a
 * v2 code the recovery screens own. Returns the path navigated to, or null
 * when the error stays in the caller's local state handling. Callers pass
 * their idempotency key + operation so screen.unknown can resolve the
 * receipt without re-submitting. */
export function routeCommandError(
  error: unknown,
  opts: { operation?: string; idempotencyKey?: string; back?: string } = {},
): string | null {
  if (!(error instanceof ApiError) || !error.code) return null;
  const back =
    opts.back ?? (typeof window !== "undefined" ? window.location.pathname : "/app/home");
  if (error.code === "PERIOD_CLOSED") {
    const path = `/app/recovery/period-blocked?back=${encodeURIComponent(back)}${
      error.message ? `&reason=${encodeURIComponent(error.message)}` : ""
    }`;
    navigate(path);
    return path;
  }
  if (error.code === "OUTCOME_UNKNOWN" && opts.operation && opts.idempotencyKey) {
    const path = `/app/recovery/unknown?op=${encodeURIComponent(opts.operation)}&key=${encodeURIComponent(
      opts.idempotencyKey,
    )}&back=${encodeURIComponent(back)}`;
    navigate(path);
    return path;
  }
  return null;
}
