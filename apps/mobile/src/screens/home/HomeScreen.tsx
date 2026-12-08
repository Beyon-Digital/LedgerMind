import React from "react";

import { ScreenShell } from "../../components/shell";
import { ComingUp } from "./ComingUp";
import { BankCard, CashFlow, OwedCards, ProfitCard } from "./MoneyCards";
import { NeedsYou } from "./NeedsYou";

/** Home — a fixed dashboard, the same for everyone (requirements 2.1, 2.2):
 * what needs you, the bank accounts, what you are owed and what you owe, profit
 * and loss, cash in and out, and what is coming up. Done for you is the Inbox's
 * second tab. */
export function HomeScreen(): React.JSX.Element {
  return (
    <ScreenShell route="/home" title="Home">
      <NeedsYou />
      <BankCard />
      <OwedCards />
      <ProfitCard />
      <CashFlow />
      <ComingUp />
    </ScreenShell>
  );
}
