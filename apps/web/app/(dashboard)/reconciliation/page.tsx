"use client";

/**
 * Reconciliation route — the launcher for the `Reconciliation_Override_Form`
 * (design Directory Layout: `app/(dashboard)/reconciliation/page.tsx`).
 *
 * Overriding an AI reconciliation is a complex data-entry task, so it is
 * presented in a right-side `Slideover` via the overlay manager (Req 7.1). This
 * page is the reachable entry point in the sidebar navigation so the
 * `Reconciliation_Override_Form` (task 10.1) is not orphaned; the form itself
 * owns submission, the `invoice:approve` scope gate, and success/failure states.
 *
 * Focus returns to the launching control when the Slideover is dismissed
 * (Req 7.5): the opener button is passed to `openSlideover`.
 */

import { useRef } from "react";

import { ReconciliationOverrideForm } from "@/components/reconciliation-override-form";
import { useOverlays } from "@/components/overlay-provider";

export default function ReconciliationPage(): React.JSX.Element {
  const overlays = useOverlays();
  const openerRef = useRef<HTMLButtonElement | null>(null);

  return (
    <section className="space-y-4">
      <header>
        <h1 className="text-xl font-semibold text-ink">Reconciliation</h1>
        <p className="text-sm text-muted">
          Review AI reconciliation decisions and override a mismatched bank
          transaction with a stated reason.
        </p>
      </header>

      <div className="rounded-md border border-border bg-surface p-6">
        <p className="mb-4 text-sm text-muted">
          Open the override form to correct a reconciliation for the active
          context.
        </p>
        <button
          ref={openerRef}
          type="button"
          onClick={() =>
            overlays.openSlideover(
              <ReconciliationOverrideForm />,
              openerRef.current ?? undefined,
            )
          }
          className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white"
        >
          Override a reconciliation
        </button>
      </div>
    </section>
  );
}
