import { useState } from "react";
import { PageHeader } from "@finops/ui";
import { Button, Tabs, TabsContent, TabsList, TabsTrigger } from "@finops/ui/primitives";
import { ClipboardCheck, Paperclip } from "@finops/ui/icons";

import { useHandToCopilot } from "../../app/copilot-context";
import { HeaderAction } from "../../app/HeaderAction";
import { settingsHref } from "../../app/nav";
import { useNeedsYouPages } from "../../lib/needs-you-hooks";
import { replace, useSearch } from "../../lib/router";
import { DoneForYou } from "../home/DoneForYou";
import { NeedsYouList } from "./NeedsYouList";

/** Needs you: everything that waits for you, from one read: approvals you may
 * decide, your own proposals from Copilot, pending suggestions and work you can
 * act on. Each row says who asked, what, when, how much and why it waits, and is
 * decided right here or opened at its record. */
function NeedsTab({ tools }: { tools: HTMLElement | null }): React.JSX.Element {
  const state = useNeedsYouPages();
  const { handDocument } = useHandToCopilot();
  return (
    <section aria-label="Needs you" className="flex w-full flex-col gap-4">
      <NeedsYouList
        state={state}
        tools={tools}
        emptyMessage="Nothing waiting."
        emptyAction={
          <Button size="compact" onClick={handDocument}>
            <Paperclip aria-hidden="true" />
            Hand Copilot a document
          </Button>
        }
      />
    </section>
  );
}

/** Inbox: what needs you, and what Copilot did on its own. The open tab lives in
 * the address. */
export function TasksPage(): React.JSX.Element {
  // The open list draws its own tools into the page's header.
  const [tools, setTools] = useState<HTMLElement | null>(null);
  const tab = new URLSearchParams(useSearch()).get("tab") === "done" ? "done" : "needs";
  return (
    <div className="lm-page">
      <PageHeader
        title="Inbox"
        actions={
          <>
            <span ref={setTools} className="contents" />
            <HeaderAction
              icon={ClipboardCheck}
              label="AI activity"
              href={settingsHref("ai", "activity")}
            />
          </>
        }
      />
      <Tabs
        value={tab}
        onValueChange={(next) => replace(next === "done" ? "/app/tasks?tab=done" : "/app/tasks")}
      >
        <TabsList aria-label="Inbox">
          <TabsTrigger value="needs">Needs you</TabsTrigger>
          <TabsTrigger value="done">Done for you</TabsTrigger>
        </TabsList>
        <TabsContent value={tab} className="pt-4">
          {tab === "done" ? <DoneForYou /> : <NeedsTab tools={tools} />}
        </TabsContent>
      </Tabs>
    </div>
  );
}
