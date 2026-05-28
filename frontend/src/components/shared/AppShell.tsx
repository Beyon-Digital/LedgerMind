import { useState } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { clsx } from "clsx";
import { BookOpen, FileText, Users, Package, ArrowLeftRight, BarChart3, Bot, Menu, LogOut, CreditCard, Building2, Shield, Globe, MessageSquare, ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { ModeToggle } from "./ModeToggle";
import { EntitySwitcher } from "./EntitySwitcher";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useBankConnections, useCopilotSuggestions } from "@/lib/hooks/useApi";
import i18n from "@/lib/i18n";

const LOCALES = [
  { code: "en", label: "English" },
  { code: "es", label: "Español" },
  { code: "de", label: "Deutsch" },
  { code: "fr", label: "Français" },
  { code: "hi", label: "हिन्दी" },
  { code: "ar", label: "العربية" },
];

export function AppShell({ children }: { children: React.ReactNode }) {
  const { t } = useTranslation();
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [localeOpen, setLocaleOpen] = useState(false);
  const location = useLocation();
  const navigate = useNavigate();
  const { logout, user, activeEntity } = useAuthStore();
  const { data: suggestions = [] } = useCopilotSuggestions(activeEntity?.id);
  const { data: connections = [] } = useBankConnections(activeEntity?.id);
  const pendingApprovals = suggestions.filter((s) => s.status === "pending").length;
  const connectionStatus = connections.length > 0 ? connections[0].status : "No bank linked";

  const navItems = [
    { path: "/dashboard", label: t("nav_dashboard"), icon: BarChart3 },
    { path: "/dashboard/ledger", label: t("nav_ledger"), icon: BookOpen },
    { path: "/dashboard/invoices", label: t("nav_invoices"), icon: FileText },
    { path: "/dashboard/payroll", label: t("nav_payroll"), icon: Users },
    { path: "/dashboard/inventory", label: t("nav_inventory"), icon: Package },
    { path: "/dashboard/reconciliation", label: t("nav_reconciliation"), icon: ArrowLeftRight },
    { path: "/dashboard/reports", label: t("nav_reports"), icon: BarChart3 },
    { path: "/dashboard/copilot", label: t("nav_copilot"), icon: Bot },
    { path: "/dashboard/chat", label: "Chat", icon: MessageSquare },
  ];

  const settingsItems = [
    { path: "/dashboard/billing", label: t("nav_billing"), icon: CreditCard },
    { path: "/dashboard/settings/org", label: t("nav_org_settings"), icon: Building2 },
    { path: "/dashboard/settings/access", label: t("nav_access"), icon: Shield },
  ];

  function switchLocale(code: string) {
    i18n.changeLanguage(code);
    localStorage.setItem("ledgermind_locale", code);
    setLocaleOpen(false);
  }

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
          <div className="mt-4 border-t border-gray-100 pt-4">
            <p className="mb-1 px-3 text-xs font-semibold uppercase tracking-wide text-gray-400">{t("nav_settings")}</p>
            {settingsItems.map((item) => {
              const Icon = item.icon;
              const active = location.pathname === item.path;
              return (
                <Link key={item.path} to={item.path} onClick={() => setSidebarOpen(false)} className={clsx("flex items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors", active ? "bg-ledger-green/10 text-ledger-green" : "text-gray-600 hover:bg-gray-100 hover:text-gray-900")}>
                  <Icon className="h-5 w-5" />
                  <span>{item.label}</span>
                </Link>
              );
            })}
          </div>
        </nav>
      </aside>
      <div className="flex flex-1 flex-col overflow-hidden">
        <header className="flex h-16 items-center justify-between border-b border-gray-200 bg-white px-4 lg:px-6">
          <button type="button" aria-label="Open navigation" className="p-2 text-gray-600 hover:text-gray-900 lg:hidden" onClick={() => setSidebarOpen(true)}>
            <Menu className="h-6 w-6" />
          </button>
          <div className="ml-auto flex items-center gap-3">
            <div className="hidden text-right sm:block">
              <p className="text-sm font-medium text-gray-900">{user?.name ?? ""}</p>
              <p className="text-xs text-gray-500">{connectionStatus}</p>
            </div>
            <EntitySwitcher />
            <ModeToggle />
            {/* Locale switcher */}
            <div className="relative">
              <button
                type="button"
                aria-haspopup="listbox"
                aria-expanded={localeOpen}
                onClick={() => setLocaleOpen((o) => !o)}
                className="flex items-center gap-1.5 rounded-lg border border-gray-300 px-3 py-1.5 text-sm text-gray-700 hover:bg-gray-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-green"
              >
                <Globe className="h-4 w-4" />
                <span className="hidden sm:inline">{LOCALES.find((l) => l.code === i18n.language)?.label ?? "EN"}</span>
                <ChevronDown className={clsx("h-3 w-3 transition-transform", localeOpen && "rotate-180")} />
              </button>
              {localeOpen && (
                <div
                  className="absolute right-0 top-full z-50 mt-1 w-40 rounded-lg border border-gray-200 bg-white shadow-lg"
                  role="listbox"
                >
                  {LOCALES.map((locale) => (
                    <button
                      key={locale.code}
                      type="button"
                      role="option"
                      aria-selected={i18n.language === locale.code}
                      onClick={() => switchLocale(locale.code)}
                      className="flex w-full items-center gap-2 px-4 py-2 text-sm text-gray-700 hover:bg-gray-50 first:rounded-t-lg last:rounded-b-lg focus-visible:bg-gray-50 focus-visible:outline-none"
                    >
                      {locale.label}
                    </button>
                  ))}
                </div>
              )}
            </div>
            <button
              type="button"
              onClick={() => { logout(); navigate("/login"); }}
              className="inline-flex items-center gap-1 rounded-lg border border-gray-300 px-3 py-1.5 text-sm text-gray-700 hover:bg-gray-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-green"
            >
              <LogOut className="h-4 w-4" /> {t("nav_logout")}
            </button>
          </div>
        </header>
        <main className="flex-1 overflow-y-auto p-4 lg:p-6">{children}</main>
      </div>
    </div>
  );
}
