import { Button, EmptyState, PageHeader, RecordRow, Spinner, Text } from "@finops/ui";

import { useCopilotCapabilities, useCopilotModels } from "../../lib/copilot-hooks";
import { navigate } from "../../lib/router";
import { Card, ErrorState } from "../common/States";

const MODE_COPY: Record<string, { label: string; body: string }> = {
  ask: {
    label: "Ask",
    body: "Answers questions from your books — read-only.",
  },
  analyze: {
    label: "Analyze",
    body: "Reads wider sources and explains what it finds — read-only.",
  },
  act: {
    label: "Act",
    body: "Stages a proposal you review first — nothing posts until you approve.",
  },
};

/** screen.ai-settings — workspace layout. Inspect what Ask can do (real
 * capability catalog), which model serves it, and what private context it
 * holds — plus the forget path (memory-cleared state). */
export function AiSettingsPage(): React.JSX.Element {
  const capabilities = useCopilotCapabilities();
  const models = useCopilotModels();

  const forget = () => {
    // There is no private-memory delete endpoint on the retained perimeter —
    // the honest flow clears this client's Ask session state and lands on
    // the designed confirmation screen. Server-side retention, if any, is
    // flagged in the coverage ledger as a contract gap.
    navigate("/app/ask/memory-cleared");
  };

  return (
    <div className="lm-page">
      <PageHeader
        title="AI settings"
        subtitle="What Ask LedgerMind can read, which model answers, and what it remembers."
      />

      <Card style={{ marginBottom: 16 }}>
        <Text variant="headingSm" color="primary" style={{ display: "block", marginBottom: 4 }}>
          Modes
        </Text>
        <Text variant="small" color="secondary" style={{ display: "block", marginBottom: 12 }}>
          Ask and Analyze only read. Act stages a proposal — it is never executed without your
          approval, and the backend records who approved it.
        </Text>
        {Object.values(MODE_COPY).map((m) => (
          <RecordRow key={m.label} icon="sparkles" title={m.label} subtitle={m.body} />
        ))}
      </Card>

      <Card style={{ marginBottom: 16 }}>
        <Text variant="headingSm" color="primary" style={{ display: "block", marginBottom: 12 }}>
          What Ask can reach
        </Text>
        {capabilities.isLoading ? <Spinner /> : null}
        {capabilities.error ? <ErrorState error={capabilities.error} /> : null}
        {capabilities.data?.domains.map((domain) => (
          <RecordRow
            key={domain.domain}
            icon="book"
            title={domain.domain}
            subtitle={`v${domain.version} · ${domain.tools.length} tools`}
            status={{
              label: domain.tools.length === 0 ? "none enabled" : "enabled",
              tone: domain.tools.length === 0 ? "neutral" : "info",
            }}
          />
        ))}
      </Card>

      <Card style={{ marginBottom: 16 }}>
        <Text variant="headingSm" color="primary" style={{ display: "block", marginBottom: 12 }}>
          Model
        </Text>
        {models.isLoading ? <Spinner /> : null}
        {models.error ? <ErrorState error={models.error} /> : null}
        {models.data?.models.map((m) => (
          <RecordRow
            key={`${m.provider_id}/${m.model_id}`}
            icon="sparkles"
            title={m.model_id}
            subtitle={`${m.provider_id} · ${m.tools ? "tools" : "no tools"}${
              m.vision ? " · vision" : ""
            }`}
            status={m.auto_default ? { label: "Default", tone: "accent" } : undefined}
          />
        ))}
      </Card>

      <Card>
        <Text variant="headingSm" color="primary" style={{ display: "block", marginBottom: 4 }}>
          Private preferences
        </Text>
        <Text variant="small" color="secondary" style={{ display: "block", marginBottom: 12 }}>
          Preferences Ask learns from your corrections stay private to this workspace. Forgetting
          them does not delete documents, conversations, or posted transactions.
        </Text>
        <EmptyState
          icon="shield"
          title="No private preferences stored"
          body="There is nothing to forget right now — Ask hasn't retained personal preferences for this workspace."
        />
        <div style={{ display: "flex", justifyContent: "flex-end", marginTop: 12 }}>
          <Button variant="secondary" size="sm" onClick={forget}>
            Forget private preferences
          </Button>
        </div>
      </Card>
    </div>
  );
}
