import { PageHeader, RecordRow, Spinner } from "@finops/ui";
import { SectionTitle } from "@finops/ui/primitives";

import { useCopilotCapabilities, useCopilotModels } from "../../lib/copilot-hooks";
import { Card, ErrorState } from "../common/States";
import { AutonomySection } from "./AutonomySection";
import { MemoryNotesCard } from "./MemoryNotesCard";

/** screen.ai-settings: autonomy, the model that answers, and saved notes. */
export function AiSettingsPage(): React.JSX.Element {
  const capabilities = useCopilotCapabilities();
  const models = useCopilotModels();
  const domains = capabilities.data?.domains ?? [];

  return (
    <div className="lm-page">
      <PageHeader title="AI settings" />

      <AutonomySection />

      <Card style={{ marginBottom: 16 }}>
        <SectionTitle icon="sparkles" className="mb-3">
          Model
        </SectionTitle>
        {models.isLoading ? <Spinner /> : null}
        {models.error ? <ErrorState error={models.error} /> : null}
        {models.data?.models.map((m) => (
          <RecordRow
            key={`${m.provider_id}/${m.model_id}`}
            icon={m.vision ? "image" : m.tools ? "tool" : "message"}
            title={m.model_id}
            subtitle={`${m.provider_id} · ${m.tools ? "tools" : "no tools"}${
              m.vision ? " · vision" : ""
            }`}
            status={m.auto_default ? { label: "Default", tone: "accent" } : undefined}
          />
        ))}
      </Card>

      <Card style={{ marginBottom: 16 }}>
        <MemoryNotesCard />
      </Card>

      {capabilities.error ? <ErrorState error={capabilities.error} /> : null}
      {domains.length > 0 ? (
        // The tool catalog is for whoever is checking reach: closed by default.
        <details>
          <summary className="text-sm text-text-2">
            Available tools ({domains.reduce((total, domain) => total + domain.tools.length, 0)})
          </summary>
          <ul className="mt-2 flex flex-col gap-1 text-sm text-text-2">
            {domains.map((domain) => (
              <li key={domain.domain}>
                {domain.domain} · {domain.tools.length}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </div>
  );
}
