//! Holds the app behind its lock. At a cold start nothing below it mounts, so
//! no screen reads or draws anything until the person is confirmed. After
//! that the app stays mounted underneath, so unlocking returns to the same
//! place, and the lock is drawn above everything, open sheets included.

import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  AppState,
  BackHandler,
  Modal,
  Platform,
  StyleSheet,
  View,
} from "react-native";
import {
  allowScreenCaptureAsync,
  preventScreenCaptureAsync,
} from "expo-screen-capture";
import { FullWindowOverlay } from "react-native-screens";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Button, NText, Notice, useTheme } from "@finops/ui-native";

import {
  noteAppState,
  unlockApp,
  useAppLock,
  type UnlockResult,
} from "../lib/app-lock";
import { signOut } from "../lib/auth";
import { LogoMark } from "./shell";

const PROBLEM: Partial<Record<UnlockResult, string>> = {
  failed: "That didn’t work. Try again.",
  impossible:
    "This device has no passcode, face or fingerprint set up. Set one up, or sign out and sign in again.",
};

/** The mark and the name, and nothing of the books. While the app is only out
 * of the way (`asking` false) there is nothing to press either. */
function LockScreen({ asking }: { asking: boolean }): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<UnlockResult | null>(null);

  const unlock = useCallback(async () => {
    setBusy(true);
    setResult(null);
    const outcome = await unlockApp();
    setBusy(false);
    setResult(outcome);
  }, []);

  // Asked for at once: the button is for a second try.
  useEffect(() => {
    if (asking) void unlock();
  }, [asking, unlock]);

  const problem = result ? PROBLEM[result] : undefined;
  return (
    <View
      testID="app-lock"
      accessibilityViewIsModal
      style={[
        styles.lock,
        {
          backgroundColor: colors.bgBase,
          paddingTop: insets.top + 24,
          paddingBottom: insets.bottom + 24,
        },
      ]}
    >
      <View style={styles.mark}>
        <LogoMark size={72} />
        <NText variant="title" color={colors.textPrimary}>
          LedgerMind
        </NText>
      </View>
      {asking ? (
        <View style={styles.actions}>
          {problem ? <Notice tone="warning">{problem}</Notice> : null}
          <Button
            block
            size="lg"
            loading={busy}
            disabled={busy}
            onPress={() => void unlock()}
          >
            Unlock
          </Button>
          <Button
            variant="ghost"
            style={{ alignSelf: "center" }}
            onPress={() => void signOut()}
          >
            Sign out
          </Button>
        </View>
      ) : null}
    </View>
  );
}

/** Above the whole app: a sheet is its own window layer on both platforms, so
 * a view beside the navigator would sit under it. */
function AboveEverything({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  if (Platform.OS === "ios")
    return <FullWindowOverlay>{children}</FullWindowOverlay>;
  return (
    <Modal
      visible
      animationType="none"
      statusBarTranslucent
      navigationBarTranslucent
      onRequestClose={() => BackHandler.exitApp()}
    >
      {children}
    </Modal>
  );
}

const SECURE_KEY = "app-lock";

/** Android takes the recent-apps picture as the app leaves, before a cover can
 * be drawn, so while the lock is on the window is marked secure: the system
 * shows a blank card. It also stops screenshots, which is why it is only on
 * with the lock. iOS waits for the cover and needs none of this. */
function useSecureWindow(on: boolean): void {
  useEffect(() => {
    if (!on || Platform.OS !== "android") return;
    void preventScreenCaptureAsync(SECURE_KEY).catch(() => undefined);
    return () => {
      void allowScreenCaptureAsync(SECURE_KEY).catch(() => undefined);
    };
  }, [on]);
}

export function AppLock({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  const { enabled, locked, covered } = useAppLock();
  useSecureWindow(enabled);

  useEffect(() => {
    const subscription = AppState.addEventListener("change", (next) =>
      noteAppState(next),
    );
    return () => subscription.remove();
  }, []);

  const opened = useRef(false);
  if (!locked) opened.current = true;

  return (
    <>
      {opened.current ? children : null}
      {locked || covered ? (
        <AboveEverything>
          <LockScreen asking={locked && !covered} />
        </AboveEverything>
      ) : null}
    </>
  );
}

const styles = StyleSheet.create({
  lock: { flex: 1, paddingHorizontal: 24 },
  mark: { flex: 1, alignItems: "center", justifyContent: "center", gap: 16 },
  actions: { gap: 10 },
});
