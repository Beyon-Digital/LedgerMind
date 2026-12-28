//! Where a signed-in person with no workspace lands: make one, or join one. A
//! firm's own people can have clients to open before any books of their own.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { Button, EmptyState, useTheme } from "@finops/ui-native";

import { signOut } from "../lib/auth";
import { useFirms } from "../lib/firm";

export function NoWorkspace(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const inFirm = (useFirms().data?.length ?? 0) > 0;
  const open = (path: string) => () => router.push(path as never);
  return (
    <View style={[styles.page, { backgroundColor: colors.bgBase }]}>
      <EmptyState
        illustration="welcome"
        title="No workspace yet"
        action={
          <View style={styles.actions}>
            <Button block size="lg" onPress={open("/onboarding")}>
              Create a workspace
            </Button>
            <Button block variant="secondary" onPress={open("/join")}>
              Join with an invite
            </Button>
            {inFirm ? (
              <Button block variant="secondary" onPress={open("/firm")}>
                Clients
              </Button>
            ) : null}
            <Button
              variant="ghost"
              style={styles.quiet}
              onPress={() => void signOut()}
            >
              Sign out
            </Button>
          </View>
        }
      />
    </View>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1, justifyContent: "center", paddingHorizontal: 24 },
  actions: { alignSelf: "stretch", minWidth: 260, gap: 10 },
  quiet: { alignSelf: "center" },
});
