//! screen.payment-release (decision, role=releaser) — "Record payment".
//!
//! `payments.release {intent_id, book_id, accounting_date}` posts the approved
//! payment and settles its bills. No bank connection exists yet, so nothing is
//! sent, and the screen says so before the button is pressed. A payment that
//! was prepared for one parks as RELEASE_DISABLED and is shown as not recorded. A lost/unknown command response routes to
//! screen.unknown via routeCommandError (NEVER re-submits a fresh payment);
//! after a successful release we still read `settlements/get_intent` and
//! `integrations/get_dispatch_by_intent` for the DEFINITIVE status before
//! showing sent — no optimistic success.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  FormField,
  PageHeader,
  RowSkeleton,
  Spinner,
  Text,
  TextField,
} from "@finops/ui";

import { useAttempt } from "../../lib/attempt";
import { formatDate } from "../../lib/dates";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import { paidTo, useBankAccountWords, useBillNumbers, useVendorNames } from "../paying/names";
import {
  commandErrorText,
  getPaymentIntent,
  intentStage,
  lifecycleLabel,
  parseTargets,
  releasePayload,
  runV2Command,
} from "./paymentsLib";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

export function ReleasePaymentPage(): React.JSX.Element {
  const qc = useQueryClient();
  const intentId = params().get("intent");
  const [accountingDate, setAccountingDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [unavailable, setUnavailable] = useState(false);

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? ""),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });

  const attempt = useAttempt("ReleasePage");
  const release = useMutation({
    mutationFn: async () =>
      runV2Command(
        "payments.release",
        releasePayload(intentId!, intentQ.data!.book_id, accountingDate),
        attempt,
        { bookId: intentQ.data!.book_id, back: `/app/money/payments/release?intent=${intentId}` },
      ),
    onSuccess: async (out) => {
      setSubmitError(null);
      await qc.invalidateQueries({ queryKey: workspaceKeys.books() });
      const lifecycle = typeof out.result.lifecycle === "string" ? out.result.lifecycle : null;
      if (lifecycle === "RELEASE_DISABLED") {
        setUnavailable(true);
        return;
      }
      navigate(`/app/money/payments/sent?intent=${intentId}`);
    },
    onError: (e) => setSubmitError(commandErrorText(e)),
  });

  const intent = intentQ.data;
  const vendor = useVendorNames([intent?.party_id]).get(intent?.party_id ?? "");
  const account = useBankAccountWords(intent?.party_id, intent?.beneficiary_id);
  const items = parseTargets(intent?.targets).map((target) => target.open_item_id);
  const billNumbers = useBillNumbers(items, intent?.book_id);
  const numbers = items.flatMap((id) => billNumbers.get(id) ?? []);
  const stage = intentStage(intent?.lifecycle);

  if (!intentId) {
    return (
      <div className="lm-page">
        <PageHeader title="Record payment" />
        <Card>
          <EmptyState
            icon="payments"
            title="No payment selected"
            action={
              <Button size="sm" onClick={() => navigate("/app/tools/payments")}>
                Open payments
              </Button>
            }
          />
        </Card>
      </div>
    );
  }

  if (intentQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Record payment" />
        <ErrorState error={intentQ.error} onRetry={() => intentQ.refetch()} />
      </div>
    );
  }
  if (intentQ.isLoading || !intent) {
    return (
      <div className="lm-page">
        <PageHeader title="Record payment" />
        <Card>
          <RowSkeleton />
        </Card>
      </div>
    );
  }

  const releasable = stage === "approved";

  return (
    <div className="lm-page">
      <PageHeader title="Record payment" />
      <DecisionScaffold
        title={paidTo(vendor)}
        body={
          releasable
            ? "Records the payment and settles its bills. No money is sent: pay it from your bank."
            : undefined
        }
        amount={intent.total}
        currency={intent.currency}
        status={lifecycleLabel(intent.lifecycle)}
        statusTone={releasable ? "accent" : stage === "released" ? "success" : "neutral"}
        notice={
          submitError
            ? { tone: "danger", title: "Not recorded", body: submitError }
            : unavailable
              ? {
                  tone: "warning",
                  title: "Not recorded",
                  body: "This payment was set up for a bank connection that is not available. Prepare it again.",
                }
              : null
        }
        actions={[
          {
            label: "Record payment",
            onPress: () => release.mutate(),
            variant: "primary",
            disabled: !releasable || release.isPending || unavailable,
            loading: release.isPending,
          },
        ]}
      >
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
          {account ? <DecisionKv label="Bank account" value={account} /> : null}
          <DecisionKv
            label="Date"
            value={formatDate(intent.value_date, { dateStyle: "medium" }) ?? "—"}
          />
          {numbers.length > 0 ? (
            <DecisionKv
              label={numbers.length === 1 ? "Bill" : "Bills"}
              value={numbers.join(", ")}
            />
          ) : null}
        </div>
        {releasable ? (
          <FormField label="Accounting date" required style={{ marginTop: 14, maxWidth: 240 }}>
            <TextField
              type="date"
              size="lg"
              value={accountingDate}
              onChange={(e) => setAccountingDate(e.target.value)}
              aria-label="Accounting date"
            />
          </FormField>
        ) : null}
        {release.isPending ? (
          <div style={{ display: "flex", alignItems: "center", gap: 10, marginTop: 14 }}>
            <Spinner />
            <Text variant="small" color="secondary">
              Recording…
            </Text>
          </div>
        ) : null}
        {stage === "released" && !unavailable ? (
          <EmptyState
            icon="check"
            title="Already recorded"
            action={
              <Button
                size="sm"
                onClick={() => navigate(`/app/money/payments/sent?intent=${intentId}`)}
              >
                View payment
              </Button>
            }
          />
        ) : null}
        {stage === "closed" ? (
          <EmptyState icon="warning" title={lifecycleLabel(intent.lifecycle)} />
        ) : null}
      </DecisionScaffold>
    </div>
  );
}
