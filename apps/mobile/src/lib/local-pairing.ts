import AsyncStorage from "@react-native-async-storage/async-storage";
import { fetch as expoFetch } from "expo/fetch";

import { acceptLocalPairingSession, authSessionVersion } from "./auth";
import {
  hasWhitespaceOrControl,
  isLocalPairingSession,
  normalizeLocalServerUrl,
} from "./local-server";
import {
  registerRequestController,
  releaseRequestController,
} from "./workspace";

const SERVER_PREFERENCE = "ledgermind.local_server_url";
let pairing = false;

/** A display preference only. Restoring a token never trusts this value. */
export async function rememberedLocalServer(): Promise<string | null> {
  if (!__DEV__) return null;
  try {
    const value = await AsyncStorage.getItem(SERVER_PREFERENCE);
    return value ? normalizeLocalServerUrl(value) : null;
  } catch {
    return null;
  }
}

/** Redeem once, without any existing bearer or automatic request replay. */
export async function pairLocalServer(
  server: string,
  code: string,
): Promise<void> {
  if (!__DEV__)
    throw new Error("Local pairing is available in development builds only.");
  const endpoint = normalizeLocalServerUrl(server);
  const value = code.trim();
  if (!value || value.length > 256 || hasWhitespaceOrControl(value))
    throw new Error("Enter the pairing code shown on your Mac.");
  if (pairing) throw new Error("A pairing attempt is already in progress.");
  pairing = true;
  const version = authSessionVersion();
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 15_000);
  registerRequestController(controller);
  try {
    let response: Response;
    try {
      response = await expoFetch(`${endpoint}/api/v1/local/pair`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ code: value }),
        credentials: "omit",
        redirect: "error",
        signal: controller.signal,
      });
    } catch {
      throw new Error(
        "Could not connect to that Mac. Check the address and Wi-Fi, then generate a new pairing code.",
      );
    }
    if (response.status === 401 || response.status === 403)
      throw new Error(
        "That pairing code is invalid or expired. Generate a new code on your Mac.",
      );
    if (!response.ok)
      throw new Error(
        "Pairing did not finish. Generate a new code on your Mac and try again.",
      );
    let result: unknown;
    try {
      const text = await response.text();
      if (text.length > 32_768) throw new Error();
      result = JSON.parse(text);
    } catch {
      throw new Error(
        "The Mac returned an invalid pairing session. Generate a new code and try again.",
      );
    }
    if (!isLocalPairingSession(result))
      throw new Error(
        "The Mac returned an invalid pairing session. Generate a new code and try again.",
      );
    const session = {
      token: result.token,
      tenant_id: result.tenant_id,
      user_id: result.user_id,
    };
    const ensureCurrent = () => {
      if (controller.signal.aborted || version !== authSessionVersion())
        throw new Error("Sign-in changed. Generate a new pairing code.");
    };
    ensureCurrent();
    // Release before committing: committing clears/aborts the old workspace.
    releaseRequestController(controller);
    let previous: string | null;
    try {
      previous = await AsyncStorage.getItem(SERVER_PREFERENCE);
      ensureCurrent();
      await AsyncStorage.setItem(SERVER_PREFERENCE, endpoint);
    } catch {
      throw new Error(
        "Could not save connection preferences. Generate a new pairing code and try again.",
      );
    }
    try {
      ensureCurrent();
      await acceptLocalPairingSession(endpoint, session, version);
    } catch {
      // The preference never becomes an active endpoint until SecureStore
      // succeeds. Restore the old display preference if persistence fails.
      try {
        if (previous === null) await AsyncStorage.removeItem(SERVER_PREFERENCE);
        else await AsyncStorage.setItem(SERVER_PREFERENCE, previous);
      } catch {
        // A remembered address cannot select an active endpoint or a token.
        // Still try removing it when restoring the previous preference fails.
        await AsyncStorage.removeItem(SERVER_PREFERENCE).catch(() => undefined);
      }
      throw new Error(
        "Could not save this connection securely. Generate a new pairing code and try again.",
      );
    }
  } finally {
    clearTimeout(timer);
    releaseRequestController(controller);
    pairing = false;
  }
}
