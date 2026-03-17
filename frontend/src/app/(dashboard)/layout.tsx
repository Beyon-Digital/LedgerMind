import { AppShell } from "../../components/shared/AppShell";

export default function DashboardLayout({ children }: { children: React.ReactNode }): JSX.Element {
  return <AppShell>{children}</AppShell>;
}
