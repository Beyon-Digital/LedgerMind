//! UX v2.0.1 lifecycle lane — `screen.workspace` (switcher) and
//! `screen.workspace-empty`. Switching goes through `selectWorkspace` — the
//! shared mechanism that bumps the workspace epoch and wipes tenant-scoped
//! caches; nothing here fabricates a workspace or fakes balances.
//!
//! With a handful of workspaces it is a plain list. From `SEARCH_FROM` it
//! gains a search box and pinning, and shows pinned and recently opened ones
//! first (accounting-firms 6.3). Each row says the person's role there in
//! words and the firm the membership comes from.

import React, {
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  IconButton,
  ListRow,
  NText,
  RowSkeleton,
  SearchField,
  haptic,
  useTheme,
} from "@finops/ui-native";

import { accountingApi } from "../../lib/api";
import { readAccessToken } from "../../lib/auth";
import {
  activeWorkspace,
  onWorkspaceChange,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/workspace";
import {
  SEARCH_FROM,
  orderWorkspaces,
  readWorkspaceOrder,
  togglePinned,
  workspaceLabel,
  type WorkspaceOrder,
} from "../../lib/workspace-order";
import { stale, workspaceKeys } from "../../lib/query";
import { roleLabel } from "../../lib/settings";
import { queryError } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

function initials(label: string): string {
  return (
    label
      .split(/\s+/)
      .map((w) => w[0] ?? "")
      .join("")
      .slice(0, 2)
      .toUpperCase() || "LM"
  );
}

export function WorkspaceScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const workspace = useSyncExternalStore(
    onWorkspaceChange,
    activeWorkspace,
    activeWorkspace,
  );
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
    staleTime: stale.tenants,
    enabled: !!readAccessToken(),
  });
  const { data } = tenants;

  // Resolved after the fetch settles, never inside it: a switch cancels every
  // query in flight, and it must not cancel the fetch that found it.
  useEffect(() => {
    if (data) resolveActiveWorkspace(data);
  }, [data]);

  const mappings = useMemo(() => data?.tenant_mappings ?? [], [data]);
  const [search, setSearch] = useState("");
  // Read once when the screen opens: the order must not move under the finger
  // after a choice. Pins change as they are tapped.
  const [order, setOrder] = useState<WorkspaceOrder>({
    pinned: [],
    recent: [],
  });
  useEffect(() => {
    let live = true;
    void readWorkspaceOrder().then((read) => {
      if (live) setOrder(read);
    });
    return () => {
      live = false;
    };
  }, []);

  const many = mappings.length >= SEARCH_FROM;
  const ordered = useMemo(
    () =>
      many
        ? orderWorkspaces(mappings, { query: search, ...order })
        : [...mappings],
    [mappings, many, search, order],
  );

  return (
    <ScreenShell
      route="/workspace"
      title="Workspaces"
      headerActions={[
        {
          icon: "plus",
          label: "Create a workspace",
          onPress: () => router.push("/onboarding" as never),
        },
        {
          icon: "link",
          label: "Join with an invite",
          onPress: () => router.push("/join" as never),
        },
      ]}
    >
      {tenants.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {queryError(tenants.error)}
        </NText>
      ) : null}
      {tenants.isPending && tenants.fetchStatus !== "idle" ? (
        <View accessibilityLabel="Loading workspaces">
          <RowSkeleton />
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : mappings.length === 0 && !tenants.isPending ? (
        // screen.workspace-empty — honest zero-membership state with a real
        // way forward.
        <EmptyState
          icon="workspace"
          title="No workspaces yet"
          action={
            <Button
              variant="primary"
              onPress={() => router.push("/onboarding" as never)}
            >
              Create a workspace
            </Button>
          }
        />
      ) : (
        <>
          {many ? (
            <SearchField
              value={search}
              onChangeText={setSearch}
              placeholder="Search workspaces"
              accessibilityLabel="Search workspaces"
              autoCorrect={false}
            />
          ) : null}
          {many && ordered.length === 0 ? (
            <EmptyState icon="search" title="No matches" />
          ) : (
            <View style={styles.list}>
              {ordered.map((m) => {
                const label = workspaceLabel(m);
                const active = m.tenant_id === workspace?.tenant_id;
                const isPinned = order.pinned.includes(m.tenant_id);
                return (
                  <View
                    key={m.tenant_id}
                    testID={`workspace-${m.tenant_id}`}
                    style={styles.row}
                  >
                    <ListRow
                      style={styles.grow}
                      title={label}
                      subtitle={[roleLabel(m.role), m.firm?.name]
                        .filter(Boolean)
                        .join(" · ")}
                      status={
                        active
                          ? { label: "Current", tone: "accent" }
                          : undefined
                      }
                      initials={initials(label)}
                      onPress={() => {
                        if (!active) selectWorkspace(m.tenant_id);
                        router.back();
                      }}
                    />
                    {many ? (
                      <IconButton
                        icon="star"
                        variant="ghost"
                        size={44}
                        filled={isPinned}
                        color={
                          isPinned ? colors.accentDefault : colors.textTertiary
                        }
                        accessibilityLabel={
                          isPinned ? `Unpin ${label}` : `Pin ${label}`
                        }
                        accessibilityState={{ selected: isPinned }}
                        onPress={() => {
                          haptic.selection();
                          void togglePinned(m.tenant_id).then((pinned) =>
                            setOrder((prev) => ({ ...prev, pinned })),
                          );
                        }}
                      />
                    ) : null}
                  </View>
                );
              })}
            </View>
          )}
        </>
      )}
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  list: { gap: 4 },
  row: { flexDirection: "row", alignItems: "center", gap: 4 },
  grow: { flex: 1, minWidth: 0 },
});
