//! The AI activity log on the phone (requirements 6.1 to 6.6, 9.5): every change
//! Copilot tried to make in this workspace, newest first, filtered by outcome,
//! channel and day range and paged by the server's cursor. A write that ran on
//! its own carries the same Undo, Correct and "Looks right" as Done for you.
//! Nothing here is raw JSON: the outcome is in the server's words and what
//! changed is the readable change. Mirrors the web page at phone width.

import React, { useEffect, useState } from "react";
import { Pressable, View } from "react-native";
import { useRouter } from "expo-router";
import {
  absoluteWhen,
  ANY_FILTER,
  asDoneItem,
  CHANNEL_OPTIONS,
  channelFilter,
  channelLabel,
  formatAmount,
  OUTCOME_OPTIONS,
  outcomeFilter,
  outcomeTone,
  personName,
  rangeError,
  readableView,
  relativeWords,
  standing,
  undoNote,
  type AiActivityEntry,
  type DoneForYouItem,
  type FilterOption,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  NIcon,
  Notice,
  NText,
  ReadableChange,
  RowSkeleton,
  useTheme,
  IconChip,
  PaginationLoadMore,
  Beside,
  MoneyText,
} from "@finops/ui-native";
import { radius } from "@finops/design-tokens";

import { DateField } from "../../components/date-field";
import { Disclosure } from "../../components/disclosure";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import {
  useAiActivity,
  type ActivityFilters,
} from "../../lib/ai-activity-hooks";
import { recordRoute } from "../../lib/surface-routes";
import { queryError } from "../../lib/ui-hooks";
import { DoneActions } from "../home/DoneActions";
import { UndoSheet } from "../home/UndoSheet";
import { stateIcon } from "../../lib/row-icons";

/** The days are UTC; the times in the log are in the phone's time zone. */
const DAYS_NOTE =
  "From and To are days in UTC. The times in the log are in your time zone, so a change near midnight can fall on a different day here.";

/** One filter: a field that shows the choice and opens a sheet of the options.
 * The current option is marked by a check and by `selected`, not by colour. */
function FilterPicker({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: readonly FilterOption[];
  onChange: (value: string) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [open, setOpen] = useState(false);
  const current = options.find((option) => option.value === value);
  return (
    <View style={{ gap: 6 }}>
      <NText variant="label" color={colors.textPrimary}>
        {label}
      </NText>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`${label}: ${current?.label ?? ""}`}
        onPress={() => setOpen(true)}
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: 8,
          minHeight: 44,
          borderRadius: radius.control,
          paddingHorizontal: 12,
          backgroundColor: colors.surfaceSecondary,
        }}
      >
        <NText
          variant="body"
          color={colors.textPrimary}
          style={{ flex: 1 }}
          numberOfLines={1}
        >
          {current?.label ?? ""}
        </NText>
        <NIcon name="chevron-down" size={16} color={colors.textTertiary} />
      </Pressable>
      <Sheet open={open} title={label} onClose={() => setOpen(false)}>
        {options.map((option) => {
          const selected = option.value === value;
          return (
            <Pressable
              key={option.value}
              accessibilityRole="radio"
              accessibilityState={{ selected }}
              onPress={() => {
                onChange(option.value);
                setOpen(false);
              }}
              style={{
                flexDirection: "row",
                alignItems: "center",
                gap: 8,
                minHeight: 44,
              }}
            >
              <NText
                variant={selected ? "strong" : "body"}
                color={colors.textPrimary}
                style={{ flex: 1 }}
              >
                {option.label}
              </NText>
              {selected ? (
                <NIcon name="check" size={16} color={colors.textPrimary} />
              ) : null}
            </Pressable>
          );
        })}
      </Sheet>
    </View>
  );
}

/** One entry: the outcome in the server's words (a person's name is in them),
 * the headline, who started it, the rule, where it stands, what changed and its
 * actions. */
