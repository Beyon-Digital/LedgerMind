//! Coming up (requirements 4.1 to 4.5, 9.2): what the books date ahead, for the
//! next 14 days, and anything already overdue. The server derives every item
//! from the books and orders them by date, kind and id; a person never sees a
//! guessed date. Each item opens its record, and offers Copilot the record or,
//! for a document the books expect, the chance to hand it over. Mirrors the web
//! section.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import {
  formatAmount,
  groupByDay,
  isRecordKind,
  recordLabel,
  type ComingUpItem,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  IconButton,
  Notice,
  NText,
  PressableScale,
  RowSkeleton,
  useTheme,
  SectionTitle,
} from "@finops/ui-native";

import { askRoute } from "../../lib/ask-context";
import { COMING_UP_DAYS, useComingUp } from "../../lib/coming-up-hooks";
import { openRoute } from "../../lib/surface-routes";
import { queryError } from "../../lib/ui-hooks";

/** The item's date as a calendar leaf: the day large over its month. */
function DayTile({
  date,
  overdue,
}: {
  date: string;
  overdue: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const day = new Date(`${date}T00:00:00Z`);
  const ink = overdue ? colors.dangerDefault : colors.textPrimary;
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.leaf, { backgroundColor: colors.surfaceSecondary }]}
    >
      <NText variant="heading" color={ink}>
        {String(day.getUTCDate())}
      </NText>
      <NText variant="caption" color={ink}>
        {day.toLocaleDateString(undefined, { month: "short", timeZone: "UTC" })}
      </NText>
    </View>
  );
}

/** One dated thing: the row opens it; Copilot and "add the document" are the
 * small buttons beside it. */
export function ComingRow({ item }: { item: ComingUpItem }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  const route = openRoute(item.open);
  const record = item.record;
  const kind = record && isRecordKind(record.kind) ? record.kind : null;
  return (
    <Card>
      <View style={styles.row}>
        <PressableScale
          accessibilityRole={route ? "button" : undefined}
          accessibilityLabel={route ? `Open: ${item.title}` : undefined}
          disabled={!route}
          onPress={() => router.push(route as never)}
          style={styles.opens}
        >
          <DayTile date={item.date} overdue={item.overdue} />
          <View style={styles.words}>
            <NText
              variant="strong"
              color={colors.textPrimary}
              numberOfLines={2}
            >
              {item.title}
            </NText>
            <View style={styles.facts}>
              {amount ? (
                <NText variant="strong" color={colors.textPrimary}>
                  {amount}
                </NText>
              ) : null}
              {item.overdue ? <Badge tone="danger">Overdue</Badge> : null}
              <NText variant="small" color={colors.textTertiary}>
                {item.when_words}
              </NText>
            </View>
          </View>
        </PressableScale>
        {item.offer === "hand_copilot_document" ? (
          <IconButton
            icon="upload"
            accessibilityLabel={`Add the document: ${item.title}`}
            onPress={() => router.push("/money/documents/new" as never)}
          />
        ) : null}
        {record && kind ? (
          <IconButton
            icon="sparkles"
            accessibilityLabel={`Ask Copilot: ${item.title}`}
            onPress={() =>
              router.push(
                askRoute({
                  kind,
                  id: record.id,
                  label: recordLabel(item.title),
                }) as never,
              )
            }
          />
        ) : null}
      </View>
    </Card>
  );
}

export function ComingUp({
  hideEmpty = false,
}: {
  /** Shown only once it has something to show: a new business. */
  hideEmpty?: boolean;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  const router = useRouter();
  const query = useComingUp();
  const items = query.data?.items ?? [];
  if (hideEmpty && !query.isError && items.length === 0) return null;
  return (
    <View style={{ gap: 10 }}>
      <SectionTitle icon="calendar" title="Coming up" />
      {query.isError ? (
        <View style={{ gap: 8 }}>
          <Notice tone="danger">
            {`Couldn’t load what is coming up. ${queryError(query.error)}`}
          </Notice>
          <Button variant="secondary" onPress={() => void query.refetch()}>
            Try again
          </Button>
        </View>
      ) : query.isLoading ? (
        <View
          accessibilityLabel="Loading what is coming up"
          style={{ gap: 10 }}
        >
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : items.length === 0 ? (
        <Card>
          <EmptyState
            icon="calendar"
            title={`Nothing is due in the next ${COMING_UP_DAYS} days`}
            action={
              <Button
                variant="ghost"
                onPress={() => router.push("/money/documents/new" as never)}
              >
                Add a document
              </Button>
            }
          />
        </Card>
      ) : (
        <View style={{ gap: 14 }}>
          {groupByDay(items).map((group) => (
            <View key={group.heading} style={{ gap: 8 }}>
              <NText
                variant="label"
                color={colors.textSecondary}
                accessibilityRole="header"
              >
                {group.heading}
              </NText>
              {group.items.map((item) => (
                <ComingRow key={item.key} item={item} />
              ))}
            </View>
          ))}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: 6 },
  opens: { flex: 1, flexDirection: "row", alignItems: "center", gap: 12 },
  leaf: {
    width: 56,
    height: 60,
    borderRadius: 14,
    alignItems: "center",
    justifyContent: "center",
  },
  words: { flex: 1, minWidth: 0, gap: 4 },
  facts: {
    flexDirection: "row",
    flexWrap: "wrap",
    alignItems: "center",
    gap: 8,
  },
});
