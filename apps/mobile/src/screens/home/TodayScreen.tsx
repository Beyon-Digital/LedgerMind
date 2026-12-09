//! Today, opened from Home's flame: what is left to do, each row opening where it
//! is done, and the streak of days everything was clear. A read that has not
//! answered is never counted as done.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import {
  dayKey,
  streakWeek,
  type TodayCheck,
  type TodayCheckId,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  Button,
  Card,
  IconChip,
  LedgerIcon,
  NText,
  PressableScale,
  ProgressRing,
  Skeleton,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { useToday } from "../../lib/today-hooks";

const LOOK: Record<TodayCheckId, { icon: IconName; route: string }> = {
  inbox: { icon: "inbox", route: "/tasks" },
  bank: { icon: "bank", route: "/banking/review" },
  collect: { icon: "money-in", route: "/money/incoming" },
  pay: { icon: "money-out", route: "/money/bills" },
};

function CheckRow({ check }: { check: TodayCheck }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const look = LOOK[check.id];
  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel={`${check.name}: ${check.state}`}
      onPress={() => {
        // Close this sheet first, so the page opens over Home.
        router.back();
        router.push(look.route as never);
      }}
      style={styles.check}
    >
      <IconChip icon={look.icon} tone={check.done ? "success" : "accent"} />
      <NText variant="strong" color={colors.textPrimary} style={styles.name}>
        {check.name}
      </NText>
      <NText
        variant="body"
        color={check.done ? colors.positiveDefault : colors.textSecondary}
      >
        {check.state}
      </NText>
      <LedgerIcon
        name={check.done ? "check" : "chevron"}
        size={18}
        color={check.done ? colors.positiveDefault : colors.textTertiary}
      />
    </PressableScale>
  );
}

export function TodayScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const today = useToday();
  const week = streakWeek(today.kept, dayKey(new Date()));
  const days = today.streak === 1 ? "day" : "days";
  return (
    <ScreenShell
      route="/today"
      title="Today"
      headerAction={{
        icon: "close",
        label: "Close",
        onPress: () => router.back(),
      }}
    >
      <Card>
        {today.loading && today.checks.length === 0 ? (
          <View accessibilityLabel="Loading today">
            <Skeleton height={200} />
          </View>
        ) : (
          <>
            <View style={styles.centre}>
              <ProgressRing
                done={today.done}
                // Four parts always, so a part still loading stays open.
                total={4}
                label={`Today: ${today.done} of 4 done`}
              >
                <NText variant="display" color={colors.textPrimary}>
                  {String(today.done)}
                </NText>
                <NText variant="caption" color={colors.textSecondary}>
                  of 4 done
                </NText>
              </ProgressRing>
              {today.allClear ? (
                <NText variant="heading" color={colors.positiveDefault}>
                  All clear
                </NText>
              ) : null}
            </View>
            {today.checks.map((check) => (
              <CheckRow key={check.id} check={check} />
            ))}
          </>
        )}
        {today.failed ? (
          <Button
            variant="secondary"
            accessibilityLabel="Try again: Today"
            onPress={today.retry}
          >
            Try again
          </Button>
        ) : null}
      </Card>
      <Card>
        <View style={styles.streakHead}>
          <LedgerIcon name="flame" size={28} color={colors.accentDefault} />
          <NText
            variant="heading"
            color={colors.textPrimary}
            accessibilityLabel={`${today.streak} day streak`}
          >
            {`${today.streak} ${days} in a row`}
          </NText>
        </View>
        <View style={styles.week}>
          {week.map(({ day, clear }) => {
            const date = new Date(`${day}T12:00:00`);
            return (
              <View
                key={day}
                accessible
                accessibilityLabel={`${date.toLocaleDateString(undefined, { weekday: "long" })}: ${clear ? "all clear" : "not counted"}`}
                style={styles.day}
              >
                <View
                  style={[
                    styles.dot,
                    {
                      backgroundColor: clear
                        ? colors.accentDefault
                        : colors.surfaceSecondary,
                    },
                  ]}
                >
                  {clear ? (
                    <LedgerIcon name="check" size={16} color="#ffffff" />
                  ) : null}
                </View>
                <NText variant="caption" color={colors.textTertiary}>
                  {date.toLocaleDateString(undefined, { weekday: "narrow" })}
                </NText>
              </View>
            );
          })}
        </View>
      </Card>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  centre: { alignItems: "center", gap: 10, marginBottom: 12 },
  check: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 60,
  },
  name: { flex: 1 },
  streakHead: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    marginBottom: 14,
  },
  week: { flexDirection: "row", justifyContent: "space-between" },
  day: { alignItems: "center", gap: 6 },
  dot: {
    width: 34,
    height: 34,
    borderRadius: 17,
    alignItems: "center",
    justifyContent: "center",
  },
});
