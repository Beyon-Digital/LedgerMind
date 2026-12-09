//! Choose how stock is valued. Shown wherever stock is set up and no method is
//! active yet: movements stay refused until one is chosen. Weighted average is
//! the only method the server accepts today.

import React from "react";
import { View } from "react-native";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Kv, SectionTitle } from "@finops/ui-native";

import {
  chooseCostingMethod,
  COSTING_METHOD,
  refusalSentence,
  suiteKeys,
  useAttempt,
  useCan,
} from "../../lib/items";
import { useActiveTenant } from "../../lib/ui-hooks";
import { InlineError } from "../items/parts";

export function CostingMethodSetup({
  bookId,
}: {
  bookId: string;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const can = useCan();
  const attempt = useAttempt("costing");
  const save = useMutation({
    meta: { success: "Costing method set" },
    mutationFn: () => chooseCostingMethod(bookId, attempt.key()),
    onSuccess: () => {
      attempt.settle();
      return client.invalidateQueries({ queryKey: suiteKeys(tenant).root });
    },
    onError: (reason) => attempt.settle(reason),
  });

  return (
    <View style={{ gap: 8 }}>
      <SectionTitle icon="accounting" title="Choose how stock is valued" />
      <Kv label="Costing method" value={COSTING_METHOD.label} />
      <InlineError
        message={
          save.error
            ? refusalSentence(
                save.error,
                "The costing method could not be set. Try again.",
              )
            : null
        }
      />
      {can("inventory.costing_policy.set") ? (
        <Button
          variant="secondary"
          loading={save.isPending}
          onPress={() => save.mutate()}
        >
          Set costing method
        </Button>
      ) : null}
    </View>
  );
}
