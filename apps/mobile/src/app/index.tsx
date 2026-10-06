import React from "react";
import { Redirect } from "expo-router";
import { useSyncExternalStore } from "react";

import { onAuthChange, readAccessToken } from "../lib/auth";

export default function Index(): React.JSX.Element {
  const token = useSyncExternalStore(
    onAuthChange,
    readAccessToken,
    readAccessToken,
  );
  return <Redirect href={token ? "/(app)/home" : "/sign-in"} />;
}
