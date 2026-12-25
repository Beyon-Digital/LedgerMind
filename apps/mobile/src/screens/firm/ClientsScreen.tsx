//! Clients: the companies an accounting firm keeps books for, as the signed-in
//! person may see them (`.kiro/specs/accounting-firms`, 4.1, 4.2, 6.1, 6.2).
//! Each row states the client's status in words and shows only the figures
//! that are not zero, so a client with nothing waiting stays quiet. Opening a
//! client switches workspace and goes Home. Managing the firm is on the web.
//!
//! Expression brief. Context: a partner or staff member scanning many clients,
//! daily. Personality: calm, exact, quick. Baseline: low. Peak: the status
//! word and the figures behind it. Quiet: everything at zero. Guardrails:
//! status in words, exact money that never animates, pins named for
//! assistive technology.

import React, { useEffect, useMemo, useState } from "react";
import { RefreshControl, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  firmApi,
  firmRoleLabel,
  formatMoney,
  type FirmClient,
} from "@finops/api-client";
import {
  Badge,
  Card,
  Choice,
  EmptyState,
  ErrorState,
  FilterChips,
  IconButton,
  IconChip,
  NText,
  PressableScale,
  RowSkeleton,
  SearchField,
  haptic,
  useTheme,
  type BadgeTone,
  type FilterChip,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import {
  STATUS_WORDS,
  asOf,
  clientMatches,
  clientStatus,
  closeWords,
  firmKeys,
  useFirms,
  type ClientFilter,
  type ClientStatus,
} from "../../lib/firm";
import { stale, workspaceKeys } from "../../lib/query";
import { roleLabel } from "../../lib/settings";
import { queryError } from "../../lib/ui-hooks";
import { selectWorkspace } from "../../lib/workspace";
import {
  matchesSearch,
  readWorkspaceOrder,
  togglePinned,
} from "../../lib/workspace-order";

const STATUS_TONE: Record<ClientStatus, BadgeTone> = {
  NEEDS_YOU: "accent",
  OVERDUE: "warning",
  UP_TO_DATE: "success",
  WAITING: "neutral",
};

const FILTERS: {
  value: ClientFilter;
  label: string;
  icon: "users" | "inbox" | "clock" | "check";
}[] = [
  { value: "ALL", label: "All", icon: "users" },
  { value: "NEEDS_YOU", label: STATUS_WORDS.NEEDS_YOU, icon: "inbox" },
  { value: "OVERDUE", label: STATUS_WORDS.OVERDUE, icon: "clock" },
  { value: "UP_TO_DATE", label: STATUS_WORDS.UP_TO_DATE, icon: "check" },
];

function initials(label: string): string {
  return (
    label
      .split(/\s+/)
      .map((word) => word[0] ?? "")
      .join("")
      .slice(0, 2)
      .toUpperCase() || "–"
  );
}

/** One figure of the summary: what it counts on the left, the figure on the
 * right in tabular numerals. */
function Figure({
  label,
  value,
}: {
  label: string;
  value: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.figure}>
      <NText variant="small" color={colors.textSecondary} style={styles.grow}>
        {label}
      </NText>
      <NText variant="strong" color={colors.textPrimary} style={styles.tabular}>
        {value}
      </NText>
    </View>
  );
}

