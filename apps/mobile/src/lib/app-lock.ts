//! App lock: an opt-in check with Face ID or a fingerprint (the device passcode
//! as fallback) when the app starts and when it returns after more than a
//! minute away.
//!
//! It guards the screen, not the session: the token stays in SecureStore under
//! the same rules, and signing out never needs the check. The choice is kept
//! in SecureStore and outlives a sign-out, so a session that ends by itself
//! does not turn the lock off. When the setting cannot be read, the app asks.

import { useSyncExternalStore } from "react";
import { Platform, type AppStateStatus } from "react-native";
import * as LocalAuthentication from "expo-local-authentication";
import * as SecureStore from "expo-secure-store";

import { authSessionVersion, onAuthChange, readAccessToken } from "./auth";

const LOCK_KEY = "ledgermind.app_lock";

/** Away for longer than this and the app asks again. */
export const LOCK_AFTER_MS = 60_000;

export interface AppLockState {
  /** The person turned the lock on, on this device. */
  enabled: boolean;
  /** Nothing of the books may be shown until the device confirms them. */
  locked: boolean;
  /** The app is not in front, so the app switcher must not show the books. */
  covered: boolean;
}

const OPEN: AppLockState = { enabled: false, locked: false, covered: false };

let state: AppLockState = OPEN;
let leftAt: number | null = null;
/** The session version at boot: unchanged means a restored session, not a
 * person who has just signed in. */
let bootVersion = 0;
let hadSession = false;
/** The person has been confirmed in this run. */
let unlockedOnce = false;
let stopAuth: (() => void) | null = null;
const listeners = new Set<() => void>();

function update(patch: Partial<AppLockState>): void {
  const next = { ...state, ...patch };
  if (
    next.enabled === state.enabled &&
    next.locked === state.locked &&
    next.covered === state.covered
  )
    return;
  state = next;
  for (const listener of listeners) listener();
}

export function appLockState(): AppLockState {
  return state;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useAppLock(): AppLockState {
  return useSyncExternalStore(subscribe, appLockState, appLockState);
}

/** Read the choice and lock if it is on: call once at boot, after the session
 * is restored and before anything is shown. */
export async function hydrateAppLock(): Promise<void> {
  // The web export is a preview and has no device check.
  if (Platform.OS === "web") return;
  let enabled: boolean;
  try {
    enabled = (await SecureStore.getItemAsync(LOCK_KEY)) === "on";
  } catch {
    enabled = true;
  }
  bootVersion = authSessionVersion();
  stopAuth?.();
  stopAuth = onAuthChange(followSession);
  hadSession = readAccessToken() !== null;
  update({ enabled, locked: enabled && hadSession });
}

function followSession(): void {
  const signedIn = readAccessToken() !== null;
  // Signed out: there is nothing left to guard, and sign-in must be reachable.
  if (!signedIn) {
    hadSession = false;
    update({ locked: false });
    return;
  }
  // The stored session came back after boot rather than from a sign-in.
  if (!hadSession && authSessionVersion() === bootVersion && !unlockedOnce)
    update({ locked: state.enabled });
  hadSession = true;
}

/** Follow the app in and out of the foreground. */
export function noteAppState(
  next: AppStateStatus,
  now: number = Date.now(),
): void {
  const guarded = state.enabled && readAccessToken() !== null;
  if (next === "active") {
    const away = leftAt === null ? null : now - leftAt;
    leftAt = null;
    // A clock turned back while away is no reason to stay open.
    const stale = away !== null && (away < 0 || away > LOCK_AFTER_MS);
    update({ covered: false, locked: state.locked || (guarded && stale) });
    return;
  }
  // From the first notice, "inactive" included: iOS says only that while the
  // app waits in the app switcher, for however long.
  leftAt ??= now;
  // Already locked: the lock is up, and the system's own prompt is what made
  // the app inactive. Covering it would ask again as soon as it is cancelled.
  update({ covered: guarded && !state.locked });
}

// ---------------------------------------------------------------------------
// the check
// ---------------------------------------------------------------------------

/** What the check came to. `impossible`: the device has no passcode, face or
 * fingerprint left to check with. */
export type UnlockResult = "ok" | "cancelled" | "failed" | "impossible";

const CANCELLED = new Set(["user_cancel", "app_cancel", "system_cancel"]);
const IMPOSSIBLE = new Set([
  "passcode_not_set",
  "not_enrolled",
  "not_available",
]);

/** One system prompt at a time: a second would cancel the first. */
let asking: Promise<UnlockResult> | null = null;

function confirmPerson(promptMessage: string): Promise<UnlockResult> {
  asking ??= LocalAuthentication.authenticateAsync({
    promptMessage,
    cancelLabel: "Cancel",
    disableDeviceFallback: false,
  })
    .then(
      (result): UnlockResult =>
        result.success
          ? "ok"
          : CANCELLED.has(result.error)
            ? "cancelled"
            : IMPOSSIBLE.has(result.error)
              ? "impossible"
              : "failed",
      (): UnlockResult => "failed",
    )
    .finally(() => {
      asking = null;
    });
  return asking;
}

export async function unlockApp(): Promise<UnlockResult> {
  const result = await confirmPerson("Unlock LedgerMind");
  if (result === "ok") {
    unlockedOnce = true;
    // On Android the passcode screen sends the app to the background: time
    // spent on it does not count as away.
    leftAt = null;
    update({ locked: false });
  }
  return result;
}

/** Turn the lock on or off. Both need the check: on, so a person cannot lock
 * themselves out; off, so someone holding an open phone cannot remove it.
 * Resolves to whether the change was made. */
export async function setAppLock(on: boolean): Promise<boolean> {
  const result = await confirmPerson(
    on ? "Turn on app lock" : "Turn off app lock",
  );
  if (result !== "ok") return false;
  try {
    if (on) await SecureStore.setItemAsync(LOCK_KEY, "on");
    else await SecureStore.deleteItemAsync(LOCK_KEY);
  } catch {
    return false;
  }
  unlockedOnce = true;
  leftAt = null;
  update({ enabled: on, locked: false, ...(on ? {} : { covered: false }) });
  return true;
}

/** What this device can check with, in words; null when nothing is enrolled. */
export async function deviceCheck(): Promise<string | null> {
  if (Platform.OS === "web") return null;
  try {
    const [hardware, enrolled, types] = await Promise.all([
      LocalAuthentication.hasHardwareAsync(),
      LocalAuthentication.isEnrolledAsync(),
      LocalAuthentication.supportedAuthenticationTypesAsync(),
    ]);
    if (!hardware || !enrolled) return null;
    const { FACIAL_RECOGNITION, FINGERPRINT } =
      LocalAuthentication.AuthenticationType;
    const ios = Platform.OS === "ios";
    // Android lists every sensor it has, not the one enrolled.
    if (types.includes(FACIAL_RECOGNITION) && types.includes(FINGERPRINT))
      return "face or fingerprint";
    if (types.includes(FACIAL_RECOGNITION)) return ios ? "Face ID" : "face";
    if (types.includes(FINGERPRINT)) return ios ? "Touch ID" : "fingerprint";
    return "iris";
  } catch {
    return null;
  }
}

export function resetAppLockForTests(): void {
  stopAuth?.();
  stopAuth = null;
  state = OPEN;
  leftAt = null;
  bootVersion = 0;
  hadSession = false;
  unlockedOnce = false;
  asking = null;
}
