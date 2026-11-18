import { Button } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { DecisionList } from "./DecisionList";
import { useDecisions } from "./useDecisions";

/** Tasks — everything waiting on a decision from you: workflow approvals plus
 * AI suggestions. Each row says who asked, what, when and how much, and can be
 * decided right here or opened at its record. */
export function TasksPage(): React.JSX.Element {
  const state = useDecisions();
  return (
    <div className="lm-page">
      <section aria-label="Decisions waiting for you" className="w-full">
        <DecisionList
          state={state}
          emptyMessage="Nothing is waiting on you. Bills to approve and suggestions from your assistant will show up here."
          emptyAction={<Button onClick={() => navigate("/app/money")}>Go to Money</Button>}
        />
      </section>
    </div>
  );
}