function ActivityRow({
  entry,
  onUndo,
}: {
  entry: AiActivityEntry;
  onUndo: (item: DoneForYouItem) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const done = asDoneItem(entry);
  const readable = readableView(entry.readable);
  const starter = personName(entry.started_by);
  const line = done ? standing(done) : null;
  const note = undoNote(entry);
  const decided = entry.decided ? relativeWords(entry.decided.at) : null;
  const route = done ? null : recordRoute(entry.record);
  const amount = entry.amount
    ? formatAmount(entry.amount, entry.currency)
    : null;

  return (
    <Card>
      <View style={{ gap: 10 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <IconChip
            icon={stateIcon(outcomeTone(entry.outcome))}
            tone={outcomeTone(entry.outcome) === "danger" ? "danger" : "accent"}
          />
          <Beside
            end={
              <MoneyText
                amount={amount ?? "No amount"}
                color={colors.textPrimary}
              />
            }
          >
            <Badge tone={outcomeTone(entry.outcome)}>
              {entry.outcome_words}
            </Badge>
            {decided ? (
              <NText variant="small" color={colors.textTertiary}>
                {`Decided ${decided}`}
              </NText>
            ) : null}
          </Beside>
        </View>
        <NText variant="strong" color={colors.textPrimary}>
          {entry.headline}
        </NText>
        <NText variant="small" color={colors.textTertiary}>
          {starter ? `Started by ${starter}` : `By ${entry.channel_words}`}
        </NText>
        {entry.rule ? (
          <NText variant="label" color={colors.textSecondary}>
            {entry.rule.text}
          </NText>
        ) : null}
        {line ? (
          <NText variant="label" color={colors.textPrimary}>
            {line}
          </NText>
        ) : null}
        {entry.note ? (
          <NText variant="label" color={colors.textSecondary}>
            {entry.note}
          </NText>
        ) : null}
        {note ? (
          <NText variant="label" color={colors.textSecondary}>
            {note}
          </NText>
        ) : null}
        {readable ? (
          <Disclosure label="What changed">
            <ReadableChange change={readable} showHeadline={false} />
          </Disclosure>
        ) : null}
        {done ? (
          <DoneActions
            item={done}
            title={entry.headline}
            onUndo={() => onUndo(done)}
            correct={entry.outcome === "done_on_its_own"}
          />
        ) : route ? (
          <View style={{ flexDirection: "row" }}>
            <Button
              variant="ghost"
              hitSlop={4}
              accessibilityLabel={`Open: ${entry.headline}`}
              onPress={() => router.push(route as never)}
            >
              Open
            </Button>
          </View>
        ) : null}
        <NText variant="small" color={colors.textTertiary}>
          {`${absoluteWhen(entry.at)} · ${channelLabel(entry)}`}
        </NText>
      </View>
    </Card>
  );
}

export function AiActivityScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const [outcome, setOutcome] = useState(ANY_FILTER);
  const [channel, setChannel] = useState(ANY_FILTER);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  // The row being undone is held as it was when Undo was chosen, outside the
  // visible rows: its answer stays up while the log refreshes, or filters it
  // out, behind it.
  const [undoing, setUndoing] = useState<DoneForYouItem | null>(null);

  const rangeProblem = rangeError(from, to);
  const filters: ActivityFilters = {
    ...(outcomeFilter(outcome) ? { outcome: outcomeFilter(outcome) } : {}),
    ...(channelFilter(channel) ? { channel: channelFilter(channel) } : {}),
    ...(from ? { from } : {}),
    ...(to ? { to } : {}),
  };
  const filtered = Object.keys(filters).length > 0;
  const state = useAiActivity(filters, rangeProblem === null);

  // A filter that matches rarely can answer a short or empty page while more
  // history remains; the log keeps looking until it has something or the history
  // ends. The entry count is a dependency because a page can arrive and leave
  // every other flag as it was.
  const { entries, loading, loadingMore, hasMore, failed, partial, loadMore } =
    state;
  useEffect(() => {
    if (
      !loading &&
      !loadingMore &&
      entries.length === 0 &&
      hasMore &&
      !failed &&
      !partial
    ) {
      loadMore();
    }
  }, [entries, loading, loadingMore, hasMore, failed, partial, loadMore]);

  const clear = () => {
    setOutcome(ANY_FILTER);
    setChannel(ANY_FILTER);
    setFrom("");
    setTo("");
  };
  const searching = entries.length === 0 && hasMore && !failed && !partial;

  return (
    <ScreenShell route="/ask/activity" title="AI activity">
      <NText variant="body" color={colors.textSecondary}>
        Every change Copilot tried to make in this workspace, newest first.
      </NText>

      <View accessibilityLabel="Filter the log" style={{ gap: 12 }}>
        <FilterPicker
          label="Outcome"
          value={outcome}
          options={OUTCOME_OPTIONS}
          onChange={setOutcome}
        />
        <FilterPicker
          label="Channel"
          value={channel}
          options={CHANNEL_OPTIONS}
          onChange={setChannel}
        />
        <View style={{ gap: 6 }}>
          <NText variant="label" color={colors.textPrimary}>
            From (UTC)
          </NText>
          <DateField
            value={from}
            label="From (UTC)"
            placeholder="From (UTC)"
            required={false}
            onChange={setFrom}
          />
        </View>
        <View style={{ gap: 6 }}>
          <NText variant="label" color={colors.textPrimary}>
            To (UTC)
          </NText>
          <DateField
            value={to}
            label="To (UTC)"
            placeholder="To (UTC)"
            required={false}
            onChange={setTo}
          />
        </View>
        {rangeProblem ? (
          <NText variant="small" color={colors.dangerDefault}>
            {rangeProblem}
          </NText>
        ) : null}
      </View>
      <NText variant="small" color={colors.textTertiary}>
        {DAYS_NOTE}
      </NText>
      {filtered ? (
        <View style={{ flexDirection: "row" }}>
          <Button variant="ghost" hitSlop={4} onPress={clear}>
            Clear filters
          </Button>
        </View>
      ) : null}

      {rangeProblem ? null : state.failed ? (
        <View style={{ gap: 8 }}>
          <Notice tone="danger">
            {`Couldn’t load the activity. ${queryError(state.error)}`}
          </Notice>
          <Button variant="secondary" onPress={state.retry}>
            Try again
          </Button>
        </View>
      ) : state.loading || searching ? (
        <View
          accessibilityLabel={
            searching ? "Looking through older activity" : "Loading activity"
          }
          style={{ gap: 10 }}
        >
          <RowSkeleton />
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : entries.length === 0 ? (
        <EmptyState
          icon="audit"
          title={filtered ? "Nothing matches these filters" : "Nothing yet"}
          body={
            filtered
              ? undefined
              : "When Copilot tries to change something in your books, it is listed here."
          }
          action={
            filtered ? (
              <Button variant="secondary" onPress={clear}>
                Clear filters
              </Button>
            ) : (
              <Button
                variant="secondary"
                onPress={() => router.push("/ask/settings" as never)}
              >
                Review autonomy settings
              </Button>
            )
          }
        />
      ) : (
        <View style={{ gap: 10 }}>
          {state.partial ? (
            <View style={{ gap: 8 }}>
              <Notice tone="warning">
                Some entries couldn’t load. The ones that did are shown.
              </Notice>
              <Button variant="secondary" onPress={state.retry}>
                Try again
              </Button>
            </View>
          ) : null}
          {entries.map((entry) => (
            <ActivityRow key={entry.key} entry={entry} onUndo={setUndoing} />
          ))}
          <PaginationLoadMore
            hasMore={state.hasMore && !state.partial}
            pending={state.loadingMore}
            onLoadMore={state.loadMore}
            label="Show more"
          />
        </View>
      )}
      {undoing ? (
        <UndoSheet
          key={undoing.approval_id}
          item={undoing}
          open
          onOpenChange={(open) => {
            if (!open) setUndoing(null);
          }}
        />
      ) : null}
    </ScreenShell>
  );
}
