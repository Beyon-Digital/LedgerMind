import React from "react";
import { AppState, Platform, type AppStateStatus } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { NText } from "@finops/ui-native";

import { AppLock } from "../src/components/app-lock";
import {
  LOCK_AFTER_MS,
  appLockState,
  hydrateAppLock,
  noteAppState,
  resetAppLockForTests,
  setAppLock,
  unlockApp,
} from "../src/lib/app-lock";
import { AppLockCard } from "../src/screens/settings/AppLockCard";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockStore = new Map<string, string>();
const mockGet = jest.fn(async (key: string) => mockStore.get(key) ?? null);
const mockSet = jest.fn(async (key: string, value: string) => {
  mockStore.set(key, value);
});
jest.mock("expo-secure-store", () => ({
  getItemAsync: (key: string) => mockGet(key),
  setItemAsync: (key: string, value: string) => mockSet(key, value),
  deleteItemAsync: async (key: string) => {
    mockStore.delete(key);
  },
}));

const mockAuthenticate = jest.fn();
const mockHardware = jest.fn();
const mockEnrolled = jest.fn();
const mockTypes = jest.fn();
jest.mock("expo-local-authentication", () => ({
  AuthenticationType: { FINGERPRINT: 1, FACIAL_RECOGNITION: 2, IRIS: 3 },
  authenticateAsync: (...args: unknown[]) => mockAuthenticate(...args),
  hasHardwareAsync: () => mockHardware(),
  isEnrolledAsync: () => mockEnrolled(),
  supportedAuthenticationTypesAsync: () => mockTypes(),
}));

const mockPrevent = jest.fn<Promise<void>, [string]>(async () => undefined);
const mockAllow = jest.fn<Promise<void>, [string]>(async () => undefined);
jest.mock("expo-screen-capture", () => ({
  preventScreenCaptureAsync: (key: string) => mockPrevent(key),
  allowScreenCaptureAsync: (key: string) => mockAllow(key),
}));

let mockToken: string | null = "session";
let mockVersion = 0;
const mockAuthListeners = new Set<() => void>();
const mockSignOut = jest.fn(async () => {
  mockToken = null;
  mockVersion += 1;
  for (const listener of [...mockAuthListeners]) listener();
});
jest.mock("../src/lib/auth", () => ({
  readAccessToken: () => mockToken,
  authSessionVersion: () => mockVersion,
  onAuthChange: (listener: () => void) => {
    mockAuthListeners.add(listener);
    return () => mockAuthListeners.delete(listener);
  },
  signOut: () => mockSignOut(),
}));
const authChanged = () => {
  for (const listener of [...mockAuthListeners]) listener();
};

const KEY = "ledgermind.app_lock";
const yes = { success: true };
const no = (error: string) => ({ success: false, error });

let appStateListener: (state: AppStateStatus) => void = () => undefined;
const move = (state: AppStateStatus) => act(() => appStateListener(state));

/** The button takes no press while a check is running. */
const pressUnlock = async () => {
  await waitFor(() =>
    expect(
      screen.getByRole("button", { name: "Unlock", disabled: false }),
    ).toBeTruthy(),
  );
  fireEvent.press(screen.getByRole("button", { name: "Unlock" }));
};

const app = () =>
  mountScreen(
    <AppLock>
      <NText>The books</NText>
    </AppLock>,
  );

beforeEach(() => {
  resetAppLockForTests();
  mockStore.clear();
  mockToken = "session";
  mockVersion = 0;
  mockHardware.mockResolvedValue(true);
  mockEnrolled.mockResolvedValue(true);
  mockTypes.mockResolvedValue([2]);
  mockAuthenticate.mockResolvedValue(yes);
  jest
    .spyOn(AppState, "addEventListener")
    .mockImplementation((type, listener) => {
      if (type === "change") appStateListener = listener as never;
      return { remove: jest.fn() } as never;
    });
});
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  mockAuthenticate.mockReset();
  mockSignOut.mockClear();
  mockPrevent.mockClear();
  mockAllow.mockClear();
  mockGet.mockClear();
  mockSet.mockClear();
});

