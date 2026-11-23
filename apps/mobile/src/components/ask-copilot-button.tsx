import React from "react";
import { useRouter } from "expo-router";
import { Button } from "@finops/ui-native";

import { askRoute, type AskRecord } from "../lib/ask-context";

/** "Ask Copilot" on a record screen (requirement 9.4): opens the Ask tab with the
 * record as context. A secondary action, never the screen's primary. It shows
 * nothing until the record has loaded, because the label names it. */
export function AskCopilotButton({
  record,
  beforeOpen,
}: {
  record: AskRecord | null;
  /** Runs just before the Ask tab opens: a sheet that holds the button closes
   * itself here, because a native modal would stay above the next screen. */
  beforeOpen?: () => void;
}): React.JSX.Element | null {
  const router = useRouter();
  if (!record) return null;
  return (
    <Button
      variant="secondary"
      icon="sparkles"
      size="md"
      hitSlop={4}
      accessibilityLabel={`Ask Copilot about ${record.label}`}
      onPress={() => {
        beforeOpen?.();
        router.push(askRoute(record) as never);
      }}
    >
      Ask Copilot
    </Button>
  );
}
