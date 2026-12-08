//! "This month is locked": a posting the server refused for a closed period. Its
//! reason is shown as given, and the only ways on are back to the record or into
//! the close checklist. Nothing is retried from here.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, EmptyState } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { backRoute } from "../../lib/settings";

export function PeriodBlockedScreen(): React.JSX.Element {
  const router = useRouter();
  const { reason, back } = useLocalSearchParams<{
    reason?: string;
    back?: string;
  }>();
  return (
    <ScreenShell route="/recovery/period-blocked" title="This month is locked">
      <EmptyState
        icon="clock"
        title="Posting is blocked"
        body={
          reason ||
          "Post into an open period, or ask someone with close access for an authorized adjustment."
        }
        action={
          <View style={{ gap: 8 }}>
            <Button
              icon="close-period"
              onPress={() => router.push("/close" as never)}
            >
              Open close checklist
            </Button>
            <Button
              variant="secondary"
              onPress={() => router.replace(backRoute(back) as never)}
            >
              Back
            </Button>
          </View>
        }
      />
    </ScreenShell>
  );
}
