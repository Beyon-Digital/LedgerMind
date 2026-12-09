import React from "react";
import { CardShell, EmptyState } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";

export function MessagesScreen(): React.JSX.Element {
  return (
    <ScreenShell route="/messages" title="Messages">
      <CardShell title="Messages" subtitle="Conversations tied to the work">
        <EmptyState
          icon="message"
          title="No messages yet"
          body="Start a conversation from a record when there is someone to involve."
        />
      </CardShell>
    </ScreenShell>
  );
}
