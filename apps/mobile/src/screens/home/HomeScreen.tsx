import React from "react";

import { ScreenShell } from "../../components/shell";
import { ComingUp } from "./ComingUp";
import { CashFlow } from "./MoneyCards";
import { MoneyTiles } from "./MoneyTiles";
import { TodayCard } from "./TodayCard";

/** Home — a fixed dashboard, the same for everyone (ADR-0017): today's ring,
 * four tiles (bank, profit, owed to you, to pay), cash in and out, and what is
 * coming up. The rows that need you are the Inbox's. */
export function HomeScreen(): React.JSX.Element {
  return (
    <ScreenShell route="/home" title="Home">
      <TodayCard />
      <MoneyTiles />
      <CashFlow />
      <ComingUp />
    </ScreenShell>
  );
}