describe("when the app starts", () => {
  it("is open, and asks nothing, for a person who never turned the lock on", async () => {
    await hydrateAppLock();
    app();
    expect(screen.getByText("The books")).toBeTruthy();
    expect(mockAuthenticate).not.toHaveBeenCalled();
  });

  it("mounts nothing of the books until the device says who it is", async () => {
    mockStore.set(KEY, "on");
    let answer: (result: { success: boolean }) => void = () => undefined;
    mockAuthenticate.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    await hydrateAppLock();
    app();
    expect(screen.queryByText("The books")).toBeNull();
    expect(screen.getByText("LedgerMind")).toBeTruthy();
    expect(mockAuthenticate).toHaveBeenCalledTimes(1);
    // The device passcode is the fallback.
    expect(mockAuthenticate).toHaveBeenCalledWith(
      expect.objectContaining({ disableDeviceFallback: false }),
    );
    await act(async () => answer(yes));
    expect(screen.getByText("The books")).toBeTruthy();
  });

  it("stays locked when it is cancelled, and opens on another try", async () => {
    mockStore.set(KEY, "on");
    mockAuthenticate.mockResolvedValueOnce(no("user_cancel"));
    await hydrateAppLock();
    app();
    await waitFor(() => expect(mockAuthenticate).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("The books")).toBeNull();
    await pressUnlock();
    expect(await screen.findByText("The books")).toBeTruthy();
    expect(screen.queryByTestId("app-lock")).toBeNull();
  });

  it("asks once, not over and over, when the prompt itself takes the app out of front", async () => {
    mockStore.set(KEY, "on");
    let answer: (result: unknown) => void = () => undefined;
    mockAuthenticate.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    await hydrateAppLock();
    app();
    // iOS calls the app inactive while Face ID is up, and active after it.
    move("inactive");
    await act(async () => answer(no("user_cancel")));
    move("active");
    await act(async () => undefined);
    expect(mockAuthenticate).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Unlock")).toBeTruthy();
    expect(appLockState().locked).toBe(true);
  });

  it("does not lock the sign-in screen", async () => {
    mockStore.set(KEY, "on");
    mockToken = null;
    await hydrateAppLock();
    app();
    expect(screen.getByText("The books")).toBeTruthy();
    expect(mockAuthenticate).not.toHaveBeenCalled();
  });

  it("asks when the lock setting cannot be read, instead of opening", async () => {
    mockGet.mockRejectedValueOnce(new Error("keychain"));
    await hydrateAppLock();
    expect(appLockState().locked).toBe(true);
  });

  it("locks a session that is restored late, but not a fresh sign-in", async () => {
    mockStore.set(KEY, "on");
    mockToken = null;
    await hydrateAppLock();
    mockToken = "restored";
    authChanged();
    expect(appLockState().locked).toBe(true);

    resetAppLockForTests();
    mockToken = null;
    await hydrateAppLock();
    mockToken = "signed-in";
    mockVersion += 1;
    authChanged();
    expect(appLockState().locked).toBe(false);
  });
});

