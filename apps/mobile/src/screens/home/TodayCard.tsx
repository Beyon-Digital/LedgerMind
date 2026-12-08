//! Home's hero (ADR-0017): on the brand's colour, a ring that closes as the day
//! is cleared, the streak of closed days, and a pill for each thing left that
//! opens where it is done. A read that has not answered is never done.

import React, { useEffect, useRef } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import type { TodayCheck, TodayCheckId } from "@finops/api-client";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import {
  AreaFill,
  AreaTile,
  Button,
  LedgerIcon,
  NText,
  PressableScale,
  ProgressRing,
  SuccessMark,
  haptic,
  useTheme,
} from "@finops/ui-native";

import { useToday } from "../../lib/today-hooks";

const LOOK: Record<
  TodayCheckId,
  { icon: IconName; area: AreaName; route: string }
> = {
  inbox: { icon: "inbox", area: "tax", route: "/tasks" },
  bank: { icon: "bank", area: "banking", route: "/banking/review" },
  collect: { icon: "money-in", area: "sales", route: "/money/incoming" },
  pay: { icon: "money-out", area: "purchases", route: "/money/bills" },
};

const WHITE = "#ffffff";

function greeting(hour: number): string {
  if (hour < 12) return "Good morning";
  return hour < 17 ? "Good afternoon" : "Good evening";
}

function Flame({ days }: { days: number }): React.JSX.Element {
  return (
    <View
      accessible
      accessibilityLabel={days > 0 ? `${days} day streak` : "No streak yet"}
      style={styles.flame}
    >
      <LedgerIcon name="flame" size={22} color={WHITE} />
      <NText variant="heading" color={WHITE}>
        {String(days)}
      </NText>
      <NText variant="caption" color={WHITE}>
        {days === 1 ? "day" : "days"}
      </NText>
    </View>
  );
}

/** One thing left to do, on its own white pill over the colour. */
function CheckRow({ check }: { check: TodayCheck }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const look = LOOK[check.id];
  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel={`${check.name}: ${check.state}`}
      onPress={() => {
        haptic.selection();
        router.push(look.route as never);
      }}
      style={[styles.check, { backgroundColor: colors.surfacePrimary }]}
    >
      <AreaTile name={look.icon} area={look.area} size={40} />
      <NText variant="strong" color={colors.textPrimary} style={styles.name}>
        {check.name}
      </NText>
      <NText
        variant="label"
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

export function TodayCard(): React.JSX.Element {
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

  const left = today.total - today.done;
  const loading = today.loading && today.checks.length === 0;
  return (
    <View style={styles.hero}>
      <AreaFill area="today" />
      <View style={styles.top}>
        <View style={styles.side}>
          <NText variant="label" color={WHITE}>
            {greeting(new Date().getHours())}
          </NText>
          <NText variant="display" color={WHITE}>
            {loading
              ? "…"
              : today.allClear
                ? "All clear"
                : left > 0
                  ? `${left} to go`
                  : "Today"}
          </NText>
          <Flame days={today.streak} />
        </View>
        <ProgressRing
          done={today.done}
          // Four parts always, so a part still loading stays visibly open.
          total={4}
          size={132}
          stroke={15}
          color={WHITE}
          track="rgba(255,255,255,0.25)"
          label={`Today: ${today.done} of 4 done`}
        >
          {today.allClear ? (
            <SuccessMark size={56} color={WHITE} />
          ) : (
            <NText variant="display" color={WHITE}>
              {String(today.done)}
            </NText>
          )}
        </ProgressRing>
      </View>
      {today.allClear ? null : (
        <View style={styles.checks}>
          {today.checks
            .filter((check) => !check.done)
            .map((check) => (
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
    </View>
  );
}

const styles = StyleSheet.create({
  hero: { borderRadius: 32, overflow: "hidden", padding: 20 },
  top: { flexDirection: "row", alignItems: "center", gap: 14 },
  side: { flex: 1, gap: 8, alignItems: "flex-start" },
  flame: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderRadius: 999,
    paddingVertical: 8,
    paddingHorizontal: 14,
    backgroundColor: "rgba(255,255,255,0.2)",
  },
  checks: { marginTop: 18, gap: 8 },
  check: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    borderRadius: 20,
    padding: 10,
    paddingRight: 14,
  },
  name: { flex: 1 },
  retry: { marginTop: 12 },
});
