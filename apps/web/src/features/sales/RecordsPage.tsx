import { useState } from "react";

import { DataCard, PageHeader } from "@finops/ui";

/** List page for ledger-backed record domains whose REST surface does not
 * exist yet (invoices, bills). Renders the honest empty state — the app
 * never fabricates rows. */
export function RecordsPage({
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
    <div className="lm-page">
      <PageHeader title={title} subtitle={description} />
      <DataCard
        title={title}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: `Search ${title.toLowerCase()}…`,
        }}
        loading={false}
        error={null}
        empty={{ title: emptyTitle, body: emptyBody }}
      >
        {[]}
      </DataCard>
    </div>
  );
}
