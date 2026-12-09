import { useEffect } from "react";

import { AccountsPage } from "../features/accounting/AccountsPage";
import { AccountDetailPage } from "../features/accounting/AccountDetailPage";
import { AssetsPage } from "../features/assets/AssetsPage";
import { BankingPage } from "../features/banking/BankingPage";
import { ContactsPage } from "../features/contacts/ContactsPage";
import { PartyRecordPage } from "../features/contacts/PartyRecordPage";
import { ItemsPage } from "../features/items/ItemsPage";
import { GroupPage } from "../features/group/GroupPage";
import { AskPage } from "../features/ask/AskPage";
import { ChatHistoryPage } from "../features/ask/ChatHistoryPage";
import { AskCancelledPage, AskProposalPage, AskResultPage } from "../features/ask/AskProposalPages";
import { BankMatchPage } from "../features/banking/BankMatchPage";
import { BankMatchedPage } from "../features/banking/BankMatchedPage";
import { ClosePage } from "../features/close/ClosePage";
import { NotFoundPage } from "../features/common/NotFoundPage";
import { OutcomeRecoveryPage, PeriodBlockedPage } from "../features/common/RecoveryPages";
import { ApprovePaymentPage } from "../features/payments/ApprovePage";
import { PaymentsPage } from "../features/payments/PaymentsPage";
import { PreparePaymentPage } from "../features/payments/PreparePage";
import { ReleasePaymentPage } from "../features/payments/ReleasePage";
import { PaymentSentPage } from "../features/payments/SentPage";
import { PaymentSettledPage } from "../features/payments/SettledPage";
import { IncomingPage } from "../features/money-in/IncomingPage";
import { InvoiceDetailPage } from "../features/money-in/InvoiceDetailPage";
import { InvoiceIssuedPage } from "../features/money-in/InvoiceIssuedPage";
import { InvoiceNewPage } from "../features/money-in/InvoiceNewPage";
import { InvoiceReviewPage } from "../features/money-in/InvoiceReviewPage";
import { ReceiptPage } from "../features/money-in/ReceiptPage";
import { ReceiptRecordedPage } from "../features/money-in/ReceiptRecordedPage";

import { ExpensePage } from "../features/expenses/ExpensePage";
import { ClaimsListPage } from "../features/expenses/ClaimsListPage";
import { ExpenseSubmittedPage } from "../features/expenses/ExpenseSubmittedPage";
import { BillApprovedPage } from "../features/money-out/BillApprovedPage";
import { BillReviewPage } from "../features/money-out/BillReviewPage";
import { BillNewPage } from "../features/money-out/BillNewPage";
import { BillsPage } from "../features/money-out/BillsPage";
import { DocumentReviewPage } from "../features/money-out/DocumentReviewPage";
import { DuplicatePage } from "../features/money-out/DuplicatePage";
import { EvidenceDetailPage } from "../features/money-out/EvidenceDetailPage";
import { EvidencePage } from "../features/money-out/EvidencePage";
import { UploadPage } from "../features/money-out/UploadPage";
import { HomePage } from "../features/home/HomePage";
import { InventoryPage } from "../features/inventory/InventoryPage";
import { InventoryItemPage } from "../features/inventory/InventoryItemPage";
import { TurnaroundPage } from "../features/inventory/TurnaroundPage";
import { WarehousesPage } from "../features/inventory/WarehousesPage";
import { JournalDetailPage } from "../features/journal/JournalDetailPage";
import { JournalPage } from "../features/journal/JournalPage";
import { ProjectsPage } from "../features/projects/ProjectsPage";
import { PaidExpensePage } from "../features/expenses/PaidExpensePage";
import { ReviewQueuePage } from "../features/banking/ReviewQueuePage";
import { AllContactsPage } from "../features/lists/AllContactsPage";
import { CreditNotesPage } from "../features/lists/CreditNotesPage";
import { PaymentsMadePage } from "../features/lists/PaymentsMadePage";
import { PaymentsReceivedPage } from "../features/lists/PaymentsReceivedPage";
import { QuotesPage } from "../features/lists/QuotesPage";
import { VendorCreditsPage } from "../features/lists/VendorCreditsPage";
import { SalesOrderPage } from "../features/sales/SalesOrderPage";
import { SalesOrdersPage } from "../features/sales/SalesOrdersPage";
import { PurchaseOrderPage } from "../features/purchases/PurchaseOrderPage";
import { PurchasesPage } from "../features/purchases/PurchasesPage";

