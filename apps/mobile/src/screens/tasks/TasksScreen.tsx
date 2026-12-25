import React, { useCallback, useEffect, useState } from "react";
import { useFocusEffect, useLocalSearchParams, useRouter } from "expo-router";
import { View } from "react-native";
import { Badge, Button, Segmented } from "@finops/ui-native";

import { useInboxState, useMarkSeen } from "../../lib/inbox-hooks";
import { useNeedsYouPages } from "../../lib/needs-you-hooks";
import { ScreenShell } from "../../components/shell";
import { DoneForYou } from "../home/DoneForYou";
import { NeedsYouList } from "./NeedsYouList";
import { SetupNeeds, useSetupNeeds } from "./SetupNeeds";
import { WaitingPayments, useWaitingPayments } from "./WaitingToRecord";

/** Inbox (requirement 2.3) — two tabs. "Needs you" is the full list from the
 * one server read: approvals the person may decide, work they can act on, their
 * own chat and automatic-run proposals and pending AI suggestions, newest first.
 * Each row decides inline by the path the server names; a held AI approval can
 * only be rejected, and "Ask Copilot to do it" is the way to have it done.
 * "Done for you" is what the policy let Copilot do, with Undo, Correct and
 * "Looks right". Opening the Inbox moves the person's seen-through time forward
 * (it hides nothing), and rows that arrived after they last looked say "New". */
export function TasksScreen(): React.JSX.Element {
  const router = useRouter();
  const params = useLocalSearchParams<{ tab?: string }>();
  const [tab, setTab] = useState<"needs" | "done">(
    params?.tab === "done" ? "done" : "needs",
  );
  const needs = useNeedsYouPages();
  const setup = useSetupNeeds();
  const waiting = useWaitingPayments();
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
    <ScreenShell route="/tasks" title="Inbox">
      <Segmented<"needs" | "done">
        value={tab}
        onChange={setTab}
        options={[
          { value: "needs", label: "Needs you" },
          { value: "done", label: "Done for you" },
        ]}
      />
      {tab === "done" ? (
        <DoneForYou />
      ) : (
        <>
          {needs.count > 0 ? (
            <View style={{ alignSelf: "flex-end" }}>
              <Badge tone="neutral">{`${needs.count} waiting`}</Badge>
            </View>
          ) : null}
          {/* With steps still to do, nobody is all caught up. */}
          {setup.length + waiting.items.length > 0 &&
          !needs.loading &&
          !needs.failed &&
          needs.items.length === 0 ? null : (
            <NeedsYouList
              state={needs}
              seenThrough={seenAtOpen}
              emptyTitle="You’re all caught up"
              emptyAction={
                <Button
                  variant="secondary"
                  onPress={() => router.push("/money/documents/new" as never)}
                >
                  Add a document
                </Button>
              }
            />
          )}
          <WaitingPayments state={waiting} />
          <SetupNeeds needs={setup} />
        </>
      )}
    </ScreenShell>
  );
}
