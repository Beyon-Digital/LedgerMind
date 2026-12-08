/** Browser public-PKCE sessions. Rotation is serialized across tabs; a lost
 * refresh response is never retried because Py-mono revokes reused families.
 * Local/Tauri API bearers and the separate Cloud AI connection stay separate. */
import { clearWorkspace } from "./active-workspace";
import { isLocalRuntime, runtimeConfig } from "./runtime-config";

const RECORD_KEY = "ledgermind.oauth_session.v1";
const FENCE_KEY = "ledgermind.oauth_session_epoch";
const ACCESS_KEY = "ledgermind.access_token";
const LOCK_NAME = "ledgermind.oauth_session.rotation.v1";
const LOGOUT_KEY = "ledgermind.oauth_logout_callback";
const REQUEST_TIMEOUT = 10_000;

interface Binding {
  issuer: string;
  client: string;
  resource: string;
}
interface Session extends Binding {
  id: string;
  accessToken: string;
  refreshToken?: string;
  idToken?: string;
  expiresAt?: number;
  refreshAt?: number;
}
interface Revocation extends Binding {
  id: string;
  token: string;
  idToken?: string;
  hosted: boolean;
}
interface RecordState {
  version: 1;
  session?: Session;
  rotating?: string;
  pending: Revocation[];
  notice?: string;
}
export interface OAuthTokenResponse {
  access_token: string;
  refresh_token?: string;
  id_token?: string;
  token_type?: string;
  expires_in?: number;
}
export interface SignOutResult {
  epoch: string;
  endSessionUrl?: string;
}

export class SessionError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SessionError";
  }
}

const listeners = new Set<() => void>();
let observing = false;
let forcedOut = false;
let observedId: string | null | undefined;
let legacyToken: string | null = null;
let legacyId: string | null = null;
let refreshFlight: { id: string; promise: Promise<string | null> } | null = null;
let fallbackLock: Promise<unknown> = Promise.resolve();
let volatileNotice: string | null = null;
let expiryTimer: ReturnType<typeof setTimeout> | undefined;
const blockedEpochs = new Set<string>();

