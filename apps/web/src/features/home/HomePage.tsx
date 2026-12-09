import { PageHeader } from "@finops/ui";

import { CashFlowChart } from "./CashFlowChart";
import { ComingUp } from "./ComingUp";
import { MoneyTiles } from "./MoneyTiles";
import { TodayAction } from "./TodayAction";
import { useToday } from "./useToday";

/** Home (ADR-0017): the same for every person. Four figures, cash and what is
 * coming up; Today and its streak sit behind a header button. No row is a
 * primary action: the page's one way into Copilot is the shell's labelled
 * control. */
export function HomePage(): React.JSX.Element {
  // Read here, not in the dialog, so a closed day is recorded while Home is open.
  const today = useToday();
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-6">
      <PageHeader title="Home" actions={<TodayAction today={today} />} />
      <MoneyTiles />
      <CashFlowChart />
      <ComingUp />
    </div>
  );
}
