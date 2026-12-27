//! screen.payment-release (decision, role=releaser) — "Record payment".
//!
//! `payments.release {intent_id, book_id, accounting_date}` posts the approved
//! payment and settles its bills. Nothing is sent, and the screen says so before
//! the button is pressed. Only a payment the person makes themself is recorded
//! here: one for a bank file waits for its run, and says so instead (the server
//! would park it). A lost/unknown command response routes to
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
import { businessToday } from "@finops/api-client";

import { useAttempt } from "../../lib/attempt";
import { formatDate } from "../../lib/dates";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import { paidTo, useBankAccountWords, useBillNumbers, useVendorNames } from "../paying/names";
import {
  getPaymentIntent,
  intentStage,
  parseTargets,
  releasePayload,
  runV2Command,
} from "./paymentsLib";
import {
  MAX_REFERENCE,
  paidHow,
  referenceLabel,
  stateWords,
  stepRefusal,
  wayOf,
} from "../paying/paymentWords";
import { PaymentSentPage } from "./SentPage";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

export function ReleasePaymentPage(): React.JSX.Element {
  const qc = useQueryClient();
  const intentId = params().get("intent");
  const [accountingDate, setAccountingDate] = useState(() => businessToday());
  const [reference, setReference] = useState("");
  const [submitError, setSubmitError] = useState<string | null>(null);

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
        releasePayload(
          intentId!,
          intentQ.data!.book_id,
          accountingDate,
          intentQ.data!.paid_reference ? null : reference.trim() || null,
        ),
        attempt,
        { bookId: intentQ.data!.book_id, back: `/app/money/payments/release?intent=${intentId}` },
      ),
    onSuccess: async () => {
      setSubmitError(null);
      await qc.invalidateQueries({ queryKey: workspaceKeys.books() });
      navigate(`/app/money/payments/sent?intent=${intentId}`);
    },
    onError: (e) => setSubmitError(stepRefusal(e)),
  });

  const intent = intentQ.data;
  const vendor = useVendorNames([intent?.party_id]).get(intent?.party_id ?? "");
  // By hand it goes to no account we know; one prepared before that names one.
  const payee = useBankAccountWords(intent?.party_id, intent?.beneficiary_id);
  const account = intent?.paid_by ? null : payee;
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

  if (wayOf(intent.connector) === "file") return <PaymentSentPage />;

  const releasable = stage === "approved";

  return (
    <div className="lm-page">
      <PageHeader title="Record payment" />
      <DecisionScaffold
        title={paidTo(vendor)}
        body={
          releasable ? "Records the payment and settles its bills. No money is sent." : undefined
        }
        amount={intent.total}
        currency={intent.currency}
        status={stateWords(intent.lifecycle, "self")}
        statusTone={releasable ? "accent" : stage === "released" ? "success" : "neutral"}
        notice={submitError ? { tone: "danger", title: "Not recorded", body: submitError } : null}
        actions={[
          {
            label: "Record payment",
            onPress: () => release.mutate(),
            variant: "primary",
            disabled: !releasable || release.isPending,
            loading: release.isPending,
          },
        ]}
      >
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
          {intent.paid_by ? <DecisionKv label="How it’s paid" value={paidHow(intent)} /> : null}
          {intent.paid_reference ? (
            <DecisionKv label={referenceLabel(intent.paid_by)} value={intent.paid_reference} />
          ) : null}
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
          <div className="mt-4 grid max-w-reading grid-cols-1 gap-4 sm:grid-cols-2">
            <FormField label="Accounting date" required>
              <TextField
                type="date"
                size="lg"
                value={accountingDate}
                onChange={(e) => setAccountingDate(e.target.value)}
                aria-label="Accounting date"
              />
            </FormField>
            {intent.paid_reference ? null : (
              <FormField label={referenceLabel(intent.paid_by)}>
                <TextField
                  size="lg"
                  value={reference}
                  maxLength={MAX_REFERENCE}
                  autoComplete="off"
                  onChange={(e) => setReference(e.target.value)}
                  aria-label={referenceLabel(intent.paid_by)}
                />
              </FormField>
            )}
          </div>
        ) : null}
        {release.isPending ? (
          <div style={{ display: "flex", alignItems: "center", gap: 10, marginTop: 14 }}>
            <Spinner />
            <Text variant="small" color="secondary">
              Recording…
            </Text>
          </div>
        ) : null}
        {stage === "released" ? (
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
          <EmptyState icon="warning" title={stateWords(intent.lifecycle, "self")} />
        ) : null}
      </DecisionScaffold>
    </div>
  );
}
