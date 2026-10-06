import { AccountsPage } from "../features/accounting/AccountsPage";
import { AccountDetailPage } from "../features/accounting/AccountDetailPage";
import { AutomationsPage } from "../features/automations/AutomationsPage";
import { BankingPage } from "../features/banking/BankingPage";
import { ContactsPage } from "../features/contacts/ContactsPage";
import { CopilotPage } from "../features/copilot/CopilotPage";
import { DocumentsPage } from "../features/documents/DocumentsPage";
import { ExpensePage } from "../features/expenses/ExpensePage";
import { ExpenseSubmittedPage } from "../features/expenses/ExpenseSubmittedPage";
import { InboxPage } from "../features/inbox/InboxPage";
import { InventoryPage } from "../features/inventory/InventoryPage";
import { MessagesPage } from "../features/messages/MessagesPage";
import { BillApprovedPage } from "../features/money-out/BillApprovedPage";
import { BillReviewPage } from "../features/money-out/BillReviewPage";
import { BillsPage } from "../features/money-out/BillsPage";
import { DocumentReviewPage } from "../features/money-out/DocumentReviewPage";
import { DuplicatePage } from "../features/money-out/DuplicatePage";
import { EvidenceDetailPage } from "../features/money-out/EvidenceDetailPage";
import { EvidencePage } from "../features/money-out/EvidencePage";
import { PaymentsPlaceholderPage } from "../features/money-out/PaymentsPlaceholderPage";
import { UploadPage } from "../features/money-out/UploadPage";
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
  // money-out / documents lane (ux-v2): static routes first ("/new" would
  // otherwise match the detail regex), then detail routes, then the rest.
  if (path === "/app/money/documents/new") return <UploadPage />;
  if (path === "/app/money/bills") return <BillsPage />;
  if (path === "/app/money/evidence") return <EvidencePage />;
  if (path === "/app/money/payments") return <PaymentsPlaceholderPage />;
  if (path === "/app/tools/expense") return <ExpensePage />;
  const billDuplicate = path.match(/^\/app\/money\/bills\/([^/]+)\/duplicate$/);
  if (billDuplicate) return <DuplicatePage billId={decodeURIComponent(billDuplicate[1] ?? "")} />;
  const billApproved = path.match(/^\/app\/money\/bills\/([^/]+)\/approved$/);
  if (billApproved) return <BillApprovedPage billId={decodeURIComponent(billApproved[1] ?? "")} />;
  const billDetail = path.match(/^\/app\/money\/bills\/([^/]+)$/);
  if (billDetail) return <BillReviewPage billId={decodeURIComponent(billDetail[1] ?? "")} />;
  const documentDetail = path.match(/^\/app\/money\/documents\/([^/]+)$/);
  if (documentDetail)
    return <DocumentReviewPage evidenceId={decodeURIComponent(documentDetail[1] ?? "")} />;
  const evidenceDetail = path.match(/^\/app\/money\/evidence\/([^/]+)$/);
  if (evidenceDetail)
    return <EvidenceDetailPage evidenceId={decodeURIComponent(evidenceDetail[1] ?? "")} />;
  const expenseSubmitted = path.match(/^\/app\/tools\/expense\/([^/]+)\/submitted$/);
  if (expenseSubmitted)
    return <ExpenseSubmittedPage claimId={decodeURIComponent(expenseSubmitted[1] ?? "")} />;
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
