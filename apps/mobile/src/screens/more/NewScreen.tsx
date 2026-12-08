import React from "react";
import { NativeHost } from "@finops/ui-native";

import { NewMenu } from "../../components/new-menu";
import { ScreenShell } from "../../components/shell";

/** `/new` by a direct link; the "+" tab itself opens the same menu as a sheet. */
export function NewScreen(): React.JSX.Element {
  return (
    <ScreenShell route="/new" title="New" scroll={false} bleed>
      <NativeHost>
        <NewMenu />
      </NativeHost>
    </ScreenShell>
  );
}
