import { Suspense, useEffect } from "react";
import { Skeleton } from "@finops/ui/primitives";

import { NotFoundPage } from "../features/common/NotFoundPage";
import { returnRoute } from "../features/gst-returns/api";
import { HomePage } from "../features/home/HomePage";
import { useActiveTenant } from "../lib/ui-hooks";
import { replace } from "../lib/router";
import { lazyPage } from "./lazy-page";
import { LEGACY_REDIRECTS } from "./nav";

// Home opens with the app. Each page below is fetched when it is first opened.
const AccountDetailPage = lazyPage(() =>
  import("../features/accounting/AccountDetailPage").then((m) => m.AccountDetailPage),
);
const AccountsPage = lazyPage(() =>
  import("../features/accounting/AccountsPage").then((m) => m.AccountsPage),
);
const AskPage = lazyPage(() => import("../features/ask/AskPage").then((m) => m.AskPage));
const AskCancelledPage = lazyPage(() =>
  import("../features/ask/AskProposalPages").then((m) => m.AskCancelledPage),
);
const AskProposalPage = lazyPage(() =>
  import("../features/ask/AskProposalPages").then((m) => m.AskProposalPage),
);
const AskResultPage = lazyPage(() =>
  import("../features/ask/AskProposalPages").then((m) => m.AskResultPage),
);
const ChatHistoryPage = lazyPage(() =>
  import("../features/ask/ChatHistoryPage").then((m) => m.ChatHistoryPage),
);
const AssetsPage = lazyPage(() =>
  import("../features/assets/AssetsPage").then((m) => m.AssetsPage),
);
const BankMatchPage = lazyPage(() =>
  import("../features/banking/BankMatchPage").then((m) => m.BankMatchPage),
);
const BankMatchedPage = lazyPage(() =>
  import("../features/banking/BankMatchedPage").then((m) => m.BankMatchedPage),
);
const BankingPage = lazyPage(() =>
  import("../features/banking/BankingPage").then((m) => m.BankingPage),
);
const RulesPage = lazyPage(() =>
  import("../features/banking/rules/RulesPage").then((m) => m.RulesPage),
);
const RuleEditorPage = lazyPage(() =>
  import("../features/banking/rules/RuleEditorPage").then((m) => m.RuleEditorPage),
);
const ReviewQueuePage = lazyPage(() =>
  import("../features/banking/ReviewQueuePage").then((m) => m.ReviewQueuePage),
);
const ClosePage = lazyPage(() => import("../features/close/ClosePage").then((m) => m.ClosePage));
const OutcomeRecoveryPage = lazyPage(() =>
  import("../features/common/RecoveryPages").then((m) => m.OutcomeRecoveryPage),
);
const PeriodBlockedPage = lazyPage(() =>
  import("../features/common/RecoveryPages").then((m) => m.PeriodBlockedPage),
);
const ContactsPage = lazyPage(() =>
  import("../features/contacts/ContactsPage").then((m) => m.ContactsPage),
);
const PartyRecordPage = lazyPage(() =>
  import("../features/contacts/PartyRecordPage").then((m) => m.PartyRecordPage),
);
const ClaimsListPage = lazyPage(() =>
  import("../features/expenses/ClaimsListPage").then((m) => m.ClaimsListPage),
);
const ExpensePage = lazyPage(() =>
  import("../features/expenses/ExpensePage").then((m) => m.ExpensePage),
);
const ExpenseSubmittedPage = lazyPage(() =>
  import("../features/expenses/ExpenseSubmittedPage").then((m) => m.ExpenseSubmittedPage),
);
const PaidExpensePage = lazyPage(() =>
  import("../features/expenses/PaidExpensePage").then((m) => m.PaidExpensePage),
);
const GroupPage = lazyPage(() => import("../features/group/GroupPage").then((m) => m.GroupPage));
const InventoryItemPage = lazyPage(() =>
  import("../features/inventory/InventoryItemPage").then((m) => m.InventoryItemPage),
);
const InventoryPage = lazyPage(() =>
  import("../features/inventory/InventoryPage").then((m) => m.InventoryPage),
);
const TurnaroundPage = lazyPage(() =>
  import("../features/inventory/TurnaroundPage").then((m) => m.TurnaroundPage),
);
const WarehousesPage = lazyPage(() =>
  import("../features/inventory/WarehousesPage").then((m) => m.WarehousesPage),
);
const ItemsPage = lazyPage(() => import("../features/items/ItemsPage").then((m) => m.ItemsPage));
const JournalDetailPage = lazyPage(() =>
  import("../features/journal/JournalDetailPage").then((m) => m.JournalDetailPage),
);
const JournalPage = lazyPage(() =>
  import("../features/journal/JournalPage").then((m) => m.JournalPage),
);
const AllContactsPage = lazyPage(() =>
  import("../features/lists/AllContactsPage").then((m) => m.AllContactsPage),
);
const CreditNotesPage = lazyPage(() =>
  import("../features/lists/CreditNotesPage").then((m) => m.CreditNotesPage),
);
const PaymentsMadePage = lazyPage(() =>
  import("../features/lists/PaymentsMadePage").then((m) => m.PaymentsMadePage),
);
const PaymentsReceivedPage = lazyPage(() =>
  import("../features/lists/PaymentsReceivedPage").then((m) => m.PaymentsReceivedPage),
);
const QuotesPage = lazyPage(() => import("../features/lists/QuotesPage").then((m) => m.QuotesPage));
const VendorCreditsPage = lazyPage(() =>
  import("../features/lists/VendorCreditsPage").then((m) => m.VendorCreditsPage),
);
const IncomingPage = lazyPage(() =>
  import("../features/money-in/IncomingPage").then((m) => m.IncomingPage),
);
const InvoiceDetailPage = lazyPage(() =>
  import("../features/money-in/InvoiceDetailPage").then((m) => m.InvoiceDetailPage),
);
const InvoiceIssuedPage = lazyPage(() =>
  import("../features/money-in/InvoiceIssuedPage").then((m) => m.InvoiceIssuedPage),
);
const InvoiceNewPage = lazyPage(() =>
  import("../features/money-in/InvoiceNewPage").then((m) => m.InvoiceNewPage),
);
const InvoiceReviewPage = lazyPage(() =>
  import("../features/money-in/InvoiceReviewPage").then((m) => m.InvoiceReviewPage),
);
const ReceiptPage = lazyPage(() =>
  import("../features/money-in/ReceiptPage").then((m) => m.ReceiptPage),
);
const ReceiptRecordedPage = lazyPage(() =>
  import("../features/money-in/ReceiptRecordedPage").then((m) => m.ReceiptRecordedPage),
);
const BillApprovedPage = lazyPage(() =>
  import("../features/money-out/BillApprovedPage").then((m) => m.BillApprovedPage),
);
const BillNewPage = lazyPage(() =>
  import("../features/money-out/BillNewPage").then((m) => m.BillNewPage),
);
const BillReviewPage = lazyPage(() =>
  import("../features/money-out/BillReviewPage").then((m) => m.BillReviewPage),
);
const BillsPage = lazyPage(() =>
  import("../features/money-out/BillsPage").then((m) => m.BillsPage),
);
const DocumentReviewPage = lazyPage(() =>
  import("../features/money-out/DocumentReviewPage").then((m) => m.DocumentReviewPage),
);
const DuplicatePage = lazyPage(() =>
  import("../features/money-out/DuplicatePage").then((m) => m.DuplicatePage),
);
const EvidenceDetailPage = lazyPage(() =>
  import("../features/money-out/EvidenceDetailPage").then((m) => m.EvidenceDetailPage),
);
const EvidencePage = lazyPage(() =>
  import("../features/money-out/EvidencePage").then((m) => m.EvidencePage),
);
const UploadPage = lazyPage(() =>
  import("../features/money-out/UploadPage").then((m) => m.UploadPage),
);
const ApprovePaymentPage = lazyPage(() =>
  import("../features/payments/ApprovePage").then((m) => m.ApprovePaymentPage),
);
const PaymentRunsPage = lazyPage(() =>
  import("../features/payment-runs/RunsPage").then((m) => m.RunsPage),
);
const NewPaymentRunPage = lazyPage(() =>
  import("../features/payment-runs/NewRunPage").then((m) => m.NewRunPage),
);
const PaymentRunPage = lazyPage(() =>
  import("../features/payment-runs/RunPage").then((m) => m.RunPage),
);
const PaymentsPage = lazyPage(() =>
  import("../features/payments/PaymentsPage").then((m) => m.PaymentsPage),
);
const AdvancePage = lazyPage(() =>
  import("../features/paying/AdvancePage").then((m) => m.AdvancePage),
);
const PreparePaymentPage = lazyPage(() =>
  import("../features/payments/PreparePage").then((m) => m.PreparePaymentPage),
);
const ReleasePaymentPage = lazyPage(() =>
  import("../features/payments/ReleasePage").then((m) => m.ReleasePaymentPage),
);
const PaymentSentPage = lazyPage(() =>
  import("../features/payments/SentPage").then((m) => m.PaymentSentPage),
);
const PaymentSettledPage = lazyPage(() =>
  import("../features/payments/SettledPage").then((m) => m.PaymentSettledPage),
);
const ProjectsPage = lazyPage(() =>
  import("../features/projects/ProjectsPage").then((m) => m.ProjectsPage),
);
const PurchaseOrderPage = lazyPage(() =>
  import("../features/purchases/PurchaseOrderPage").then((m) => m.PurchaseOrderPage),
);
const PurchasesPage = lazyPage(() =>
  import("../features/purchases/PurchasesPage").then((m) => m.PurchasesPage),
);
const ReportsPage = lazyPage(() =>
  import("../features/reports/ReportsPage").then((m) => m.ReportsPage),
);
const SalesOrderPage = lazyPage(() =>
  import("../features/sales/SalesOrderPage").then((m) => m.SalesOrderPage),
);
const SalesOrdersPage = lazyPage(() =>
  import("../features/sales/SalesOrdersPage").then((m) => m.SalesOrdersPage),
);
const SettingsPage = lazyPage(() =>
  import("../features/settings/SettingsPage").then((m) => m.SettingsPage),
);
const TasksPage = lazyPage(() => import("../features/tasks/TasksPage").then((m) => m.TasksPage));
const ReturnPage = lazyPage(() =>
  import("../features/gst-returns/ReturnPage").then((m) => m.ReturnPage),
);
const StatementPage = lazyPage(() =>
  import("../features/gst-returns/StatementPage").then((m) => m.StatementPage),
);
const TaxPage = lazyPage(() => import("../features/tax/TaxPage").then((m) => m.TaxPage));
const TreasuryPage = lazyPage(() =>
  import("../features/treasury/TreasuryPage").then((m) => m.TreasuryPage),
);
const ClientPeoplePage = lazyPage(() =>
  import("../features/firm/ClientPeoplePage").then((m) => m.ClientPeoplePage),
);
const ClientsPage = lazyPage(() =>
  import("../features/firm/ClientsPage").then((m) => m.ClientsPage),
);
const FirmAttachPage = lazyPage(() =>
  import("../features/firm/FirmAttachPage").then((m) => m.FirmAttachPage),
);
const FirmInboxPage = lazyPage(() =>
  import("../features/firm/FirmInboxPage").then((m) => m.FirmInboxPage),
);
const FirmJoinPage = lazyPage(() =>
  import("../features/firm/FirmJoinPage").then((m) => m.FirmJoinPage),
);
const FirmTeamPage = lazyPage(() =>
  import("../features/firm/FirmTeamPage").then((m) => m.FirmTeamPage),
);
const BudgetsPage = lazyPage(() =>
  import("../features/reports/budgets/BudgetsPage").then((m) => m.BudgetsPage),
);
const BudgetEditorPage = lazyPage(() =>
  import("../features/reports/budgets/BudgetEditorPage").then((m) => m.BudgetEditorPage),
);
const ImportsPage = lazyPage(() =>
  import("../features/migration/ImportsPage").then((m) => m.ImportsPage),
);
const ImportPage = lazyPage(() =>
  import("../features/migration/ImportPage").then((m) => m.ImportPage),
);
const SetupPage = lazyPage(() => import("../features/setup/SetupPage").then((m) => m.SetupPage));
const ChartSetupPage = lazyPage(() =>
  import("../features/setup/ChartSetupPage").then((m) => m.ChartSetupPage),
);
const OpeningPage = lazyPage(() =>
  import("../features/setup/OpeningPage").then((m) => m.OpeningPage),
);
const FirmTemplatesPage = lazyPage(() =>
  import("../features/setup/FirmTemplatesPage").then((m) => m.FirmTemplatesPage),
);
const RecurringPage = lazyPage(() =>
  import("../features/sending/RecurringPages").then((m) => m.RecurringPage),
);
const RecurringNewPage = lazyPage(() =>
  import("../features/sending/RecurringPages").then((m) => m.RecurringNewPage),
);
const RecurringDetailPage = lazyPage(() =>
  import("../features/sending/RecurringPages").then((m) => m.RecurringDetailPage),
);
const RemindersPage = lazyPage(() =>
  import("../features/sending/RemindersPage").then((m) => m.RemindersPage),
);
const SenderPage = lazyPage(() =>
  import("../features/sending/SenderPage").then((m) => m.SenderPage),
);
const SendPage = lazyPage(() => import("../features/sending/SendPage").then((m) => m.SendPage));
const JoinPage = lazyPage(() => import("../features/workspace/JoinPage").then((m) => m.JoinPage));
const WorkspacePage = lazyPage(() =>
  import("../features/workspace/WorkspacePage").then((m) => m.WorkspacePage),
);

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
  return (
    <Suspense fallback={<PageLoading />}>
      <OpenPage path={path} />
    </Suspense>
  );
}

