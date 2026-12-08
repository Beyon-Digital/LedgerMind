//! Needs you on Home (requirement 2.1): the first five rows and how many wait in
//! all, and nothing at all when nothing waits. The Inbox shows every row.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { Badge, Button, SectionTitle } from "@finops/ui-native";

import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { NeedsYouList } from "../tasks/NeedsYouList";

export function NeedsYou(): React.JSX.Element | null {
  const router = useRouter();
  const state = useNeedsYouPreview();
  if (!state.loading && !state.failed && state.items.length === 0) return null;
  return (
    <View style={{ gap: 10 }}>
      <SectionTitle
        icon="inbox"
        title="Needs you"
        aside={
          state.count > 0 ? (
            <Badge tone="neutral">{`${state.count} waiting`}</Badge>
          ) : null
        }
      />
      {/* The empty title never shows: the section hides instead. */}
      <NeedsYouList compact state={state} emptyTitle="Nothing is waiting" />
      {state.count > state.items.length ? (
        <Button
          variant="secondary"
          onPress={() => router.push("/tasks" as never)}
        >
          {`See all ${state.count}`}
        </Button>
      ) : null}
    </View>
  );
}
