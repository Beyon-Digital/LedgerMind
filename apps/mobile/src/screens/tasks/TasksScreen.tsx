import React, { useCallback, useEffect, useState } from "react";
import { View } from "react-native";
import { useFocusEffect, useRouter } from "expo-router";
import { Badge, Button, NText, useTheme } from "@finops/ui-native";

import { useInboxState, useMarkSeen } from "../../lib/inbox-hooks";
import { useNeedsYouPages } from "../../lib/needs-you-hooks";
import { ScreenShell } from "../../components/shell";
import { NeedsYouList } from "./NeedsYouList";

/** Tasks (requirements 2.1 to 2.10, 9.3) — the full Needs you list from the one
 * server read: approvals the person may decide, work they can act on, their own
 * chat and automatic-run proposals and pending AI suggestions, newest first.
 * Each row decides inline by the path the server names; a held AI approval can
 * only be rejected, and "Ask Copilot to do it" is the way to have it done.
 * Opening the tab moves the person's seen-through time forward (it hides
 * nothing), and rows that arrived after they last looked say "New". */
export function TasksScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const needs = useNeedsYouPages();
  const inbox = useInboxState();
  const markSeen = useMarkSeen();
  const { refetch: refetchInbox } = inbox;
  const { mutate: markSeenThrough } = markSeen;

  // When the tab is focused, read the badge's state afresh, and once it has
  // answered, remember what was new on arrival and move the cursor forward.
  const [armed, setArmed] = useState(false);
  const [seenAtOpen, setSeenAtOpen] = useState<string | null | undefined>(
    undefined,
  );
  useFocusEffect(
    useCallback(() => {
      setArmed(true);
      void refetchInbox();
      return () => setArmed(false);
    }, [refetchInbox]),
  );
  const state = inbox.data;
  useEffect(() => {
    if (!armed || !state || inbox.isFetching) return;
    setArmed(false);
    setSeenAtOpen(state.seen_through);
    const newest = state.newest[0];
    if (newest && state.unseen_count > 0) markSeenThrough(newest.created_at);
  }, [armed, state, inbox.isFetching, markSeenThrough]);

  return (
    <ScreenShell title="Tasks">
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <NText
          variant="heading"
          color={colors.textPrimary}
          style={{ flex: 1 }}
          accessibilityRole="header"
        >
          Needs you
        </NText>
        {needs.count > 0 ? (
          <Badge tone="neutral">{`${needs.count} waiting`}</Badge>
        ) : null}
      </View>
      <NeedsYouList
        state={needs}
        seenThrough={seenAtOpen}
        emptyTitle="You’re all caught up"
        emptyBody="Bills to approve, bank transactions to match, and document reviews will appear here when they need your attention."
        emptyAction={
          <Button
            variant="secondary"
            onPress={() => router.push("/money/documents/new" as never)}
          >
            Add a document
          </Button>
        }
      />
    </ScreenShell>
  );
}