function ClientCard({
  client,
  pinned,
  onPin,
  onOpen,
}: {
  client: FirmClient;
  pinned: boolean;
  onPin: () => void;
  onOpen: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const status = clientStatus(client);
  const summary = client.summary;
  const footer = summary
    ? [closeWords(summary.close_state), asOf(summary.refreshed_at)]
        .filter(Boolean)
        .join(" · ")
    : "";
  const head = (
    <>
      <IconChip initials={initials(client.name)} tone="muted" />
      <View style={styles.grow}>
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {client.name}
        </NText>
        <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
          {client.your_role ? roleLabel(client.your_role) : "No access"}
        </NText>
      </View>
      <Badge tone={STATUS_TONE[status]}>{STATUS_WORDS[status]}</Badge>
    </>
  );
  return (
    <Card style={styles.card}>
      <View testID={`client-${client.tenant_id}`} style={styles.cardRow}>
        {client.your_role ? (
          <PressableScale
            scale="row"
            accessibilityRole="button"
            accessibilityLabel={`${client.name}, ${STATUS_WORDS[status]}`}
            onPress={onOpen}
            style={styles.head}
          >
            {head}
          </PressableScale>
        ) : (
          <View style={styles.head}>{head}</View>
        )}
        <IconButton
          icon="star"
          variant="ghost"
          size={44}
          filled={pinned}
          color={pinned ? colors.accentDefault : colors.textTertiary}
          accessibilityLabel={
            pinned ? `Unpin ${client.name}` : `Pin ${client.name}`
          }
          accessibilityState={{ selected: pinned }}
          onPress={onPin}
        />
      </View>
      {summary ? (
        <View style={styles.figures}>
          {summary.needs_you > 0 ? (
            <Figure label="Needs you" value={String(summary.needs_you)} />
          ) : null}
          {summary.bank_lines_to_review > 0 ? (
            <Figure
              label="Bank lines to review"
              value={String(summary.bank_lines_to_review)}
            />
          ) : null}
          {summary.receivables_overdue_count > 0 ? (
            <Figure
              label={`Receivables overdue (${summary.receivables_overdue_count})`}
              value={formatMoney(
                summary.receivables_overdue_total,
                summary.currency,
              )}
            />
          ) : null}
          {summary.payables_overdue_count > 0 ? (
            <Figure
              label={`Payables overdue (${summary.payables_overdue_count})`}
              value={formatMoney(
                summary.payables_overdue_total,
                summary.currency,
              )}
            />
          ) : null}
          {footer ? (
            <NText variant="caption" color={colors.textTertiary}>
              {footer}
            </NText>
          ) : null}
        </View>
      ) : null}
    </Card>
  );
}

export function ClientsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const queryClient = useQueryClient();
  const firms = useFirms();
  const [chosenFirm, setChosenFirm] = useState<string | null>(null);
  const [choosing, setChoosing] = useState(false);
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<ClientFilter>("ALL");
  const [pinned, setPinned] = useState<string[]>([]);

  const list = firms.data ?? [];
  const firm = list.find((f) => f.id === chosenFirm) ?? list[0] ?? null;
  const firmId = firm?.id ?? "";
  const clients = useQuery({
    queryKey: firmKeys.clients(firmId),
    staleTime: stale.feed,
    enabled: firmId !== "",
    queryFn: ({ signal }) => firmApi.clients(firmId, { signal }),
  });

  // Pins are the switcher's own: a pinned client is pinned in both places.
  useEffect(() => {
    let live = true;
    void readWorkspaceOrder().then((order) => {
      if (live) setPinned(order.pinned);
    });
    return () => {
      live = false;
    };
  }, []);

  const all = useMemo(() => clients.data ?? [], [clients.data]);
  const counts = useMemo(
    () =>
      Object.fromEntries(
        FILTERS.map(({ value }) => [
          value,
          all.filter((client) => clientMatches(client, value)).length,
        ]),
      ) as Record<ClientFilter, number>,
    [all],
  );
  // Filters follow the data: a status no client is in is not offered.
  const chips: FilterChip<ClientFilter>[] = FILTERS.filter(
    ({ value }) => value === "ALL" || counts[value] > 0 || value === filter,
  ).map((option) => ({ ...option, details: [String(counts[option.value])] }));

  const shown = useMemo(() => {
    const rank = (client: FirmClient) => {
      const at = pinned.indexOf(client.tenant_id);
      return at < 0 ? Number.MAX_SAFE_INTEGER : at;
    };
    return all
      .filter(
        (client) =>
          clientMatches(client, filter) && matchesSearch(client.name, search),
      )
      .map((client, index) => ({ client, index }))
      .sort((a, b) => rank(a.client) - rank(b.client) || a.index - b.index)
      .map(({ client }) => client);
  }, [all, filter, search, pinned]);

  const open = (client: FirmClient) => {
    haptic.selection();
    selectWorkspace(client.tenant_id);
    // A client assigned since the list of workspaces was read is named there
    // on the next read.
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
    router.replace("/home" as never);
  };

  const refresh = async () => {
    await Promise.all([firms.refetch(), clients.refetch()]);
  };

  const failed = firms.isError || clients.isError;
  const loading = firms.isPending || (firmId !== "" && clients.isPending);

  return (
    <ScreenShell
      route="/firm"
      measure="list"
      title="Clients"
      headerActions={
        list.length > 1
          ? [
              {
                icon: "group",
                label: "Switch firm",
                onPress: () => setChoosing(true),
              },
            ]
          : undefined
      }
      scrollProps={{
        refreshControl: (
          <RefreshControl
            refreshing={clients.isRefetching}
            onRefresh={() => void refresh()}
            tintColor={colors.accentDefault}
          />
        ),
      }}
    >
      {firm ? (
        <NText variant="small" color={colors.textSecondary}>
          {`${firm.name} · ${firmRoleLabel(firm.firm_role)}`}
        </NText>
      ) : null}
      {failed && all.length === 0 ? (
        <ErrorState
          title="Couldn’t load clients"
          body={queryError(firms.error ?? clients.error)}
          onRetry={() => void refresh()}
        />
      ) : loading ? (
        <View accessibilityLabel="Loading clients">
          <RowSkeleton />
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : all.length === 0 ? (
        <EmptyState
          icon="customers"
          title={
            !firm
              ? "You are not in a firm"
              : firm.firm_role === "STAFF"
                ? "No clients assigned to you"
                : "No clients yet"
          }
        />
      ) : (
        <>
          <SearchField
            value={search}
            onChangeText={setSearch}
            placeholder="Search clients"
            accessibilityLabel="Search clients"
            autoCorrect={false}
          />
          {chips.length > 1 ? (
            <FilterChips options={chips} value={filter} onChange={setFilter} />
          ) : null}
          {shown.length === 0 ? (
            <EmptyState icon="search" title="No matches" />
          ) : (
            <View style={styles.list}>
              {shown.map((client) => (
                <ClientCard
                  key={client.tenant_id}
                  client={client}
                  pinned={pinned.includes(client.tenant_id)}
                  onPin={() => {
                    haptic.selection();
                    void togglePinned(client.tenant_id).then(setPinned);
                  }}
                  onOpen={() => open(client)}
                />
              ))}
            </View>
          )}
        </>
      )}
      <Sheet open={choosing} title="Firm" onClose={() => setChoosing(false)}>
        <View style={styles.firms}>
          {list.map((entry) => (
            <Choice
              key={entry.id}
              title={entry.name}
              subtitle={firmRoleLabel(entry.firm_role)}
              selected={entry.id === firmId}
              onPress={() => {
                setChosenFirm(entry.id);
                setFilter("ALL");
                setSearch("");
                setChoosing(false);
              }}
            />
          ))}
        </View>
      </Sheet>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  list: { gap: 10 },
  card: { padding: 12, gap: 10 },
  cardRow: { flexDirection: "row", alignItems: "center", gap: 4 },
  head: {
    flex: 1,
    minWidth: 0,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 48,
  },
  grow: { flex: 1, minWidth: 0 },
  figures: { gap: 6 },
  figure: { flexDirection: "row", alignItems: "baseline", gap: 12 },
  tabular: { fontVariant: ["tabular-nums"] },
  firms: { gap: 6, paddingBottom: 4 },
});