function binding(): Binding {
  const config = runtimeConfig();
  return {
    issuer: config.authIssuerUrl.replace(/\/$/, ""),
    client: config.authClientId,
    resource: config.authAudience,
  };
}
function matches(value: Binding): boolean {
  const expected = binding();
  return (
    value.issuer === expected.issuer &&
    value.client === expected.client &&
    value.resource === expected.resource &&
    Boolean(expected.issuer && expected.client && expected.resource)
  );
}
function readRecord(): RecordState {
  const raw = localStorage.getItem(RECORD_KEY);
  if (!raw) return { version: 1, pending: [] };
  try {
    const parsed = JSON.parse(raw) as RecordState;
    if (parsed.version !== 1 || !Array.isArray(parsed.pending)) throw new Error();
    return parsed;
  } catch {
    throw new SessionError("Your saved sign-in is unavailable. Sign in again.");
  }
}
function fence(): string {
  return localStorage.getItem(FENCE_KEY) ?? "";
}
function writeRecord(record: RecordState): void {
  try {
    localStorage.setItem(RECORD_KEY, JSON.stringify(record));
  } catch {
    throw new SessionError(
      "Your browser could not save the secure session. Enable site storage and sign in again.",
    );
  }
}
function active(record: RecordState): Session | undefined {
  const session = record.session;
  return !forcedOut &&
    session &&
    !blockedEpochs.has(session.id) &&
    session.id === fence() &&
    matches(session)
    ? session
    : undefined;
}
function rawLegacy(): string | null {
  try {
    return forcedOut && !isLocalRuntime() ? null : localStorage.getItem(ACCESS_KEY);
  } catch {
    return null;
  }
}
function jwtExpiry(token: string): number | undefined {
  try {
    const encoded = token.split(".")[1];
    if (!encoded) return undefined;
    const payload = JSON.parse(atob(encoded.replaceAll("-", "+").replaceAll("_", "/"))) as {
      exp?: number;
    };
    return typeof payload.exp === "number" && Number.isFinite(payload.exp)
      ? payload.exp * 1000
      : undefined;
  } catch {
    return undefined;
  }
}
function jwtIdentity(token: string): string | undefined {
  try {
    const encoded = token.split(".")[1];
    if (!encoded) return undefined;
    const value = JSON.parse(atob(encoded.replaceAll("-", "+").replaceAll("_", "/"))) as {
      central_user_id?: string;
      auth_user_id?: string;
      sub?: string;
    };
    return value.central_user_id ?? value.auth_user_id ?? value.sub;
  } catch {
    return undefined;
  }
}
function credentials(
  value: OAuthTokenResponse,
  previous?: Session,
): Pick<Session, "accessToken" | "refreshToken" | "idToken" | "expiresAt" | "refreshAt"> {
  if (!value || typeof value !== "object")
    throw new SessionError("The sign-in service returned an incomplete session. Sign in again.");
  if (
    typeof value.access_token !== "string" ||
    !value.access_token ||
    (value.token_type !== undefined &&
      (typeof value.token_type !== "string" || value.token_type.toLowerCase() !== "bearer")) ||
    (value.expires_in !== undefined &&
      (typeof value.expires_in !== "number" ||
        !Number.isFinite(value.expires_in) ||
        value.expires_in <= 0)) ||
    (value.refresh_token !== undefined &&
      (typeof value.refresh_token !== "string" || !value.refresh_token)) ||
    (value.id_token !== undefined && typeof value.id_token !== "string")
  ) {
    throw new SessionError("The sign-in service returned an incomplete session. Sign in again.");
  }
  const now = Date.now();
  const lifetime =
    typeof value.expires_in === "number" &&
    Number.isFinite(value.expires_in) &&
    value.expires_in > 0
      ? now + value.expires_in * 1000
      : undefined;
  const jwtEnd = jwtExpiry(value.access_token);
  const expiresAt =
    lifetime === undefined ? jwtEnd : jwtEnd === undefined ? lifetime : Math.min(lifetime, jwtEnd);
  if (expiresAt !== undefined && expiresAt <= now)
    throw new SessionError("The sign-in service returned an expired session. Sign in again.");
  return {
    accessToken: value.access_token,
    refreshToken: value.refresh_token,
    idToken: value.id_token ?? previous?.idToken,
    expiresAt,
    refreshAt:
      expiresAt === undefined ? undefined : expiresAt - Math.min(30_000, (expiresAt - now) / 10),
  };
}
function addPending(record: RecordState, session: Session, hosted: boolean): void {
  const token = session.refreshToken ?? session.accessToken;
  const existing = record.pending.find(
    (item) => item.token === token && item.client === session.client,
  );
  if (existing) {
    existing.hosted ||= hosted;
    existing.idToken ??= session.idToken;
  } else {
    record.pending.push({
      ...bindingOf(session),
      id: crypto.randomUUID(),
      token,
      idToken: session.idToken,
      hosted,
    });
  }
}
function bindingOf(value: Binding): Binding {
  return { issuer: value.issuer, client: value.client, resource: value.resource };
}
function emit(): void {
  const id = authSessionId();
  if (observedId !== undefined && id !== observedId) clearWorkspace();
  observedId = id;
  armExpiry();
  for (const listener of listeners) listener();
}
function armExpiry(): void {
  clearTimeout(expiryTimer);
  if (!observing || isLocalRuntime() || window.location.pathname === "/auth/callback") return;
  try {
    const record = readRecord();
    const session = active(record);
    const at = session
      ? session.refreshToken
        ? session.refreshAt
        : session.expiresAt
      : !localStorage.getItem(RECORD_KEY)
        ? jwtExpiry(rawLegacy() ?? "")
        : undefined;
    if (at === undefined) return;
    expiryTimer = setTimeout(
      () => {
        void getValidAccessToken().catch(() => emit());
      },
      Math.max(0, Math.min(2_147_483_647, at - Date.now())),
    );
  } catch {
    /* the next request reports unavailable storage */
  }
}
function storageChanged(event: StorageEvent): void {
  if (
    event.key === RECORD_KEY ||
    event.key === FENCE_KEY ||
    event.key === ACCESS_KEY ||
    event.key === null
  ) {
    try {
      const record = readRecord();
      if (
        record.session?.id === fence() &&
        !blockedEpochs.has(record.session.id) &&
        matches(record.session)
      )
        forcedOut = false;
    } catch {
      /* never resurrect a session when its logout fence could not persist */
    }
    volatileNotice = null;
    emit();
  }
}
export function startSessionSync(): () => void {
  if (!observing && typeof window !== "undefined") {
    observing = true;
    observedId = authSessionId();
    window.addEventListener("storage", storageChanged);
    armExpiry();
  }
  return () => {
    if (observing) window.removeEventListener("storage", storageChanged);
    observing = false;
    clearTimeout(expiryTimer);
  };
}
export function subscribeSession(listener: () => void): () => void {
  startSessionSync();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
export function readSessionAccessToken(): string | null {
  if (isLocalRuntime()) return rawLegacy();
  try {
    const record = readRecord();
    if (record.session || localStorage.getItem(RECORD_KEY))
      return active(record)?.accessToken ?? null;
    return rawLegacy();
  } catch {
    return null;
  }
}
/** The signed-in person's id as the API knows them (the same claim the server
 * reads as the caller), or null when there is no session. Used only to tell
 * "you" from someone else in a list; never sent anywhere. */
export function sessionUserId(): string | null {
  const token = readSessionAccessToken();
  return token ? (jwtIdentity(token) ?? null) : null;
}
export function authSessionId(): string | null {
  if (!isLocalRuntime()) {
    try {
      const record = readRecord();
      if (record.session || localStorage.getItem(RECORD_KEY)) return active(record)?.id ?? null;
    } catch {
      return null;
    }
  }
  const token = rawLegacy();
  if (token !== legacyToken) {
    legacyToken = token;
    legacyId = token ? crypto.randomUUID() : null;
  }
  return legacyId;
}
export function sessionNotice(): string | null {
  if (volatileNotice) return volatileNotice;
  try {
    return readRecord().notice ?? null;
  } catch (error) {
    return (error as Error).message;
  }
}
export function pendingRevocations(): boolean {
  try {
    return readRecord().pending.some(matches);
  } catch {
    return false;
  }
}
export function sessionEpoch(): string {
  try {
    return fence();
  } catch {
    return "";
  }
}

async function locked<T>(work: (crossTab: boolean) => Promise<T>): Promise<T> {
  if (typeof navigator !== "undefined" && navigator.locks?.request) {
    return navigator.locks.request(LOCK_NAME, { mode: "exclusive" }, () => work(true));
  }
  const result = fallbackLock.catch(() => undefined).then(() => work(false));
  fallbackLock = result;
  return result;
}
async function requestForm<T>(
  url: string,
  body: URLSearchParams,
  consume: (response: Response) => Promise<T>,
): Promise<T> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), REQUEST_TIMEOUT);
  try {
    const response = await fetch(url, {
      method: "POST",
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body,
      signal: controller.signal,
    });
    return await consume(response);
  } finally {
    clearTimeout(timer);
  }
}
function invalidate(notice: string): string {
  try {
    blockedEpochs.add(fence());
  } catch {
    /* in-memory sign-out still applies */
  }
  forcedOut = true;
  volatileNotice = notice;
  const epoch = crypto.randomUUID();
  try {
    localStorage.setItem(FENCE_KEY, epoch);
  } catch {
    try {
      localStorage.removeItem(RECORD_KEY);
    } catch {
      /* inaccessible storage stays blocked in memory */
    }
  }
  try {
    localStorage.removeItem(ACCESS_KEY);
  } catch {
    /* remain signed out in memory */
  }
  clearWorkspace();
  emit();
  return epoch;
}
function expire(record: RecordState, notice: string): void {
  if (record.session) addPending(record, record.session, false);
  delete record.session;
  delete record.rotating;
  record.notice = notice;
  invalidate(notice);
  writeRecord(record);
  emit();
}

