import React from "react";
import { useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import { ListRow, NText, NavSection, useTheme } from "@finops/ui-native";

import { SECONDARY_ENTRIES, TOOL_ENTRIES, TOOL_GROUPS } from "../../lib/nav";
import { signOut } from "../../lib/auth";
import { clearWorkspace } from "../../lib/workspace";
import { ScreenShell } from "../../components/shell";

/** More — the secondary-navigation surface: expert tools grouped by
 * concern plus workspace switch, settings and sign out. The bottom tab
 * bar stays for the four destinations; everything else lives here. */
export function MoreScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const queryClient = useQueryClient();

  return (
    <ScreenShell title="More">
      {TOOL_GROUPS.map((group) => {
        const entries = TOOL_ENTRIES.filter((t) => t.group === group.id);
        if (entries.length === 0) return null;
        return (
          <NavSection key={group.id} label={group.label}>
            {entries.map((tool) => (
              <ListRow
                key={tool.id}
                icon={tool.icon}
                title={tool.label}
                subtitle={tool.blurb}
                onPress={() => router.push(tool.route as never)}
              />
            ))}
          </NavSection>
        );
      })}
      <NavSection label="Workspace">
        {SECONDARY_ENTRIES.filter((e) => e.id !== "more").map((entry) => (
          <ListRow
            key={entry.id}
            icon={entry.icon}
            title={entry.label}
            onPress={() => router.push(entry.route as never)}
          />
        ))}
        <ListRow
          icon="close"
          title="Sign out"
          subtitle="End this session on this device"
          onPress={async () => {
            await signOut();
            clearWorkspace();
            queryClient.clear();
            router.replace("/sign-in");
          }}
        />
      </NavSection>
      <NText variant="small" color={colors.textTertiary}>
        LedgerMind v2 · expert surfaces open as focused screens
      </NText>
    </ScreenShell>
  );
}