describe("when the app comes back", () => {
  const T0 = 1_000_000;
  const opened = async () => {
    mockStore.set(KEY, "on");
    await hydrateAppLock();
    await unlockApp();
    mockAuthenticate.mockClear();
  };

  it("locks after more than a minute away, and not at a minute", async () => {
    await opened();
    noteAppState("background", T0);
    noteAppState("active", T0 + LOCK_AFTER_MS);
    expect(appLockState().locked).toBe(false);
    noteAppState("background", T0);
    noteAppState("active", T0 + LOCK_AFTER_MS + 1);
    expect(appLockState().locked).toBe(true);
    expect(LOCK_AFTER_MS).toBe(60_000);
  });

  it("counts time spent in the app switcher, where iOS only says inactive", async () => {
    await opened();
    noteAppState("inactive", T0);
    noteAppState("active", T0 + LOCK_AFTER_MS + 1);
    expect(appLockState().locked).toBe(true);
  });

  it("is left as it was when the session behind it is renewed", async () => {
    await opened();
    mockToken = "renewed";
    authChanged();
    expect(appLockState().locked).toBe(false);
    noteAppState("background", T0);
    noteAppState("active", T0 + LOCK_AFTER_MS + 1);
    // Coming to the front is also when a renewal left undone goes through.
    mockToken = "renewed again";
    authChanged();
    expect(appLockState().locked).toBe(true);
  });

  it("locks when the clock was turned back while away", async () => {
    await opened();
    noteAppState("background", T0);
    noteAppState("active", T0 - 1);
    expect(appLockState().locked).toBe(true);
  });

  it("counts from when it left, not from a later notice", async () => {
    await opened();
    noteAppState("background", T0);
    noteAppState("background", T0 + 50_000);
    noteAppState("active", T0 + 70_000);
    expect(appLockState().locked).toBe(true);
  });

  it("does not ask again after the passcode screen itself took over a minute", async () => {
    await opened();
    noteAppState("background", T0);
    noteAppState("active", T0 + 70_000);
    // Android's passcode screen is another activity: the app leaves for it.
    noteAppState("background", T0 + 71_000);
    await unlockApp();
    noteAppState("active", T0 + 200_000);
    expect(appLockState().locked).toBe(false);
  });

  it("covers the books in the app switcher and lifts the cover on return", async () => {
    await opened();
    app();
    expect(screen.queryByTestId("app-lock")).toBeNull();
    move("inactive");
    expect(screen.getByTestId("app-lock")).toBeTruthy();
    expect(screen.queryByText("Unlock")).toBeNull();
    move("active");
    expect(screen.queryByTestId("app-lock")).toBeNull();
    expect(mockAuthenticate).not.toHaveBeenCalled();
  });

  it("covers nothing when the lock is off", async () => {
    await hydrateAppLock();
    app();
    move("inactive");
    expect(screen.queryByTestId("app-lock")).toBeNull();
  });

  it("keeps the screen underneath, so unlocking returns to the same place", async () => {
    await opened();
    app();
    mockAuthenticate.mockResolvedValue(no("user_cancel"));
    // The times are passed in: React's scheduler reads the real clock too.
    act(() => noteAppState("background", T0));
    act(() => noteAppState("active", T0 + 120_000));
    await waitFor(() => expect(mockAuthenticate).toHaveBeenCalledTimes(1));
    expect(screen.getByTestId("app-lock")).toBeTruthy();
    mockAuthenticate.mockResolvedValue(yes);
    await pressUnlock();
    // A boolean: a failed poll on the element would print its whole tree, which
    // takes longer than the wait allows.
    await waitFor(() =>
      expect(screen.queryByTestId("app-lock") === null).toBe(true),
    );
    expect(screen.getByText("The books")).toBeTruthy();
  });
});

describe("Android's recent-apps picture", () => {
  const onAndroid = () => jest.replaceProperty(Platform, "OS", "android");

  it("marks the window secure while the lock is on, and not after it is turned off", async () => {
    onAndroid();
    mockStore.set(KEY, "on");
    await hydrateAppLock();
    await unlockApp();
    app();
    expect(mockPrevent).toHaveBeenCalledTimes(1);
    expect(mockAllow).not.toHaveBeenCalled();
    await act(async () => void (await setAppLock(false)));
    expect(mockAllow).toHaveBeenCalledTimes(1);
    expect(mockAllow).toHaveBeenCalledWith(mockPrevent.mock.calls[0]![0]);
  });

  it("starts as soon as the lock is turned on", async () => {
    onAndroid();
    await hydrateAppLock();
    app();
    expect(mockPrevent).not.toHaveBeenCalled();
    await act(async () => void (await setAppLock(true)));
    expect(mockPrevent).toHaveBeenCalledTimes(1);
  });

  it("leaves iOS alone, where the cover is drawn in time", async () => {
    mockStore.set(KEY, "on");
    await hydrateAppLock();
    await unlockApp();
    app();
    expect(mockPrevent).not.toHaveBeenCalled();
  });
});

