import { AccountsPage } from "../features/accounting/AccountsPage";
import { AccountDetailPage } from "../features/accounting/AccountDetailPage";
import { AutomationsPage } from "../features/automations/AutomationsPage";
import { BankingPage } from "../features/banking/BankingPage";
import { ContactsPage } from "../features/contacts/ContactsPage";
import { CopilotPage } from "../features/copilot/CopilotPage";
import { DocumentsPage } from "../features/documents/DocumentsPage";
import { InboxPage } from "../features/inbox/InboxPage";
import { InventoryPage } from "../features/inventory/InventoryPage";
import { MessagesPage } from "../features/messages/MessagesPage";
import { OverviewPage } from "../features/overview/OverviewPage";
import { RecordsPage } from "../features/sales/RecordsPage";
import { ReportsPage } from "../features/reports/ReportsPage";
import { SettingsPage } from "../features/settings/SettingsPage";
import { useActiveTenant } from "../lib/ui-hooks";

/** Route dispatch — keeps every Figma route reachable. Unmatched paths land
 * on Overview, matching the previous shell's behavior. */
export function RoutePage({ path }: { path: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = path.match(/^\/app\/accounting\/accounts\/([^/]+)$/);
  if (detail) return <AccountDetailPage number={decodeURIComponent(detail[1] ?? "")} />;
  switch (path) {
    case "/app/overview":
      return <OverviewPage />;
    case "/app/inbox":
      return <InboxPage />;
    case "/app/messages":
      return <MessagesPage />;
    case "/app/sales/invoices":
      return (
        <RecordsPage
          title="Invoices"
          description="Every invoice, ready to send."
          emptyTitle="No invoices yet"
          emptyBody="Invoices you create appear here — ask Copilot to draft the first one."
        />
      );
    case "/app/sales/customers":
      return (
        <ContactsPage
          tenant={tenant}
          kind="CUSTOMER"
          title="Customers"
          description="People who pay you."
          singular="Customer"
        />
      );
    case "/app/purchases/bills":
      return (
        <RecordsPage
          title="Bills"
          description="What you owe, on time."
          emptyTitle="No bills yet"
          emptyBody="Bills you record appear here — import a statement or ask Copilot to log the first one."
        />
      );
    case "/app/purchases/vendors":
      return (
        <ContactsPage
          tenant={tenant}
          kind="VENDOR"
          title="Vendors"
          description="People you pay."
          singular="Vendor"
        />
      );
    case "/app/banking":
      return <BankingPage />;
    case "/app/accounting":
    case "/app/accounting/accounts":
      return <AccountsPage />;
    case "/app/inventory":
      return <InventoryPage />;
    case "/app/reports":
      return <ReportsPage />;
    case "/app/documents":
      return <DocumentsPage />;
    case "/app/automations":
      return <AutomationsPage />;
    case "/app/settings":
      return <SettingsPage />;
    case "/app/copilot":
      return <CopilotPage />;
    default:
      return <OverviewPage />;
  }
}
