import { RecordsScreen } from "../../../screens/records/RecordsScreen";
export default function Route() {
  return (
    <RecordsScreen
      title="Purchases"
      description="Bills and payments for the people who bill you."
      emptyTitle="No purchases yet"
      emptyBody="Bills and expense records appear here once the purchases surface connects to this workspace."
    />
  );
}