/** Capture this before an authorization exchange; logout/new login invalidates it. */
export async function acceptWebSession(
  tokens: OAuthTokenResponse,
  expectedEpoch: string,
  expectedBinding = binding(),
): Promise<void> {
  await locked(async () => {
    const record = readRecord();
    const next: Session = { ...expectedBinding, ...credentials(tokens), id: crypto.randomUUID() };
    if (fence() !== expectedEpoch || blockedEpochs.has(expectedEpoch) || !matches(next)) {
      addPending(record, next, false);
      writeRecord(record);
      throw new SessionError("This sign-in was superseded. Start again.");
    }
    if (record.session && record.session.id !== next.id) addPending(record, record.session, false);
    record.session = next;
    delete record.rotating;
    delete record.notice;
    writeRecord(record);
    try {
      localStorage.setItem(FENCE_KEY, next.id);
      localStorage.setItem(ACCESS_KEY, next.accessToken);
    } catch {
      invalidate("Your browser could not save the secure session. Sign in again.");
      throw new SessionError(sessionNotice()!);
    }
    forcedOut = false;
    volatileNotice = null;
    clearWorkspace();
    emit();
  });
}

async function rotate(forceToken?: string, expectedId?: string | null): Promise<string | null> {
  return locked(async (crossTab) => {
    const record = readRecord();
    const session = active(record);
    if (!session || (expectedId !== undefined && session.id !== expectedId)) return null;
    if (record.rotating) {
      const notice = "The previous session refresh was interrupted. Sign in again securely.";
      expire(record, notice);
      throw new SessionError(notice);
    }
    if (forceToken && session.accessToken !== forceToken) return session.accessToken;
    if (!forceToken && (session.refreshAt === undefined || session.refreshAt > Date.now()))
      return session.accessToken;
    if (!crossTab || !session.refreshToken) {
      const notice = "Your sign-in has expired. Sign in again securely.";
      expire(record, notice);
      throw new SessionError(notice);
    }
    // A crash after this durable marker must never resend the consumed token.
    record.rotating = session.id;
    try {
      writeRecord(record);
    } catch (error) {
      invalidate((error as Error).message);
      throw error;
    }
    try {
      const result = await requestForm(
        `${session.issuer}/oauth/token`,
        new URLSearchParams({
          grant_type: "refresh_token",
          client_id: session.client,
          refresh_token: session.refreshToken,
          resource: session.resource,
        }),
        async (response) => {
          if (!response.ok)
            throw new SessionError(
              response.status === 400 || response.status === 401 || response.status === 403
                ? "Your sign-in is no longer valid. Sign in again securely."
                : "The session refresh could not be confirmed. Sign in again securely.",
            );
          return (await response.json()) as OAuthTokenResponse;
        },
      );
      const replacement = credentials(result, session);
      if (!replacement.refreshToken || replacement.refreshToken === session.refreshToken)
        throw new SessionError("The session refresh was incomplete. Sign in again securely.");
      const originalIdentity = jwtIdentity(session.accessToken);
      if (
        originalIdentity !== undefined &&
        jwtIdentity(replacement.accessToken) !== originalIdentity
      ) {
        throw new SessionError("The identity of this session changed. Sign in again securely.");
      }
      const latest = readRecord();
      const next = { ...session, ...replacement };
      if (
        fence() !== session.id ||
        latest.session?.id !== session.id ||
        forcedOut ||
        !matches(next)
      ) {
        addPending(latest, next, false);
        if (latest.rotating === session.id) delete latest.rotating;
        writeRecord(latest);
        emit();
        return null;
      }
      latest.session = next;
      delete latest.rotating;
      delete latest.notice;
      writeRecord(latest);
      localStorage.setItem(ACCESS_KEY, next.accessToken);
      emit();
      return next.accessToken;
    } catch (error) {
      const latest = readRecord();
      // Never clear a newer sign-in, nor reuse this token after ambiguous I/O.
      if (latest.session?.id === session.id && fence() === session.id) {
        expire(
          latest,
          error instanceof SessionError
            ? error.message
            : "The session refresh could not be confirmed. Sign in again securely.",
        );
      } else if (latest.rotating === session.id) {
        addPending(latest, session, false);
        delete latest.rotating;
        writeRecord(latest);
      }
      throw error instanceof SessionError
        ? error
        : new SessionError("The session refresh could not be confirmed. Sign in again securely.");
    }
  });
}
export async function getValidAccessToken(): Promise<string | null> {
  if (isLocalRuntime()) return rawLegacy();
  const record = readRecord();
  const session = active(record);
  if (!session) {
    if (localStorage.getItem(RECORD_KEY)) return null;
    const token = rawLegacy();
    if (token && (jwtExpiry(token) ?? Infinity) <= Date.now()) {
      invalidate("Your sign-in has expired. Sign in again.");
      throw new SessionError(sessionNotice()!);
    }
    return token;
  }
  const at = session.refreshToken ? session.refreshAt : session.expiresAt;
  if (!record.rotating && (at === undefined || at > Date.now())) {
    armExpiry();
    return session.accessToken;
  }
  if (refreshFlight?.id === session.id) return refreshFlight.promise;
  const promise = rotate().finally(() => {
    if (refreshFlight?.promise === promise) refreshFlight = null;
  });
  refreshFlight = { id: session.id, promise };
  return promise;
}
export async function recoverAccessTokenAfter401(
  token: string,
  expectedId: string | null,
): Promise<string | null> {
  if (isLocalRuntime()) return null;
  return rotate(token, expectedId);
}
export async function noteAccessRejected(token: string, expectedId: string | null): Promise<void> {
  if (isLocalRuntime()) return;
  await locked(async () => {
    const record = readRecord();
    const session = active(record);
    if (session?.id === expectedId && session.accessToken === token) {
      session.refreshAt = 0;
      writeRecord(record);
    }
  });
}

