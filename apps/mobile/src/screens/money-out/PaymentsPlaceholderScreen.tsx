import React from "react";
import { useRouter } from "expo-router";

import { Button, EmptyState } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";

/** Placeholder for the payments lane (screen.payment-* — owned by the
 * money-out payments phase, not this lane). */
export function PaymentsPlaceholderScreen(): React.JSX.Element {
  const router = useRouter();
  return (
    <ScreenShell title="Payments">
      <EmptyState
        title="The payments lane is shipping"
        body="Payment preparation, approval, release, and settlement land here with the payments phase of the redesign."
        action={
          <Button
            variant="secondary"
            onPress={() => router.push("/money/bills" as never)}
          >
            Back to bills
          </Button>
        }
      />
    </ScreenShell>
  );
}
