//! A refused one-step entry in plain words, with the way forward when there is
//! one.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { Button, Notice } from "@finops/ui-native";

import { paymentRefusal } from "../../lib/payment-confirm";
import { purchaseRefusal } from "../../lib/purchase-facts";
import { oneStepRefusal, REFUSAL_WORDS } from "../../lib/standard";
import { queryError } from "../../lib/ui-hooks";

export function RefusalNotice({
  error,
  hint,
  onLeave,
  onBill,
}: {
  error: unknown;
  /** What to do about "already in the books", where there is something to do. */
  hint?: string;
  /** Closes whatever is over the screen before leaving it. */
  onLeave?: () => void;
  /** Opens a new bill with what was typed; an empty one when left out. */
  onBill?: () => void;
}): React.JSX.Element {
  const router = useRouter();
  const refusal = oneStepRefusal(error);
  const words = refusal
    ? REFUSAL_WORDS[refusal]
    : (purchaseRefusal(error) ?? paymentRefusal(error) ?? queryError(error));
  return (
    <View style={{ gap: 8 }}>
      <Notice tone="danger">
        {refusal === "recorded" && hint ? `${words} ${hint}` : words}
      </Notice>
      {refusal === "second_person" ? (
        <Button
          variant="secondary"
          onPress={() => {
            onLeave?.();
            if (onBill) onBill();
            else router.push("/purchases/bills/new" as never);
          }}
        >
          Enter as a bill
        </Button>
      ) : null}
    </View>
  );
}
