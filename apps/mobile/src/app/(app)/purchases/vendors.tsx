import { ContactsScreen } from "../../../screens/contacts/ContactsScreen";
export default function Route() {
  return (
    <ContactsScreen
      kind="VENDOR"
      title="Vendors"
      plural="Vendors"
      description="The people who bill you — kept beside the ledger."
    />
  );
}
