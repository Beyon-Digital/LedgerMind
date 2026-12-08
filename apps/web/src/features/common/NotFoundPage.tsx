import { PageHeader } from "@finops/ui";
import { Button, IconChip } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";

/** Shown for any /app path that matches no route, instead of silently
 * rendering Home (which hid mistyped links and stale bookmarks). */
export function NotFoundPage({ path }: { path: string }): React.JSX.Element {
  return (
    <main className="flex max-w-reading flex-col items-start gap-4 p-8">
      <PageHeader title="We couldn’t find that page" />
      <IconChip icon="search" size="lg" />
      <p className="text-base font-medium text-text">{path}</p>
      <Button variant="primary" onClick={() => navigate("/app/home")}>
        Go to Home
      </Button>
    </main>
  );
}
