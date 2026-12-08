import React from "react";
import { NativeHost } from "@finops/ui-native";

import { NewMenu } from "../../components/new-menu";

/** `/new` by a direct link; the "+" tab itself opens the same menu as a sheet.
 * It sets no header title: this screen is the "+" tab, and a title would become
 * that tab's visible label. */
export function NewScreen(): React.JSX.Element {
  return (
    <NativeHost>
      <NewMenu />
    </NativeHost>
  );
}
