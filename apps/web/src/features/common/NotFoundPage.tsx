import { Button } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";

/** Shown for any /app path that matches no route, instead of silently
 * rendering Home (which hid mistyped links and stale bookmarks). */
export function NotFoundPage({ path }: { path: string }): React.JSX.Element {
  return (
    <main className="flex max-w-reading flex-col items-start gap-4 p-8">
      <h1 className="text-2xl font-semibold text-text" style={{ letterSpacing: "-0.01em" }}>
        We couldn’t find that page
      </h1>
      <p className="text-base text-text-2">
        Nothing is at <span className="font-medium text-text">{path}</span>. The link may be
        mistyped or out of date.
      </p>
      <Button variant="primary" onClick={() => navigate("/app/home")}>
        Go to Home
      </Button>
    </main>
  );
}
