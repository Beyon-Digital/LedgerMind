import { ContactsScreen } from "../../../screens/contacts/ContactsScreen";
export default function Route() {
  return (
    <ContactsScreen
      kind="CUSTOMER"
      title="Customers"
      plural="Customers"
      description="The people you bill — kept beside the ledger."
    />
  );
}
