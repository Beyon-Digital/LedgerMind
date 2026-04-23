import { useMemo } from "react";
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
import { TaxFilingPage } from "@/pages/TaxFilingPage";
import { BillingPage } from "@/pages/BillingPage";
import { OrgSettingsPage } from "@/pages/OrgSettingsPage";
import { AccessPage } from "@/pages/AccessPage";
import { ChatPage } from "@/pages/ChatPage";
import { useAuthStore } from "@/lib/stores/auth-store";

function DashboardLayout({ children }: { children: React.ReactNode }) {
  return (
    <AppShell>
      {children}
      <CopilotPanel />
    </AppShell>
  );
}

function ProtectedRoute({ children }: { children: React.ReactNode }) {
  const { token, user } = useAuthStore();
  const isAuthenticated = useMemo(() => Boolean(token && user), [token, user]);
  return isAuthenticated ? children : <Navigate to="/login" replace />;
}

export function App() {
  const { token, user } = useAuthStore();
  const defaultRoute = token && user ? "/dashboard" : "/login";

  return (
    <Routes>
      <Route path="/login" element={<LoginPage />} />
      <Route path="/register" element={<RegisterPage />} />
      <Route path="/dashboard" element={<ProtectedRoute><DashboardLayout><DashboardPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/ledger" element={<ProtectedRoute><DashboardLayout><LedgerPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/invoices" element={<ProtectedRoute><DashboardLayout><InvoicesPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/payroll" element={<ProtectedRoute><DashboardLayout><PayrollPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/inventory" element={<ProtectedRoute><DashboardLayout><InventoryPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/reconciliation" element={<ProtectedRoute><DashboardLayout><ReconciliationPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/reports" element={<ProtectedRoute><DashboardLayout><ReportsPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/copilot" element={<ProtectedRoute><DashboardLayout><CopilotPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/tax-filing" element={<ProtectedRoute><DashboardLayout><TaxFilingPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/billing" element={<ProtectedRoute><DashboardLayout><BillingPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/settings/org" element={<ProtectedRoute><DashboardLayout><OrgSettingsPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/settings/access" element={<ProtectedRoute><DashboardLayout><AccessPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="/dashboard/chat" element={<ProtectedRoute><DashboardLayout><ChatPage /></DashboardLayout></ProtectedRoute>} />
      <Route path="*" element={<Navigate to={defaultRoute} replace />} />
    </Routes>
  );
}
