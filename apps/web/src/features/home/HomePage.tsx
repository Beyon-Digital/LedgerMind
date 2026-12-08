import { PageHeader } from "@finops/ui";

import { CashFlowChart } from "./CashFlowChart";
import { ComingUp } from "./ComingUp";
import { BankCard, OwedCard, ProfitCard } from "./HomeCards";
import { TodayCard } from "./TodayCard";

/** Home (ADR-0017): the same for every person, a picture first. The Today ring,
 * bank balances, what is owed each way, profit, cash and what is coming up. No
 * row is a primary action: the page's one way into Copilot is the shell's
 * labelled control. */
export function HomePage(): React.JSX.Element {
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-6">
      <PageHeader title="Home" />
      <TodayCard />
      <BankCard />
      <div className="grid grid-cols-1 gap-6 md:grid-cols-2">
        <OwedCard side="in" />
        <OwedCard side="out" />
      </div>
      <ProfitCard />
      <CashFlowChart />
      <ComingUp />
    </div>
  );
}
