import { Sidebar } from "./sidebar";
import { TopNav } from "./top-nav";

/**
 * DashboardLayout — the stable shell wrapping every authenticated page.
 *
 * Composes the fixed 240px {@link Sidebar}, the fixed {@link TopNav}, and a
 * fluid main content region. Child content is rendered exclusively inside the
 * main region and never inside the sidebar or top nav (Requirement 3.2).
 *
 * Layout mechanics:
 * - The sidebar (`fixed left-0`, `w-60`) and top nav (`fixed top-0`) are taken
 *   out of normal flow, so they stay pinned while the document scrolls
 *   (Requirement 3.5).
 * - The `<main>` is offset by the sidebar width (`ml-60`) and the top-nav
 *   height (`pt-16`). Because its left margin is a constant 240px, its width
 *   resolves to the viewport width minus 240px and reflows automatically on
 *   viewport resize while the sidebar width stays fixed (Requirements 3.1, 3.3,
 *   3.4).
 * - With no children, the sidebar and top nav still render (Requirement 3.6).
 */
export function DashboardLayout({
  children,
}: {
  children?: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="min-h-screen bg-bg">
      <Sidebar />
      <TopNav />
      <main className="ml-60 min-h-screen pt-16">
        <div className="p-6">{children}</div>
      </main>
    </div>
  );
}
