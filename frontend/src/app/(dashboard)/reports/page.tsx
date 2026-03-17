"use client";

import { AuditTrailDrawer } from "../../../components/pro-mode/AuditTrailDrawer";
import { TrialBalance } from "../../../components/pro-mode/TrialBalance";
import { ComplianceCalendar } from "../../../components/shared/ComplianceCalendar";
import { useModeStore } from "../../../lib/stores/mode-store";

export default function ReportsPage(): JSX.Element {
  const { simpleMode } = useModeStore();
  if (simpleMode) {
    return <ComplianceCalendar deadlines={[{ name: "VAT Filing", date: "2026-04-15" }]} />;
  }
  return (
    <section>
      <TrialBalance debitTotal="1000.00" creditTotal="1000.00" currency="USD" />
      <AuditTrailDrawer events={[{ eventType: "JournalEntryCreated", occurredAt: "2026-01-01T00:00:00Z" }]} />
    </section>
  );
}
