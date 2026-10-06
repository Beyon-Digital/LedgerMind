import React, { useSyncExternalStore } from "react";
import { View } from "react-native";
import { Stack, useRouter } from "expo-router";
import { useTheme } from "@finops/ui-native";

import { onAuthChange, readAccessToken } from "../../lib/auth";

/** (app) group root — a plain Stack. The four v2 destinations live in
 * the nested (tabs) group; expert/secondary surfaces are stack screens
 * pushed on top (their back affordance is the platform back gesture and
 * the in-screen back action). */
export default function AppLayout(): React.JSX.Element {
  const { colors } = useTheme();
  const token = useSyncExternalStore(
    onAuthChange,
    readAccessToken,
    readAccessToken,
  );
  const router = useRouter();

  React.useEffect(() => {
    if (!token) router.replace("/sign-in");
  }, [token, router]);
  if (!token)
    return <View style={{ flex: 1, backgroundColor: colors.bgBase }} />;

  return <Stack screenOptions={{ headerShown: false }} />;
}
