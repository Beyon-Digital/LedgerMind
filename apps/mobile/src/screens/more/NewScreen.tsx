//! The "+ New" sheet, opened by the bar's "+".

import React from "react";
import { useRouter } from "expo-router";

import { NewMenu } from "../../components/new-menu";
import { ScreenShell } from "../../components/shell";

export function NewScreen(): React.JSX.Element {
  const router = useRouter();
  return (
    <ScreenShell
      route="/create"
      title="New"
      headerAction={{
        icon: "close",
        label: "Close",
        onPress: () => router.back(),
      }}
    >
      {/* Close first, so the page opens over where the person was. */}
      <NewMenu onChoose={() => router.back()} />
    </ScreenShell>
  );
}
