/**
 * TopNav — the top navigation region of the Dashboard_Layout.
 *
 * Anchored to the top viewport edge and fixed in position (`fixed top-0`) so it
 * stays fully visible while the main content region scrolls (Requirements 3.1,
 * 3.5). It begins to the right of the 240px sidebar (`left-60`) and stretches to
 * the right viewport edge (`right-0`), sitting above the main content region.
 */
export function TopNav(): React.JSX.Element {
  return (
    <header className="fixed left-60 right-0 top-0 z-10 flex h-16 items-center justify-between border-b border-border bg-surface px-6">
      <div className="text-sm font-medium text-ink">Dashboard</div>
      <div className="flex items-center gap-4">
        <span className="text-sm text-muted">Acme Corp</span>
        <div
          aria-hidden
          className="h-8 w-8 rounded-full border border-border bg-bg"
        />
      </div>
    </header>
  );
}
