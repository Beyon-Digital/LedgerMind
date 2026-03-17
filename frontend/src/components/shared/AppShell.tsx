"use client";

import { CopilotPanel } from "./CopilotPanel";
import { EntitySwitcher } from "./EntitySwitcher";
import { ModeToggle } from "./ModeToggle";

export function AppShell({ children }: { children: React.ReactNode }): JSX.Element {
  return (
    <div>
      <header>
        <h1>LedgerMind Dashboard</h1>
        <ModeToggle />
        <EntitySwitcher />
      </header>
      <main>{children}</main>
      <CopilotPanel />
    </div>
  );
}