import { ReportsPage } from "../features/reports/ReportsPage";
import { SettingsPage } from "../features/settings/SettingsPage";
import { TasksPage } from "../features/tasks/TasksPage";
import { TaxPage } from "../features/tax/TaxPage";
import { TreasuryPage } from "../features/treasury/TreasuryPage";
import { JoinPage } from "../features/workspace/JoinPage";
import { WorkspacePage } from "../features/workspace/WorkspacePage";
import { useActiveTenant } from "../lib/ui-hooks";
import { replace } from "../lib/router";
import { LEGACY_REDIRECTS } from "./nav";

/** The target, keeping whatever the old address was asked with. */
function withSearch(to: string): string {
  const [path, own] = to.split("?");
  const params = new URLSearchParams(own);
  for (const [name, value] of new URLSearchParams(window.location.search)) {
    if (!params.has(name)) params.set(name, value);
  }
  const query = params.toString();
  return query ? `${path}?${query}` : (path ?? to);
}

function Redirect({ to }: { to: string }): null {
  // Replaced, not pushed: Back must not land on an address that sends it on again.
  useEffect(() => {
    replace(withSearch(to));
  }, [to]);
  return null;
}

/** Route dispatch for the standard accounting menu (`app/nav.ts`). Removed
 * addresses redirect through LEGACY_REDIRECTS so old links keep working. A path
 * that matches nothing renders a not-found page. */
