//! Home's one card that says what to do now, with its one button.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import {
  Button,
  Card,
  IconChip,
  NText,
  Skeleton,
  useTheme,
} from "@finops/ui-native";

import type { NextStep } from "./next-step";

export function NextStepCard({ step }: { step: NextStep }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  return (
    <Card style={styles.card}>
      <View style={styles.head}>
        <IconChip icon={step.icon} size="lg" tone="accent" />
        <View style={styles.words}>
          <NText
            variant="title"
            accessibilityRole="header"
            color={colors.textPrimary}
          >
            {step.title}
          </NText>
          {step.detail ? (
            <NText variant="body" color={colors.textSecondary}>
              {step.detail}
            </NText>
          ) : null}
        </View>
      </View>
      <Button block size="lg" onPress={() => router.push(step.route as never)}>
        {step.action}
      </Button>
    </Card>
  );
}

/** The same card before its reads answer, in the same room. */
export function NextStepSkeleton(): React.JSX.Element {
  return (
    <View
      accessible
      accessibilityRole="progressbar"
      accessibilityLabel="Loading what to do next"
    >
      <Card style={styles.card}>
        <View style={styles.head}>
          <Skeleton width={56} height={56} radius="md" />
          <View style={styles.words}>
            <Skeleton height={22} width="70%" />
            <Skeleton height={14} width="50%" />
          </View>
        </View>
        <Skeleton height={48} radius="control" />
      </Card>
    </View>
  );
}

const styles = StyleSheet.create({
  card: { gap: 18, padding: 20 },
  head: { flexDirection: "row", alignItems: "center", gap: 14 },
  words: { flex: 1, minWidth: 0, gap: 4 },
});
