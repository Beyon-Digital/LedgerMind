import { useEffect } from "react";

import { AccountsPage } from "../features/accounting/AccountsPage";
import { AccountDetailPage } from "../features/accounting/AccountDetailPage";
import { AutomationsPage } from "../features/automations/AutomationsPage";
import { BankingPage } from "../features/banking/BankingPage";
import { ContactsPage } from "../features/contacts/ContactsPage";
import { AskPage } from "../features/ask/AskPage";
import { AiSettingsPage } from "../features/ask/AiSettingsPage";
import { ChatHistoryPage } from "../features/ask/ChatHistoryPage";
import { MemoryClearedPage } from "../features/ask/MemoryClearedPage";
import { AskCancelledPage, AskProposalPage, AskResultPage } from "../features/ask/AskProposalPages";
import { BankMatchPage } from "../features/banking/BankMatchPage";
import { BankMatchedPage } from "../features/banking/BankMatchedPage";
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
import { DocumentsPage } from "../features/documents/DocumentsPage";
import { ExpensePage } from "../features/expenses/ExpensePage";
import { ExpenseSubmittedPage } from "../features/expenses/ExpenseSubmittedPage";
import { BillApprovedPage } from "../features/money-out/BillApprovedPage";
import { BillReviewPage } from "../features/money-out/BillReviewPage";
import { BillsPage } from "../features/money-out/BillsPage";
import { DocumentReviewPage } from "../features/money-out/DocumentReviewPage";
import { DuplicatePage } from "../features/money-out/DuplicatePage";
import { EvidenceDetailPage } from "../features/money-out/EvidenceDetailPage";
import { EvidencePage } from "../features/money-out/EvidencePage";
import { UploadPage } from "../features/money-out/UploadPage";
import { HomePage } from "../features/home/HomePage";
import { InventoryPage } from "../features/inventory/InventoryPage";
import { MoneyPage } from "../features/money/MoneyPage";
import { RecordsPage } from "../features/sales/RecordsPage";
import { ReportsPage } from "../features/reports/ReportsPage";
import { SettingsPage } from "../features/settings/SettingsPage";
import { TasksPage } from "../features/tasks/TasksPage";
import { ToolPlaceholder, ToolsPage } from "../features/tools/ToolsPage";
import { WorkspacePage } from "../features/workspace/WorkspacePage";
import { useActiveTenant } from "../lib/ui-hooks";
import { navigate } from "../lib/router";
import { LEGACY_REDIRECTS } from "./nav";

function Redirect({ to }: { to: string }): null {
  useEffect(() => {
    navigate(to);
  }, [to]);
  return null;
}

/** Route dispatch — v2 information architecture: four destinations
 * (Home, Tasks, Money, Ask) plus the More-tools expert hub. Legacy v1
 * paths redirect through LEGACY_REDIRECTS so old deep links keep working.
 * Expert surfaces landing in later phases render an honest placeholder
 * rather than a dead link. */