function hostedLogout(item: Revocation, epoch: string): string | undefined {
  if (!item.hosted || fence() !== epoch || readSessionAccessToken()) return undefined;
  const url = new URL(`${item.issuer}/oauth/end_session`);
  if (item.idToken && (jwtExpiry(item.idToken) ?? 0) > Date.now()) {
    const state = crypto.randomUUID();
    sessionStorage.setItem(LOGOUT_KEY, JSON.stringify({ state, epoch, started: Date.now() }));
    url.searchParams.set("id_token_hint", item.idToken);
    url.searchParams.set("post_logout_redirect_uri", `${window.location.origin}/auth/callback`);
    url.searchParams.set("state", state);
  }
  return url.toString();
}
/** Local invalidation is immediate; revocation is idempotent and can be retried. */
export async function endWebSession(): Promise<SignOutResult> {
  if (isLocalRuntime()) return { epoch: sessionEpoch() };
  let previous: Session | undefined;
  try {
    previous = active(readRecord());
  } catch {
    /* local invalidation still applies */
  }
  if (!previous && !localStorage.getItem(RECORD_KEY)) {
    const token = rawLegacy();
    const provider = binding();
    if (token && matches(provider))
      previous = { ...provider, id: authSessionId() ?? crypto.randomUUID(), accessToken: token };
  }
  const epoch = invalidate("Signing out securely…");
  await locked(async () => {
    const record = readRecord();
    if (previous) addPending(record, previous, true);
    if (record.session?.id === previous?.id) {
      if (record.session) addPending(record, record.session, true);
      delete record.session;
      delete record.rotating;
    }
    if (fence() === epoch) record.notice = "Signing out securely…";
    writeRecord(record);
  });
  return revokePending(epoch);
}

