//! Needs you on Home (requirements 2.1 and 9.2): the first five rows and how
//! many wait in all. Tasks shows every row.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { Badge, Button, NText, useTheme } from "@finops/ui-native";

import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { NeedsYouList } from "../tasks/NeedsYouList";

export function NeedsYou(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const state = useNeedsYouPreview();
  return (
    <View style={{ gap: 10 }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <NText
          variant="heading"
          color={colors.textPrimary}
          style={{ flex: 1 }}
          accessibilityRole="header"
        >
          Needs you
        </NText>
        {state.count > 0 ? (
          <Badge tone="neutral">{`${state.count} waiting`}</Badge>
        ) : null}
      </View>
      <NeedsYouList
        compact
        state={state}
        emptyTitle="Nothing is waiting on you"
        emptyBody="Reviews and approvals will appear here when they need your attention."
        emptyAction={
          <Button
            variant="ghost"
            onPress={() => router.push("/money/documents/new" as never)}
          >
            Add a document
          </Button>
        }
      />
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