export function RoutePage({ path }: { path: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const legacy = LEGACY_REDIRECTS[path];
  if (legacy) return <Redirect to={legacy} />;
  const detail = path.match(/^\/app\/tools\/accounting\/accounts\/([^/]+)$/);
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
  // UX v2 money-out lane — parameterized subroutes resolve before the switch.
  const billDuplicate = path.match(/^\/app\/money\/bills\/([^/]+)\/duplicate$/);
  if (billDuplicate) return <DuplicatePage billId={decodeURIComponent(billDuplicate[1] ?? "")} />;
  const billApproved = path.match(/^\/app\/money\/bills\/([^/]+)\/approved$/);
  if (billApproved) return <BillApprovedPage billId={decodeURIComponent(billApproved[1] ?? "")} />;
  const billDetail = path.match(/^\/app\/money\/bills\/([^/]+)$/);
  if (billDetail) return <BillReviewPage billId={decodeURIComponent(billDetail[1] ?? "")} />;
  const documentDetail = path.match(/^\/app\/money\/documents\/([^/]+)$/);
  if (documentDetail) {
    return <DocumentReviewPage evidenceId={decodeURIComponent(documentDetail[1] ?? "")} />;
  }
  const evidenceDetail = path.match(/^\/app\/money\/evidence\/([^/]+)$/);
  if (evidenceDetail) {
    return <EvidenceDetailPage evidenceId={decodeURIComponent(evidenceDetail[1] ?? "")} />;
  }
  const expenseSubmitted = path.match(/^\/app\/tools\/expense\/([^/]+)\/submitted$/);
  if (expenseSubmitted) {
    return <ExpenseSubmittedPage claimId={decodeURIComponent(expenseSubmitted[1] ?? "")} />;
  }
  switch (path) {
    case "/app":
    case "/app/":
    case "/app/home":
      return <HomePage />;
    case "/app/tasks":
      return <TasksPage />;
    case "/app/money":
      return <MoneyPage />;
    case "/app/ask":
      return <AskPage />;
    case "/app/ask/history":
      return <ChatHistoryPage />;
    case "/app/ask/settings":
      return <AiSettingsPage />;
    case "/app/ask/memory-cleared":
      return <MemoryClearedPage />;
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
    case "/app/tools":
      return <ToolsPage />;
    case "/app/workspace":
      return <WorkspacePage />;
    case "/app/settings":
      return <SettingsPage />;
    // ── Money sub-surfaces (Phase 3 lanes build the journeys) ──
    case "/app/money/incoming":
      return <IncomingPage tenant={tenant} />;
    case "/app/money/invoices/new":
      return <InvoiceNewPage tenant={tenant} />;
    case "/app/money/outgoing":
    case "/app/money/bills":
      return <BillsPage />;
    case "/app/money/documents/new":
      return <UploadPage />;
    case "/app/money/evidence":
      return <EvidencePage />;
    case "/app/tools/expense":
      return <ExpensePage />;
    case "/app/money/bank":
      return <BankingPage />;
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
    // ── Expert tools — mounted real surfaces today ──
    case "/app/tools/accounting":
      return <AccountsPage />;
    case "/app/tools/reports":
      return <ReportsPage />;
    case "/app/tools/inventory":
      return <InventoryPage />;
    case "/app/tools/documents":
      return <DocumentsPage />;
    case "/app/tools/automations":
      return <AutomationsPage />;
    case "/app/tools/customers":
      return (
        <ContactsPage
          tenant={tenant}
          kind="CUSTOMER"
          title="Customers"
          description="People who pay you."
          singular="Customer"
        />
      );
    case "/app/tools/vendors":
      return (
        <ContactsPage
          tenant={tenant}
          kind="VENDOR"
          title="Vendors"
          description="People you pay."
          singular="Vendor"
        />
      );
    // ── Expert tools landing in Phase 4/5 — typed placeholder, no dead end ──
    case "/app/tools/payments":
      return <PaymentsPage />;
    case "/app/tools/expenses":
      return (
        <ToolPlaceholder
          title="Expenses"
          body="Employee expense submission and review — landing with the outgoing-money lane."
        />
      );
    case "/app/tools/close":
      return (
        <ToolPlaceholder
          title="Close the month"
          body="Period checklist, blockers and the close preview — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/procurement":
      return (
        <ToolPlaceholder
          title="Procurement"
          body="Purchase requests and order flow — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/projects":
      return (
        <ToolPlaceholder
          title="Projects"
          body="Project profitability — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/assets":
      return (
        <ToolPlaceholder
          title="Assets"
          body="Fixed assets and depreciation schedules — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/tax":
      return (
        <ToolPlaceholder
          title="Tax"
          body="Tax readiness and filings — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/treasury":
      return (
        <ToolPlaceholder
          title="Cash ahead"
          body="Forecast, runway and treasury positions — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/group":
      return (
        <ToolPlaceholder
          title="Group reporting"
          body="Consolidated view across entities — landing with the expert-surfaces phase."
        />
      );
    case "/app/tools/audit":
      return (
        <ToolPlaceholder
          title="Audit"
          body="Auditor workspace — evidence and trail. Landing with the expert-surfaces phase."
        />
      );
    default:
      return <HomePage />;
  }
}