/** Holds a page's place while its code is fetched: the shape of a toolbar and
 * a few rows, and no words. */
function PageLoading(): React.JSX.Element {
  return (
    <div data-slot="page-loading" aria-busy="true" className="flex flex-col gap-4 py-6">
      <Skeleton className="h-10 w-1/3" />
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
    </div>
  );
}

function OpenPage({ path }: { path: string }): React.JSX.Element {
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
  const clientImport = path.match(/^\/app\/setup\/import\/([^/]+)$/);
  if (clientImport) return <ImportPage importId={decodeURIComponent(clientImport[1] ?? "")} />;
  const budget = path.match(/^\/app\/tools\/reports\/budgets\/(?!new$)([^/]+)$/);
  if (budget) return <BudgetEditorPage budgetId={decodeURIComponent(budget[1] ?? "")} />;
  const paymentRun = path.match(/^\/app\/money\/payments\/runs\/(?!new$)([^/]+)$/);
  if (paymentRun) return <PaymentRunPage runId={decodeURIComponent(paymentRun[1] ?? "")} />;
  const sending = path.match(/^\/app\/money\/invoices\/([^/]+)\/send$/);
  if (sending) return <SendPage headerId={decodeURIComponent(sending[1] ?? "")} />;
  const recurring = path.match(/^\/app\/sales\/recurring\/(?!new$)([^/]+)$/);
  if (recurring) return <RecurringDetailPage id={decodeURIComponent(recurring[1] ?? "")} />;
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
  // One GST return, or one month's GSTR-2B. Its own key: nothing typed for one
  // period may reach another.
  const gst = returnRoute(path);
  if (gst)
    return gst.kind === "return" ? (
      <ReturnPage key={path} returnRef={gst.ref} />
    ) : (
      <StatementPage key={path} registrationId={gst.registrationId} month={gst.month} />
    );
  // A firm's own screens (ADR-0018): one client's people sits under Clients.
  const firmClient = path.match(/^\/app\/firm\/clients\/([^/]+)$/);
  if (firmClient) return <ClientPeoplePage tenantId={decodeURIComponent(firmClient[1] ?? "")} />;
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
    case "/app/firm":
      return <ClientsPage />;
    case "/app/firm/inbox":
      return <FirmInboxPage />;
    case "/app/firm/team":
      return <FirmTeamPage />;
    case "/app/firm/attach":
      return <FirmAttachPage />;
    case "/app/firm/join":
      return <FirmJoinPage />;
    case "/app/firm/templates":
      return <FirmTemplatesPage />;
    case "/app/setup":
      return <SetupPage />;
    case "/app/setup/chart":
      return <ChartSetupPage />;
    case "/app/setup/import":
      return <ImportsPage />;
    case "/app/setup/opening":
      return <OpeningPage />;
    case "/app/sales/recurring":
      return <RecurringPage />;
    case "/app/sales/recurring/new":
      return <RecurringNewPage />;
    case "/app/sales/reminders":
      return <RemindersPage />;
    case "/app/settings/sender":
      return <SenderPage />;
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
    case "/app/money/bank/rules":
      return <RulesPage />;
    case "/app/money/bank/rules/new":
      return <RuleEditorPage mode="new" />;
    case "/app/money/bank/rules/edit":
      return <RuleEditorPage mode="edit" />;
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
    case "/app/money/payments/runs":
      return <PaymentRunsPage />;
    case "/app/money/payments/runs/new":
      return <NewPaymentRunPage />;
    case "/app/money/payments/prepare":
      return <PreparePaymentPage />;
    case "/app/money/payments/advance":
      return <AdvancePage />;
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
    case "/app/tools/reports/budgets":
      return <BudgetsPage />;
    case "/app/tools/reports/budgets/new":
      return <BudgetEditorPage budgetId={null} />;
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
