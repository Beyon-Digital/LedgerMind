import React from "react";
import { useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import { ListRow, NavSection, NavTile, TileGrid } from "@finops/ui-native";

import { MENU_SECTIONS, sectionLabel } from "../../lib/nav";
import { signOut } from "../../lib/auth";
import { isForbidden, useInboundEmail } from "../../lib/settings";
import { useTaxName } from "../../lib/standard-hooks";
import { clearWorkspace } from "../../lib/workspace";
import { ScreenShell } from "../../components/shell";

/** Menu: every page in the sections, order and words the web uses, then
 * Settings with the workspace switch and sign out. Email-in is offered, as on
 * the web, only where the mailbox is set up and this person may change it. */
export function MenuScreen(): React.JSX.Element {
  const router = useRouter();
  const queryClient = useQueryClient();
  const taxName = useTaxName();
  const emailIn = useInboundEmail();
  const noEmailIn =
    emailIn.data?.enabled === false || isForbidden(emailIn.error);

  return (
    <ScreenShell route="/menu" title="Menu">
      {MENU_SECTIONS.map((section) => (
        <NavSection key={section.id} label={sectionLabel(section, taxName)}>
          <TileGrid>
            {section.items
              .filter((entry) => entry.id !== "email-in" || !noEmailIn)
              .map((entry) => (
                <NavTile
                  key={entry.id}
                  icon={entry.icon}
                  label={entry.label}
                  onPress={() => router.push(entry.route as never)}
                />
              ))}
          </TileGrid>
        </NavSection>
      ))}
      <ListRow
        icon="close"
        title="Sign out"
        onPress={async () => {
          await signOut();
          clearWorkspace();
          queryClient.clear();
          router.replace("/sign-in");
        }}
      />
    </ScreenShell>
  );
}
