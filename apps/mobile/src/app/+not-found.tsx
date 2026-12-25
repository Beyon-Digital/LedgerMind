//! A link to a place this app does not have: said plainly, with the way home.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { Button, EmptyState, useTheme } from "@finops/ui-native";

export default function NotFound(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  return (
    <View style={[styles.page, { backgroundColor: colors.bgBase }]}>
      <EmptyState
        icon="search"
        title="This page isn’t here"
        action={
          <Button onPress={() => router.replace("/home" as never)}>
            Go home
          </Button>
        }
      />
    </View>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1, justifyContent: "center" },
});
