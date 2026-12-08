//! Home's hero (ADR-0017): a ring that closes as the day is cleared, the streak
//! of closed days, and one large row per thing left, each opening where it is
//! done. A read that has not answered is never counted as done.

import React, { useEffect, useRef } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { SymbolView } from "expo-symbols";
import type { TodayCheck, TodayCheckId } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  Button,
  Card,
  IconChip,
  NText,
  PressableScale,
  ProgressRing,
  Skeleton,
  SuccessMark,
  Symbol,
  haptic,
  useTheme,
} from "@finops/ui-native";

import { useToday } from "../../lib/today-hooks";

const LOOK: Record<TodayCheckId, { icon: IconName; route: string }> = {
  inbox: { icon: "inbox", route: "/tasks" },
  bank: { icon: "bank", route: "/banking/review" },
  collect: { icon: "money-in", route: "/money/incoming" },
  pay: { icon: "money-out", route: "/money/bills" },
};

function Flame({ days }: { days: number }): React.JSX.Element {
  const { colors } = useTheme();
  const lit = days > 0;
  return (
    <View
      accessible
      accessibilityLabel={lit ? `${days} day streak` : "No streak yet"}
      style={[styles.flame, { backgroundColor: colors.surfaceSecondary }]}
    >
      <SymbolView
        name={{
          ios: lit ? "flame.fill" : "flame",
          android: "local_fire_department",
        }}
        size={22}
        tintColor={lit ? colors.accentDefault : colors.textTertiary}
      />
      <NText variant="heading" color={colors.textPrimary}>
        {String(days)}
      </NText>
      <NText variant="caption" color={colors.textSecondary}>
        {days === 1 ? "day" : "days"}
      </NText>
    </View>
  );
}

function CheckRow({ check }: { check: TodayCheck }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const look = LOOK[check.id];
  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel={`${check.name}: ${check.state}`}
      onPress={() => router.push(look.route as never)}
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
      <Symbol
        name={check.done ? "check" : "chevron"}
        size={18}
        color={check.done ? colors.positiveDefault : colors.textTertiary}
      />
    </PressableScale>
  );
}

export function TodayCard(): React.JSX.Element {
  const { colors } = useTheme();
  const today = useToday();
  const celebrated = useRef(false);

  useEffect(() => {
    if (!today.allClear) {
      celebrated.current = false;
    } else if (!celebrated.current) {
      celebrated.current = true;
      haptic.success();
    }
  }, [today.allClear]);

  if (today.loading && today.checks.length === 0)
    return (
      <Card>
        <View accessibilityLabel="Loading today">
          <Skeleton height={180} />
        </View>
      </Card>
    );

  const left = today.total - today.done;
  return (
    <Card>
      <View style={styles.top}>
        <ProgressRing
          done={today.done}
          // Four parts always, so a part still loading stays visibly open.
          total={4}
          label={`Today: ${today.done} of 4 done`}
        >
          {today.allClear ? (
            <SuccessMark size={64} />
          ) : (
            <>
              <NText variant="display" color={colors.textPrimary}>
                {String(today.done)}
              </NText>
              <NText variant="caption" color={colors.textSecondary}>
                of 4 done
              </NText>
            </>
          )}
        </ProgressRing>
        <View style={styles.side}>
          <NText variant="heading" color={colors.textPrimary}>
            {today.allClear
              ? "All clear"
              : left > 0
                ? `${left} to go`
                : "Today"}
          </NText>
          <Flame days={today.streak} />
        </View>
      </View>
      {today.allClear ? null : (
        <View style={styles.checks}>
          {today.checks.map((check) => (
            <CheckRow key={check.id} check={check} />
          ))}
        </View>
      )}
      {today.failed ? (
        <Button
          variant="secondary"
          accessibilityLabel="Try again: Today"
          onPress={today.retry}
          style={styles.retry}
        >
          Try again
        </Button>
      ) : null}
    </Card>
  );
}

const styles = StyleSheet.create({
  top: { flexDirection: "row", alignItems: "center", gap: 18 },
  side: { flex: 1, gap: 12, alignItems: "flex-start" },
  flame: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderRadius: 999,
    paddingVertical: 8,
    paddingHorizontal: 14,
  },
  checks: { marginTop: 16, gap: 4 },
  check: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 56,
  },
  name: { flex: 1 },
  retry: { marginTop: 12 },
});
