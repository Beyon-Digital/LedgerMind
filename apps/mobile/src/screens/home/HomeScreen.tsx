import React from "react";
import { useRouter } from "expo-router";

import { ScreenShell } from "../../components/shell";
import { useToday } from "../../lib/today-hooks";
import { ComingUp } from "./ComingUp";
import { CashFlow } from "./MoneyCards";
import { MoneyTiles } from "./MoneyTiles";
import { NextStepCard, NextStepSkeleton } from "./NextStepCard";
import { useNextStep } from "./use-next-step";

/** Home — first the one thing worth doing now, then a fixed dashboard, the same
 * for everyone (ADR-0017): four tiles (bank, profit, owed to you, to pay), cash
 * in and out, and what is coming up. Books with nothing in them yet leave the
 * last two out until they have something to show. Today's checks and the streak sit behind the header's flame, and the rows that need
 * you are the Inbox's. */
export function HomeScreen(): React.JSX.Element {
  const router = useRouter();
  // Read here too, so a clear day counts when Home is opened.
  const today = useToday();
  const { step, empty } = useNextStep();
  return (
    <ScreenShell
      route="/home"
      title="Home"
      headerAction={{
        icon: "flame",
        count: String(today.streak),
        label: `Today: ${today.done} of 4 done, ${today.streak} day streak`,
        onPress: () => router.push("/today" as never),
      }}
    >
      {step === undefined ? (
        <NextStepSkeleton />
      ) : step ? (
        <NextStepCard step={step} />
      ) : null}
      <MoneyTiles />
      <CashFlow hideEmpty={empty} />
      <ComingUp hideEmpty={empty} />
    </ScreenShell>
  );
}
