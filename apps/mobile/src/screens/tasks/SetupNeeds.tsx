//! What this workspace still needs before its books can be kept, listed with
//! what else needs the person. Each opens the screen that does it. The chart
//! import and opening balances are done on the web, and say so.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  onboardingApi,
  type SetupHrefKind,
  type SetupNeed,
} from "@finops/api-client";
import {
  Button,
  Card,
  IconChip,
  NText,
  SectionTitle,
  useTheme,
  Beside,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";

const PLACES: Record<SetupHrefKind, { icon: IconName; route: string | null }> =
  {
    "settings.company": { icon: "workspace", route: "/settings" },
    "setup.chart": { icon: "accounting", route: null },
    "settings.tax": { icon: "tax", route: "/tax" },
    "setup.opening": { icon: "book", route: null },
    "banking.accounts": { icon: "bank", route: "/banking" },
    "documents.new": { icon: "document", route: "/money/invoices/new" },
  };

/** The open steps, none while they are read or when they cannot be: a list of
 * work never waits on a checklist. Only "all caught up" does. */
export function useSetupNeeds(): { items: SetupNeed[]; loading: boolean } {
  const tenant = useActiveTenant();
  const checklist = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "setup", "checklist"],
    // The screens it opens change the answer.
    staleTime: 0,
    retry: false,
    gcTime: stale.feed,
    queryFn: ({ signal }) => onboardingApi.checklist({ signal }),
  });
  return {
    items: checklist.data?.needs_you ?? [],
    loading: checklist.isLoading,
  };
}

export function SetupNeeds({
  needs,
}: {
  needs: readonly SetupNeed[];
}): React.JSX.Element | null {
  const { colors } = useTheme();
  const router = useRouter();
  if (needs.length === 0) return null;
  return (
    <View style={{ gap: 10 }}>
      <SectionTitle icon="settings" title="Finish setting up" />
      {needs.map((need) => {
        const place = PLACES[need.open.href_kind];
        const route = place?.route;
        return (
          <Card key={need.key}>
            <View style={{ flexDirection: "row", gap: 12 }}>
              <IconChip icon={place?.icon ?? "tasks"} />
              <Beside
                end={
                  route ? (
                    <Button
                      size="sm"
                      variant="secondary"
                      accessibilityLabel={`Start: ${need.title}`}
                      onPress={() => router.push(route as never)}
                    >
                      Start
                    </Button>
                  ) : null
                }
              >
                <NText
                  variant="strong"
                  color={colors.textPrimary}
                  accessibilityRole="header"
                >
                  {need.title}
                </NText>
                <NText variant="small" color={colors.textSecondary}>
                  {need.detail}
                </NText>
                {route ? null : (
                  <NText variant="small" color={colors.textTertiary}>
                    On the web
                  </NText>
                )}
              </Beside>
            </View>
          </Card>
        );
      })}
    </View>
  );
}
