import React from "react";

import { ScreenShell } from "../../components/shell";
import { ComingUp } from "./ComingUp";
import { BankCard, CashFlow, OwedCards, ProfitCard } from "./MoneyCards";
import { TodayCard } from "./TodayCard";

/** Home — a fixed dashboard, the same for everyone (ADR-0017): today's ring,
 * the bank accounts, what you are owed and what you owe, profit and loss, cash
 * in and out, and what is coming up. The rows that need you are the Inbox's. */
export function HomeScreen(): React.JSX.Element {
  return (
    <ScreenShell route="/home" title="Home">
      <TodayCard />
      <BankCard />
      <OwedCards />
      <ProfitCard />
      <CashFlow />
      <ComingUp />
    </ScreenShell>
  );
}
