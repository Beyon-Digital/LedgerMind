import React, { useSyncExternalStore } from "react";
import { View } from "react-native";
import {
  Stack,
  useGlobalSearchParams,
  usePathname,
  useRouter,
} from "expo-router";
import { useTheme } from "@finops/ui-native";

import { HeaderButton } from "../../components/shell";
import { WorkspaceGate } from "../../components/workspace-gate";
import { onAuthChange, readAccessToken } from "../../lib/auth";
import { rememberFirmLink, takeFirmLink } from "../../lib/firm";
import { rememberInvite, takeInvite } from "../../lib/settings";

/** iOS opens a page over a sheet as a sheet of its own (a link that arrives
 * while New is up), so every page has its header on from the start too. */
export const PAGE = { headerShown: true, title: "" } as const;

/** The header is on from the start: an iOS modal that switches its header on
 * after opening is rebuilt, which switches it off again, over and over. */
export const TODAY_SHEET = {
  presentation: "modal",
  headerShown: true,
  title: "Today",
} as const;

export const NEW_SHEET = {
  presentation: "modal",
  headerShown: true,
  title: "New",
} as const;

export const CHATS_SHEET = {
  presentation: "modal",
  headerShown: true,
  title: "Chats",
} as const;

const SHEETS = ["today", "create", "chats"];

/** Whether a page opened over a sheet: iOS gives it no Back of its own. */
export function overSheet(
  routes: readonly { key: string; name: string }[],
  key: string,
): boolean {
  const at = routes.findIndex((route) => route.key === key);
  return (
    at > 0 &&
    !SHEETS.includes(routes[at]!.name) &&
    routes.slice(0, at).some((route) => SHEETS.includes(route.name))
  );
}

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
  const pathname = usePathname();
  const { token: invite } = useGlobalSearchParams<{ token?: string }>();
  // Read when the session changes, not on every navigation.
  const opened = React.useRef({ pathname, invite });
  opened.current = { pathname, invite };

  React.useEffect(() => {
    if (!token) {
      // An invite link survives sign-in, as the web's return path does.
      const { pathname, invite } = opened.current;
      if (pathname === "/join" && invite) rememberInvite(invite);
      if (pathname === "/firm/join" && invite) rememberFirmLink(invite);
      router.replace("/sign-in");
      return;
    }
    const waiting = takeInvite();
    if (waiting)
      router.push({ pathname: "/join", params: { token: waiting } } as never);
    const firmLink = takeFirmLink();
    if (firmLink)
      router.push({
        pathname: "/firm/join",
        params: { token: firmLink },
      } as never);
  }, [token, router]);
  if (!token)
    return <View style={{ flex: 1, backgroundColor: colors.bgBase }} />;

  return (
    <WorkspaceGate>
      <Stack
        screenOptions={({ navigation, route }) => ({
          ...PAGE,
          ...(overSheet(navigation.getState().routes, route.key) && {
            headerLeft: () => (
              <HeaderButton
                icon="back"
                label="Back"
                color={colors.textPrimary}
                onPress={() => navigation.goBack()}
              />
            ),
          }),
        })}
      >
        <Stack.Screen name="(tabs)" options={{ headerShown: false }} />
        <Stack.Screen name="today" options={TODAY_SHEET} />
        <Stack.Screen name="create" options={NEW_SHEET} />
        <Stack.Screen name="chats" options={CHATS_SHEET} />
      </Stack>
    </WorkspaceGate>
  );
}
