import React, { useState } from "react";
import { DataCard } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";

/** Honest-empty list shell for record domains whose REST surface does not
 * exist yet (invoices, bills) — the app never fabricates rows. */
export function RecordsScreen({
  title,
  description,
  emptyTitle,
  emptyBody,
}: {
  title: string;
  description: string;
  emptyTitle: string;
  emptyBody: string;
}): React.JSX.Element {
  const [search, setSearch] = useState("");
  return (
    <ScreenShell title={title}>
      <DataCard
        title={title}
        subtitle={description}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: `Search ${title.toLowerCase()}…`,
        }}
        empty={{ title: emptyTitle, body: emptyBody }}
      >
        {[]}
      </DataCard>
    </ScreenShell>
  );
}