export function RoutePage({ path }: { path: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const legacy = LEGACY_REDIRECTS[path];
  if (legacy) return <Redirect to={legacy} />;
  const detail = path.match(/^\/app\/tools\/accounting\/accounts\/([^/]+)$/);
  if (detail) return <AccountDetailPage number={decodeURIComponent(detail[1] ?? "")} />;
  const journalDetail = path.match(/^\/app\/tools\/journal\/([^/]+)$/);
  if (journalDetail) return <JournalDetailPage id={journalDetail[1] ?? ""} />;
  const itemDetail = path.match(/^\/app\/tools\/inventory\/items\/([^/]+)$/);
  if (itemDetail) return <InventoryItemPage id={itemDetail[1] ?? ""} />;
  const salesDetail = path.match(/^\/app\/tools\/sales\/([^/]+)$/);
  if (salesDetail) return <SalesOrderPage id={decodeURIComponent(salesDetail[1] ?? "")} />;
  const orderDetail = path.match(/^\/app\/tools\/purchases\/([^/]+)$/);
  if (orderDetail) return <PurchaseOrderPage id={decodeURIComponent(orderDetail[1] ?? "")} />;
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
  // Quotes and credits use the invoice screens under their own addresses.
  const sibling = path.match(
    /^\/app\/(?:sales\/(?:quotes|credit-notes)|purchases\/vendor-credits)\/(?!new$)([^/]+)(?:\/(review|issued|edit))?$/,
  );
  if (sibling) {
    const headerId = decodeURIComponent(sibling[1] ?? "");
    if (sibling[2] === "review") return <InvoiceReviewPage tenant={tenant} headerId={headerId} />;
    if (sibling[2] === "issued") return <InvoiceIssuedPage tenant={tenant} headerId={headerId} />;
    if (sibling[2] === "edit") return <InvoiceNewPage tenant={tenant} headerId={headerId} />;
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
  // UX v2 money-out lane — parameterized subroutes resolve before the switch.
  const billDuplicate = path.match(/^\/app\/money\/bills\/([^/]+)\/duplicate$/);
  if (billDuplicate) return <DuplicatePage billId={decodeURIComponent(billDuplicate[1] ?? "")} />;
  const billApproved = path.match(/^\/app\/money\/bills\/([^/]+)\/approved$/);
  if (billApproved) return <BillApprovedPage billId={decodeURIComponent(billApproved[1] ?? "")} />;
  const billDetail = path.match(/^\/app\/money\/bills\/(?!new$)([^/]+)$/);
  if (billDetail) return <BillReviewPage billId={decodeURIComponent(billDetail[1] ?? "")} />;
  const documentDetail = path.match(/^\/app\/money\/documents\/(?!new(?:\/|$))([^/]+)$/);
  if (documentDetail) {
    return <DocumentReviewPage evidenceId={decodeURIComponent(documentDetail[1] ?? "")} />;
  }
  const evidenceDetail = path.match(/^\/app\/money\/evidence\/([^/]+)$/);
  if (evidenceDetail) {
    return <EvidenceDetailPage evidenceId={decodeURIComponent(evidenceDetail[1] ?? "")} />;
  }
  const partyRecord = path.match(/^\/app\/tools\/(customers|vendors)\/([^/]+)$/);
  if (partyRecord) {
    return (
      <PartyRecordPage
        partyId={decodeURIComponent(partyRecord[2] ?? "")}
        kind={partyRecord[1] === "customers" ? "CUSTOMER" : "VENDOR"}
      />
    );
  }
  const expenseSubmitted = path.match(/^\/app\/tools\/expense\/([^/]+)\/submitted$/);
  if (expenseSubmitted) {
    return <ExpenseSubmittedPage claimId={decodeURIComponent(expenseSubmitted[1] ?? "")} />;
  }
  switch (path) {
    case "/app":
    case "/app/":
      return <Redirect to="/app/home" />;
    case "/app/home":
      return <HomePage />;
    case "/app/tasks":
      return <TasksPage />;
    case "/app/ask":
      return <AskPage />;
    case "/app/ask/history":
      return <ChatHistoryPage />;
    // ── Ask proposals — staged writes waiting on a decision ──
    case "/app/ask/proposal":
      return <AskProposalPage />;
    case "/app/ask/result":
      return <AskResultPage />;
    case "/app/ask/cancelled":
      return <AskCancelledPage />;
    // ── Shared command-recovery surfaces (any command surface routes here) ──
    case "/app/recovery/unknown":
      return <OutcomeRecoveryPage />;
    case "/app/recovery/period-blocked":
      return <PeriodBlockedPage />;
    case "/app/workspace":
      return <WorkspacePage />;
    case "/app/join":
      return <JoinPage />;
    case "/app/settings":
      return <SettingsPage />;
    // ── Sales, purchases and banking ──
    case "/app/money/incoming":
      return <IncomingPage />;
    case "/app/money/invoices/new":
      return <InvoiceNewPage tenant={tenant} />;
    case "/app/money/bills":
      return <BillsPage />;
    case "/app/money/bills/new":
      return <BillNewPage />;
    case "/app/money/documents/new":
      return <UploadPage />;
    case "/app/money/evidence":
      return <EvidencePage />;
    case "/app/tools/expense":
      return <ExpensePage />;
    case "/app/money/bank":
      return <BankingPage />;
    case "/app/money/bank/review":
      return <ReviewQueuePage />;
    case "/app/sales/quotes":
      return <QuotesPage />;
    case "/app/sales/quotes/new":
      return <InvoiceNewPage tenant={tenant} kind="QUOTE" />;
    case "/app/sales/payments":
      return <PaymentsReceivedPage />;
    case "/app/sales/credit-notes":
      return <CreditNotesPage />;
    case "/app/purchases/payments":
      return <PaymentsMadePage />;
    case "/app/purchases/vendor-credits":
      return <VendorCreditsPage />;
    case "/app/purchases/expenses/new":
      return <PaidExpensePage />;
    case "/app/money/bank/match":
      return <BankMatchPage />;
    case "/app/money/bank/matched":
      return <BankMatchedPage />;
    // ── Payments — prepare → approve → release → sent → settled ──
    case "/app/money/payments":
    case "/app/money/payments/queue":
      return <PaymentsPage />;
    case "/app/money/payments/prepare":
      return <PreparePaymentPage />;
    case "/app/money/payments/approve":
      return <ApprovePaymentPage />;
    case "/app/money/payments/release":
      return <ReleasePaymentPage />;
    case "/app/money/payments/sent":
      return <PaymentSentPage />;
    case "/app/money/payments/settled":
      return <PaymentSettledPage />;
    // ── Books, stock, reports and contacts ──
    case "/app/tools/accounting":
      return <AccountsPage />;
    case "/app/tools/reports":
      return <ReportsPage />;
    case "/app/tools/inventory":
      return <InventoryPage />;
    case "/app/tools/inventory/warehouses":
      return <WarehousesPage />;
    case "/app/tools/inventory/turnaround":
      return <TurnaroundPage />;
    case "/app/tools/contacts":
      return <AllContactsPage />;
    case "/app/tools/items":
      return <ItemsPage />;
    case "/app/tools/customers":
      return <ContactsPage tenant={tenant} kind="CUSTOMER" title="Customers" singular="Customer" />;
    case "/app/tools/vendors":
      return <ContactsPage tenant={tenant} kind="VENDOR" title="Vendors" singular="Vendor" />;
    case "/app/tools/payments":
      return <PaymentsPage />;
    case "/app/tools/expenses":
      return <ClaimsListPage />;
    case "/app/tools/close":
      return <ClosePage />;
    case "/app/tools/sales":
      return <SalesOrdersPage />;
    case "/app/tools/purchases":
      return <PurchasesPage />;
    case "/app/tools/journal":
      return <JournalPage />;
    case "/app/tools/projects":
      return <ProjectsPage />;
    case "/app/tools/assets":
      return <AssetsPage />;
    case "/app/tools/tax":
      return <TaxPage />;
    case "/app/tools/treasury":
      return <TreasuryPage />;
    case "/app/tools/group":
      return <GroupPage />;
    default:
      return <NotFoundPage path={path} />;
  }
}
