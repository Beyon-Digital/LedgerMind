//! Coming up (requirements 4.1 to 4.5, 9.2): what the books date ahead, for the
//! next 14 days, and anything already overdue. The server derives every item
//! from the books and orders them by date, kind and id; a person never sees a
//! guessed date. Each item opens its record, and offers Copilot the record or,
//! for a document the books expect, the chance to hand it over. Mirrors the web
//! section.

import React from "react";
import { View } from "react-native";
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
  Notice,
  NText,
  RowSkeleton,
  useTheme,
  IconChip,
  SectionTitle,
} from "@finops/ui-native";

import { askRoute } from "../../lib/ask-context";
import { COMING_UP_DAYS, useComingUp } from "../../lib/coming-up-hooks";
import { openRoute } from "../../lib/surface-routes";
import { queryError } from "../../lib/ui-hooks";
import { comingUpIcon } from "../../lib/row-icons";

export function ComingRow({ item }: { item: ComingUpItem }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  // The server's sentence quotes the stored figure; show it as the row does.
  const why = amount
    ? item.why.replace(`${item.amount} ${item.currency}`, amount)
    : item.why;
  const route = openRoute(item.open);
  const record = item.record;
  const kind = record && isRecordKind(record.kind) ? record.kind : null;
  return (
    <Card>
      <View style={{ gap: 8 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <IconChip
            icon={comingUpIcon(item.kind)}
            tone={item.overdue ? "danger" : "accent"}
          />
          <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
            <NText variant="strong" color={colors.textPrimary}>
              {item.title}
            </NText>
            <NText variant="label" color={colors.textSecondary}>
              {why}
            </NText>
          </View>
          <View style={{ alignItems: "flex-end", gap: 4 }}>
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
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
          {route ? (
            <Button
              variant="ghost"
              hitSlop={4}
              accessibilityLabel={`Open: ${item.title}`}
              onPress={() => router.push(route as never)}
            >
              Open
            </Button>
          ) : null}
          {record && kind ? (
            <Button
              variant="ghost"
              hitSlop={4}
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
            >
              Ask Copilot
            </Button>
          ) : null}
          {item.offer === "hand_copilot_document" ? (
            <Button
              variant="ghost"
              hitSlop={4}
              accessibilityLabel={`Add the document: ${item.title}`}
              onPress={() => router.push("/money/documents/new" as never)}
            >
              Add the document
            </Button>
          ) : null}
        </View>
      </View>
    </Card>
  );
}

export function ComingUp(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const query = useComingUp();
  const items = query.data?.items ?? [];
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
