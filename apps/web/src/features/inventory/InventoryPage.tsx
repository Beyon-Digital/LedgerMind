import { CardShell, EmptyState, PageHeader } from "@finops/ui";

/** InventoryPage — honest empty state until inventory tracking connects
 * to the workspace (no fabricated stock rows). */
export function InventoryPage(): React.JSX.Element {
  return (
    <div className="lm-page">
      <PageHeader
        title="Inventory"
        subtitle="One warehouse, exact cost, and a clear next move for every item."
      />
      <CardShell title="Stock">
        <EmptyState
          icon="package"
          title="No items yet"
          body="Inventory tracking is not connected to this workspace yet — stocked items and their live values will appear here once it is."
        />
      </CardShell>
    </div>
  );
}
