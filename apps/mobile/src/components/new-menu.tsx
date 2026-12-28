//! Add: one large action that takes a photo or a file of anything, the five
//! things this person makes most, and the rest behind one row. A row the role
//! may not use is not offered.

import React, { useEffect, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { radius } from "@finops/design-tokens";
import {
  AreaFill,
  Card,
  LedgerIcon,
  NText,
  PressableScale,
  haptic,
  useTheme,
} from "@finops/ui-native";

import { NEW_GROUPS, SCAN_ID, type NewItem } from "../lib/nav";
import {
  countNewUse,
  firstNew,
  readNewUsage,
  type NewUsage,
} from "../lib/new-usage";
import { useDeniedOperations } from "../lib/settings";
import { useActiveTenant } from "../lib/ui-hooks";
import { PlaceRow } from "./place-row";

function ScanCard({
  entry,
  onPress,
}: {
  entry: NewItem;
  onPress: () => void;
}): React.JSX.Element {
  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel="Scan or upload"
      accessibilityHint={entry.about}
      onPress={() => {
        haptic.selection();
        onPress();
      }}
      style={styles.scan}
    >
      <AreaFill area="today" />
      <View style={styles.scanIcon}>
        <LedgerIcon name={entry.icon} size={30} color="#ffffff" />
      </View>
      <View style={styles.words}>
        <NText variant="title" color="#ffffff">
          Scan or upload
        </NText>
        <NText variant="body" color="#ffffff">
          {entry.about}
        </NText>
      </View>
    </PressableScale>
  );
}

export function NewMenu({
  onChoose,
}: {
  /** Closes whatever holds the menu before the screen opens. */
  onChoose?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const denied = useDeniedOperations();
  const [usage, setUsage] = useState<NewUsage>({});
  const [all, setAll] = useState(false);

  // Read when the menu opens, so no row moves under the finger.
  useEffect(() => {
    let live = true;
    void readNewUsage(tenant).then((read) => {
      if (live) setUsage(read);
    });
    return () => {
      live = false;
    };
  }, [tenant]);

  const open = (entry: NewItem) => {
    void countNewUse(tenant, entry.id);
    onChoose?.();
    router.push(entry.route as never);
  };

  const offered = NEW_GROUPS.flatMap((group) => group.items).filter(
    (entry) => !denied.data?.has(entry.operation),
  );
  const scan = offered.find((entry) => entry.id === SCAN_ID);
  const rows = offered.filter((entry) => entry !== scan);
  const first = firstNew(usage, rows);
  const rest = NEW_GROUPS.map((group) => ({
    ...group,
    items: group.items.filter(
      (entry) => rows.includes(entry) && !first.includes(entry),
    ),
  })).filter((group) => group.items.length > 0);

  const row = (group: string, entry: NewItem) => (
    <PlaceRow
      key={entry.id}
      testID={`${group}-${entry.id}`}
      icon={entry.icon}
      area={entry.area}
      name={entry.label}
      about={entry.about}
      onPress={() => open(entry)}
    />
  );

  return (
    <View style={styles.groups}>
      {scan ? <ScanCard entry={scan} onPress={() => open(scan)} /> : null}
      {first.length > 0 ? (
        <Card style={styles.rows}>
          {first.map((entry) => row("first", entry))}
        </Card>
      ) : null}
      {rest.length > 0 ? (
        <Card style={styles.rows}>
          <PlaceRow
            icon="more"
            area="settings"
            name="Everything else"
            more={{ open: all }}
            onPress={() => setAll((was) => !was)}
          />
          {all
            ? rest.map((group) => (
                <View key={group.id}>
                  <NText
                    variant="label"
                    color={colors.textSecondary}
                    accessibilityRole="header"
                    style={styles.heading}
                  >
                    {group.label}
                  </NText>
                  {group.items.map((entry) => row(group.id, entry))}
                </View>
              ))
            : null}
        </Card>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  groups: { gap: 14 },
  rows: { paddingVertical: 8 },
  heading: { marginTop: 14, marginBottom: 2 },
  scan: {
    flexDirection: "row",
    alignItems: "center",
    gap: 16,
    padding: 20,
    minHeight: 112,
    borderRadius: radius.card,
    overflow: "hidden",
  },
  scanIcon: {
    width: 56,
    height: 56,
    borderRadius: 18,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: "rgba(255,255,255,0.2)",
  },
  words: { flex: 1, minWidth: 0, gap: 2 },
});
