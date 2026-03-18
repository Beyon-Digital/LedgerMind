import { Routes, Route, Navigate } from "react-router-dom";
import { AppShell } from "@/components/shared/AppShell";
import { CopilotPanel } from "@/components/shared/CopilotPanel";
import { LoginPage } from "@/pages/LoginPage";
import { RegisterPage } from "@/pages/RegisterPage";
import { DashboardPage } from "@/pages/DashboardPage";
import { LedgerPage } from "@/pages/LedgerPage";
import { InvoicesPage } from "@/pages/InvoicesPage";
import { PayrollPage } from "@/pages/PayrollPage";
import { InventoryPage } from "@/pages/InventoryPage";
import { ReconciliationPage } from "@/pages/ReconciliationPage";
import { ReportsPage } from "@/pages/ReportsPage";
import { CopilotPage } from "@/pages/CopilotPage";

function DashboardLayout({ children }: { children: React.ReactNode }) {
  return (
    <AppShell>
      {children}
      <CopilotPanel />
    </AppShell>
  );
}

export function App() {
  return (
    <Routes>
      <Route path="/login" element={<LoginPage />} />
      <Route path="/register" element={<RegisterPage />} />
      <Route path="/dashboard" element={<DashboardLayout><DashboardPage /></DashboardLayout>} />
      <Route path="/dashboard/ledger" element={<DashboardLayout><LedgerPage /></DashboardLayout>} />
      <Route path="/dashboard/invoices" element={<DashboardLayout><InvoicesPage /></DashboardLayout>} />
      <Route path="/dashboard/payroll" element={<DashboardLayout><PayrollPage /></DashboardLayout>} />
      <Route path="/dashboard/inventory" element={<DashboardLayout><InventoryPage /></DashboardLayout>} />
      <Route path="/dashboard/reconciliation" element={<DashboardLayout><ReconciliationPage /></DashboardLayout>} />
      <Route path="/dashboard/reports" element={<DashboardLayout><ReportsPage /></DashboardLayout>} />
      <Route path="/dashboard/copilot" element={<DashboardLayout><CopilotPage /></DashboardLayout>} />
      <Route path="*" element={<Navigate to="/dashboard" replace />} />
    </Routes>
  );
}
