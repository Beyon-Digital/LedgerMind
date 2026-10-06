import { Button, EmptyState, PageHeader, Text } from "@finops/ui";

import { navigate } from "../../lib/router";
import { Card } from "../common/States";

/** screen.memory-cleared — workspace layout. Confirmation after the
 * AI-settings forget action: preferences cleared, sources untouched. */
export function MemoryClearedPage(): React.JSX.Element {
  return (
    <div className="lm-page">
      <PageHeader title="AI settings" subtitle="Ask LedgerMind — private context." />
      <Card>
        <EmptyState
          icon="check"
          title="Memory cleared"
          body="Ask no longer uses your private preferences in this workspace. Documents, conversations and posted transactions are untouched."
          action={
            <Button size="sm" onClick={() => navigate("/app/ask")}>
              Back to Ask
            </Button>
          }
        />
        <Text variant="caption" color="tertiary" style={{ display: "block", textAlign: "center" }}>
          Clearing memory does not change anything already in your books.
        </Text>
      </Card>
    </div>
  );
}
