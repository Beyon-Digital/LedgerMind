//! Invoices — the list with its status filters and totals. New invoice and
//! Receive payment are the page's actions in the header.

import React from "react";
import { useRouter } from "expo-router";

import { ScreenShell } from "../../components/shell";
import { StatusDocumentList } from "./StatusDocumentList";

export function IncomingScreen(): React.JSX.Element {
  const router = useRouter();
  return (
    <ScreenShell
      route="/money/incoming"
      measure="list"
      title="Invoices"
      headerActions={[
        {
          icon: "money-in",
          label: "Receive payment",
          onPress: () => router.push("/money/receipts/new" as never),
        },
        {
          icon: "plus",
          label: "New invoice",
          onPress: () => router.push("/money/invoices/new" as never),
        },
      ]}
    >
      <StatusDocumentList kind="INVOICE" />
    </ScreenShell>
  );
}