/** The labelled development preview uses its own issuer, never production OTP. */
export function acceptLegacyAccessToken(token: string): void {
  if (pendingRevocations())
    throw new SessionError("Finish secure sign-out before opening another session.");
  localStorage.removeItem(RECORD_KEY);
  localStorage.setItem(FENCE_KEY, crypto.randomUUID());
  localStorage.setItem(ACCESS_KEY, token);
  forcedOut = false;
  volatileNotice = null;
  clearWorkspace();
  emit();
}
export async function revokePending(epoch = sessionEpoch()): Promise<SignOutResult> {
  return locked(async () => {
    const record = readRecord();
    let endSessionUrl: string | undefined;
    for (const item of [...record.pending]) {
      if (!matches(item)) continue; // never send a stored credential to a different configured provider
      try {
        await requestForm(
          `${item.issuer}/oauth/revoke`,
          new URLSearchParams({ client_id: item.client, token: item.token }),
          async (response) => {
            if (!response.ok) throw new Error();
            await response.body?.cancel();
          },
        );
      } catch {
        record.notice =
          "You are signed out of LedgerMind. The sign-in service could not finish secure sign-out. Retry when connected.";
        writeRecord(record);
        volatileNotice = record.notice;
        emit();
        throw new SessionError(record.notice);
      }
      endSessionUrl = hostedLogout(item, epoch) ?? endSessionUrl;
      record.pending = record.pending.filter((value) => value.id !== item.id);
      delete record.notice;
      writeRecord(record);
    }
    if (!record.pending.some(matches)) {
      delete record.notice;
      writeRecord(record);
      volatileNotice = null;
    }
    emit();
    return { epoch, endSessionUrl };
  });
}
export function consumeLogoutCallback(): string | null {
  const raw = sessionStorage.getItem(LOGOUT_KEY);
  if (!raw) return null;
  const query = new URLSearchParams(window.location.search);
  try {
    const saved = JSON.parse(raw) as { state: string; epoch: string; started: number };
    if (
      query.get("state") !== saved.state ||
      query.has("code") ||
      Date.now() - saved.started > 10 * 60_000
    )
      return null;
    sessionStorage.removeItem(LOGOUT_KEY);
    return fence() === saved.epoch && !readSessionAccessToken() ? "/app/sign-in" : "/app/home";
  } catch {
    sessionStorage.removeItem(LOGOUT_KEY);
    return null;
  }
}
