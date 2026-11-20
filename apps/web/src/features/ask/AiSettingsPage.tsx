import { actCopy } from "@finops/api-client";
import { PageHeader, RecordRow, Spinner, Text } from "@finops/ui";

import { useAutonomy } from "../../lib/autonomy-hooks";
import { useCopilotCapabilities, useCopilotModels } from "../../lib/copilot-hooks";
import { Card, ErrorState } from "../common/States";
import { AutonomySection } from "./AutonomySection";
import { MemoryNotesCard } from "./MemoryNotesCard";

/** screen.ai-settings — workspace layout. Inspect what Ask can do (real
 * capability catalog) and which model serves it. */
export function AiSettingsPage(): React.JSX.Element {
  const capabilities = useCopilotCapabilities();
  const models = useCopilotModels();
  const autonomy = useAutonomy();
  const copy = actCopy(autonomy.data);
  const modes = [
    { label: "Ask", body: "Answers questions from your books — read-only." },
    { label: "Analyze", body: "Reads wider sources and explains what it finds — read-only." },
    { label: "Act", body: copy.act },
  ];

  return (
    <div className="lm-page">
      <PageHeader
        title="AI settings"
        subtitle="What Copilot may do on its own, what it can read and which model answers."
      />

      <AutonomySection />

      <Card style={{ marginBottom: 16 }}>
        <Text variant="headingSm" color="primary" style={{ display: "block", marginBottom: 4 }}>
          Modes
        </Text>
        <Text variant="small" color="secondary" style={{ display: "block", marginBottom: 12 }}>
          {copy.intro}
        </Text>
        {modes.map((m) => (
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
        <MemoryNotesCard />
      </Card>
    </div>
  );
}
