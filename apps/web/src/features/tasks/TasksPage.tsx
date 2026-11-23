import { Button } from "@finops/ui/primitives";

import { useHandToCopilot } from "../../app/copilot-context";
import { useNeedsYouPages } from "../../lib/needs-you-hooks";
import { NeedsYouList } from "./NeedsYouList";

/** Tasks: everything that waits for you, from one read: approvals you may
 * decide, your own proposals from Copilot, pending suggestions and work you can
 * act on. Each row says who asked, what, when, how much and why it waits, and is
 * decided right here or opened at its record. */
export function TasksPage(): React.JSX.Element {
  const state = useNeedsYouPages();
  const { handDocument } = useHandToCopilot();
  return (
    <div className="lm-page">
      <section aria-labelledby="needs-you-title" className="flex w-full flex-col gap-4">
        <h1 id="needs-you-title" className="m-0 text-2xl font-semibold text-text">
          Needs you
        </h1>
        <NeedsYouList
          state={state}
          emptyMessage="Nothing is waiting on you. Bills to approve and suggestions from Copilot will show up here."
          emptyAction={
            <Button size="compact" onClick={handDocument}>
              Hand Copilot a document
            </Button>
          }
        />
      </section>
    </div>
  );
}