describe("the way out", () => {
  it("signs out from the lock screen, and keeps the lock for the next session", async () => {
    mockStore.set(KEY, "on");
    mockAuthenticate.mockResolvedValue(no("user_cancel"));
    await hydrateAppLock();
    app();
    fireEvent.press(await screen.findByText("Sign out"));
    await waitFor(() => expect(mockSignOut).toHaveBeenCalledTimes(1));
    expect(appLockState().locked).toBe(false);
    expect(mockStore.get(KEY)).toBe("on");
  });

  it("says when the device has nothing left to check with, and never opens by itself", async () => {
    mockStore.set(KEY, "on");
    mockAuthenticate.mockResolvedValue(no("passcode_not_set"));
    await hydrateAppLock();
    app();
    expect(await screen.findByText(/no passcode/)).toBeTruthy();
    expect(screen.queryByText("The books")).toBeNull();
    expect(screen.getByText("Sign out")).toBeTruthy();
  });

  it("stays locked when the check itself fails", async () => {
    mockStore.set(KEY, "on");
    mockAuthenticate.mockRejectedValue(new Error("native"));
    await hydrateAppLock();
    app();
    expect(
      await screen.findByText("That didn’t work. Try again."),
    ).toBeTruthy();
    expect(appLockState().locked).toBe(true);
  });
});

describe("turning it on and off", () => {
  it("checks the person first, then keeps the choice in SecureStore", async () => {
    await hydrateAppLock();
    mountScreen(<AppLockCard />);
    const control = await screen.findByRole("switch", {
      name: "Require Face ID",
    });
    expect(control.props.accessibilityState).toMatchObject({ checked: false });
    fireEvent.press(control);
    await waitFor(() => expect(mockStore.get(KEY)).toBe("on"));
    expect(mockAuthenticate).toHaveBeenCalledTimes(1);
    expect(appLockState()).toMatchObject({ enabled: true, locked: false });
  });

  it("changes nothing when the check is cancelled, either way", async () => {
    await hydrateAppLock();
    mockAuthenticate.mockResolvedValue(no("user_cancel"));
    expect(await setAppLock(true)).toBe(false);
    expect(mockStore.has(KEY)).toBe(false);

    mockAuthenticate.mockResolvedValue(yes);
    await setAppLock(true);
    mockAuthenticate.mockResolvedValue(no("user_cancel"));
    expect(await setAppLock(false)).toBe(false);
    expect(appLockState().enabled).toBe(true);
    expect(mockStore.get(KEY)).toBe("on");
  });

  it("does not claim to be on when the choice could not be saved", async () => {
    await hydrateAppLock();
    mockSet.mockRejectedValueOnce(new Error("full"));
    expect(await setAppLock(true)).toBe(false);
    expect(appLockState().enabled).toBe(false);
  });

  it("names the check the device has", async () => {
    mockTypes.mockResolvedValue([1]);
    await hydrateAppLock();
    mountScreen(<AppLockCard />);
    expect(
      await screen.findByRole("switch", { name: "Require Touch ID" }),
    ).toBeTruthy();
  });

  it("is not available where nothing is enrolled", async () => {
    mockEnrolled.mockResolvedValue(false);
    await hydrateAppLock();
    mountScreen(<AppLockCard />);
    expect(
      await screen.findByText("Not available on this device"),
    ).toBeTruthy();
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it("can still be turned off after the enrolled face is removed", async () => {
    mockStore.set(KEY, "on");
    mockEnrolled.mockResolvedValue(false);
    await hydrateAppLock();
    await unlockApp();
    mountScreen(<AppLockCard />);
    fireEvent.press(await screen.findByRole("switch"));
    await waitFor(() => expect(appLockState().enabled).toBe(false));
    expect(mockStore.has(KEY)).toBe(false);
  });
});
