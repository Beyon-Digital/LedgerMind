import { RecordsScreen } from "../../../screens/records/RecordsScreen";
export default function Route() {
  return (
    <RecordsScreen
      title="Sales"
      description="Quotes, invoices, and payments for the people you bill."
      emptyTitle="No sales yet"
      emptyBody="Invoice and payment records appear here once the sales surface connects to this workspace."
    />
  );
}
