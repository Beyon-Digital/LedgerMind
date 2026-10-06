import { Button, EmptyState, PageHeader } from "@finops/ui";
import { navigate } from "../../lib/router";

/** Placeholder for the payments lane (screen.payment-* — owned by the
 * money-out payments phase, not this lane). Bill-approved's payment CTA
 * lands here so the handoff route is stable. */
export function PaymentsPlaceholderPage(): React.JSX.Element {
  return (
    <div className="lm-page">
      <PageHeader
        title="Payments"
        subtitle="Prepare, approve, release — each a separate guarded step."
      />
      <EmptyState
        icon="wallet"
        title="The payments lane is shipping"
        body="Payment preparation, approval, release, and settlement land here with the payments phase of the redesign."
        action={
          <Button variant="secondary" onClick={() => navigate("/app/money/bills")}>
            Back to bills
          </Button>
        }
      />
    </div>
  );
}
