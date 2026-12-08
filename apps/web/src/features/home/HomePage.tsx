import { PageHeader } from "@finops/ui";

import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { CashFlowChart } from "./CashFlowChart";
import { ComingUp } from "./ComingUp";
import { HomeCards } from "./HomeCards";
import { NeedsYou } from "./NeedsYou";

/** Home: the same for every person. What needs you (left out when nothing
 * does), four cards, cash in and out, and what is coming up. No row is a primary
 * action: the page's one way into Copilot is the shell's labelled control. */
export function HomePage(): React.JSX.Element {
  const needs = useNeedsYouPreview();
  const needsEmpty = !needs.loading && !needs.failed && needs.items.length === 0;
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-8">
      <PageHeader title="Home" />
      {needsEmpty ? null : <NeedsYou />}
      <HomeCards />
      <CashFlowChart />
      <ComingUp />
    </div>
  );
}
