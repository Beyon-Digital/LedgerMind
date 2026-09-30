import React from "react";
import { CardShell, EmptyState } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";

export function InventoryScreen(): React.JSX.Element {
  return (
    <ScreenShell title="Inventory">
      <CardShell
        title="Stock"
        subtitle="One warehouse, exact cost, and a clear next move for every item"
      >
        <EmptyState
          icon="package"
          title="No items yet"
          body="Inventory tracking is not connected to this workspace yet — stocked items and their live values will appear here once it is."
        />
      </CardShell>
    </ScreenShell>
  );
}
