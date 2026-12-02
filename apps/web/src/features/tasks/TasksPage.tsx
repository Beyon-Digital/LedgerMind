import { PageHeader } from "@finops/ui";
import { Button } from "@finops/ui/primitives";
import { ClipboardCheck, Paperclip } from "lucide-react";

import { useHandToCopilot } from "../../app/copilot-context";
import { HeaderAction } from "../../app/HeaderAction";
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
      <PageHeader
        title="Needs you"
        actions={
          <HeaderAction icon={ClipboardCheck} label="AI activity" href="/app/ask/activity" />
        }
      />
      <section aria-label="Needs you" className="flex w-full flex-col gap-4">
        <NeedsYouList
          state={state}
          emptyMessage="Nothing waiting."
          emptyAction={
            <Button size="compact" onClick={handDocument}>
              <Paperclip aria-hidden="true" />
              Hand Copilot a document
            </Button>
          }
        />
      </section>
    </div>
  );
}
