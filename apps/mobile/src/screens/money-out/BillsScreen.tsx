//! Bills — the list with its status filters and totals. Opening a bill leads to
//! its review, which handles possible duplicates and posted bills.

import React from "react";
import { useRouter } from "expo-router";

import { ScreenShell } from "../../components/shell";
import { StatusDocumentList } from "../money/StatusDocumentList";

export function BillsScreen(): React.JSX.Element {
  const router = useRouter();
  return (
    <ScreenShell
      route="/money/bills"
      title="Bills"
      headerActions={[
        {
          icon: "payments",
          label: "Pay bills",
          onPress: () => router.push("/payments/prepare" as never),
        },
        {
          icon: "plus",
          label: "Add a bill",
          onPress: () => router.push("/money/documents/new" as never),
        },
      ]}
    >
      <StatusDocumentList kind="BILL" />
    </ScreenShell>
  );
}
