//! Each tab is its own native stack, so its root can carry the platform header
//! (a large title on iOS). `ScreenShell` supplies the title and actions.

import React from "react";
import { Stack } from "expo-router";

export function TabStack(): React.JSX.Element {
  return <Stack screenOptions={{ headerShown: false }} />;
}
