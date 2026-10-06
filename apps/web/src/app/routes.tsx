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
import { IncomingPage } from "../features/money-in/IncomingPage";
import { InvoiceDetailPage } from "../features/money-in/InvoiceDetailPage";
import { InvoiceIssuedPage } from "../features/money-in/InvoiceIssuedPage";
import { InvoiceNewPage } from "../features/money-in/InvoiceNewPage";
import { InvoiceReviewPage } from "../features/money-in/InvoiceReviewPage";
import { ReceiptPage } from "../features/money-in/ReceiptPage";
import { ReceiptRecordedPage } from "../features/money-in/ReceiptRecordedPage";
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
  // UX v2 money-in lane — parameterized subroutes resolve before the switch.
  const invoice = path.match(
    /^\/app\/money\/invoices\/(?!new(?:\/|$))([^/]+)(?:\/(review|issued|edit))?$/,
  );
  if (invoice) {
    const headerId = decodeURIComponent(invoice[1] ?? "");
    if (invoice[2] === "review") return <InvoiceReviewPage tenant={tenant} headerId={headerId} />;
    if (invoice[2] === "issued") return <InvoiceIssuedPage tenant={tenant} headerId={headerId} />;
    if (invoice[2] === "edit") return <InvoiceNewPage tenant={tenant} headerId={headerId} />;
    return <InvoiceDetailPage tenant={tenant} headerId={headerId} />;
  }
  const receiptNew = path.match(/^\/app\/money\/receipts\/new(?:\/([^/]+))?$/);
  if (receiptNew) {
    return <ReceiptPage tenant={tenant} openItemId={receiptNew[1]} />;
  }
  const receipt = path.match(/^\/app\/money\/receipts\/([^/]+)$/);
  if (receipt) {
    return (
      <ReceiptRecordedPage tenant={tenant} settlementId={decodeURIComponent(receipt[1] ?? "")} />
    );
  }
  switch (path) {
    case "/app/overview":
      return <OverviewPage />;
    case "/app/inbox":
      return <InboxPage />;
    case "/app/messages":
      return <MessagesPage />;
    // UX v2: the v1 "Invoices" records page is superseded by the money-in
    // workspace — the legacy path now lands on the new screen.
    case "/app/money":
    case "/app/money/incoming":
    case "/app/sales/invoices":
      return <IncomingPage tenant={tenant} />;
    case "/app/money/invoices/new":
      return <InvoiceNewPage tenant={tenant} />;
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
