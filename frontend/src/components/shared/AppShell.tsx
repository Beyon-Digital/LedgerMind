import { useState } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { clsx } from "clsx";
import { BookOpen, FileText, Users, Package, ArrowLeftRight, BarChart3, Bot, Menu, LogOut } from "lucide-react";
import { ModeToggle } from "./ModeToggle";
import { EntitySwitcher } from "./EntitySwitcher";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useBankConnections, useCopilotSuggestions } from "@/lib/hooks/useApi";

const navItems = [
  { path: "/dashboard", label: "Dashboard", icon: BarChart3 },
  { path: "/dashboard/ledger", label: "Ledger", icon: BookOpen },
  { path: "/dashboard/invoices", label: "Invoices", icon: FileText },
  { path: "/dashboard/payroll", label: "Payroll", icon: Users },
  { path: "/dashboard/inventory", label: "Inventory", icon: Package },
  { path: "/dashboard/reconciliation", label: "Reconciliation", icon: ArrowLeftRight },
  { path: "/dashboard/reports", label: "Reports", icon: BarChart3 },
  { path: "/dashboard/copilot", label: "AI Copilot", icon: Bot },
];

export function AppShell({ children }: { children: React.ReactNode }) {
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const location = useLocation();
  const navigate = useNavigate();
  const { logout, user, activeEntity } = useAuthStore();
  const { data: suggestions = [] } = useCopilotSuggestions(activeEntity?.id);
  const { data: connections = [] } = useBankConnections(activeEntity?.id);
  const pendingApprovals = suggestions.filter((suggestion) => suggestion.status === "pending").length;
  const connectionStatus = connections.length > 0 ? connections[0].status : "No bank linked";

  return (
    <div className="flex h-screen overflow-hidden bg-gray-50">
      {sidebarOpen && <div className="fixed inset-0 z-30 bg-black/50 lg:hidden" onClick={() => setSidebarOpen(false)} />}
      <aside className={clsx("fixed inset-y-0 left-0 z-40 flex w-64 flex-col border-r border-gray-200 bg-white transition-transform lg:static lg:translate-x-0", sidebarOpen ? "translate-x-0" : "-translate-x-full")}>
        <div className="flex h-16 items-center gap-2 border-b border-gray-200 px-6">
          <BookOpen className="h-6 w-6 text-ledger-green" />
          <span className="text-lg font-bold text-gray-900">LedgerMind</span>
        </div>
        <nav className="flex-1 space-y-1 overflow-y-auto p-4">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = location.pathname === item.path;
            return (
              <Link key={item.path} to={item.path} onClick={() => setSidebarOpen(false)} className={clsx("flex items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors", active ? "bg-ledger-green/10 text-ledger-green" : "text-gray-600 hover:bg-gray-100 hover:text-gray-900")}>
                <Icon className="h-5 w-5" />
                <span className="flex-1">{item.label}</span>
                {item.path === "/dashboard/copilot" && pendingApprovals > 0 && (
                  <span className="rounded-full bg-credit-purple px-2 py-0.5 text-xs text-white">{pendingApprovals}</span>
                )}
              </Link>
            );
          })}
        </nav>
      </aside>
      <div className="flex flex-1 flex-col overflow-hidden">
        <header className="flex h-16 items-center justify-between border-b border-gray-200 bg-white px-4 lg:px-6">
          <button type="button" aria-label="Open navigation" className="p-2 text-gray-600 hover:text-gray-900 lg:hidden" onClick={() => setSidebarOpen(true)}>
            <Menu className="h-6 w-6" />
          </button>
          <div className="ml-auto flex items-center gap-4">
            <div className="hidden text-right sm:block">
              <p className="text-sm font-medium text-gray-900">{user?.name ?? ""}</p>
              <p className="text-xs text-gray-500">{connectionStatus}</p>
            </div>
            <EntitySwitcher />
            <ModeToggle />
            <button onClick={() => { logout(); navigate('/login'); }} className="inline-flex items-center gap-1 rounded-lg border border-gray-300 px-3 py-1.5 text-sm text-gray-700 hover:bg-gray-50">
              <LogOut className="h-4 w-4" /> Logout
            </button>
          </div>
        </header>
        <main className="flex-1 overflow-y-auto p-4 lg:p-6">{children}</main>
      </div>
    </div>
  );
}
