//! Settings → Data and API: export, API keys and webhooks. The owner's only.

import { ApiKeysSection } from "./ApiKeysSection";
import { ExportsSection } from "./ExportsSection";
import { WebhooksSection } from "./WebhooksSection";

export function DataAccessTab(): React.JSX.Element {
  return (
    <div className="flex max-w-reading flex-col gap-10">
      <ExportsSection />
      <ApiKeysSection />
      <WebhooksSection />
    </div>
  );
}
