export function hasWhitespaceOrControl(value: string): boolean {
  return (
    /\s/.test(value) ||
    [...value].some(
      (character) =>
        character.charCodeAt(0) <= 32 || character.charCodeAt(0) === 127,
    )
  );
}

/** Development pairing accepts a local origin only, never credentials or paths. */
export function normalizeLocalServerUrl(value: string): string {
  const invalid = () =>
    new Error(
      "Enter your Mac's local server address, such as http://192.168.1.10:8483.",
    );
  const text = value.trim();
  if (
    !text ||
    text.length > 512 ||
    text.includes("\\") ||
    hasWhitespaceOrControl(text)
  )
    throw invalid();
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    throw invalid();
  }
  if (
    !["http:", "https:"].includes(url.protocol) ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/"
  )
    throw invalid();
  const hostname = url.hostname.toLowerCase().replace(/^\[|\]$/g, "");
  const parts = hostname.split(".").map(Number);
  const ipv4 =
    parts.length === 4 &&
    parts.every(
      (part, index) =>
        /^\d+$/.test(hostname.split(".")[index]!) &&
        Number.isInteger(part) &&
        part >= 0 &&
        part <= 255,
    );
  const localV4 =
    ipv4 &&
    (parts[0] === 10 ||
      parts[0] === 127 ||
      (parts[0] === 192 && parts[1] === 168) ||
      (parts[0] === 172 && parts[1]! >= 16 && parts[1]! <= 31) ||
      (parts[0] === 169 && parts[1] === 254));
  const localV6 =
    hostname.includes(":") &&
    (hostname === "::1" ||
      /^(fc|fd)[0-9a-f]{2}:|^fe[89ab][0-9a-f]:/.test(hostname));
  if (
    !(
      localV4 ||
      localV6 ||
      hostname === "localhost" ||
      hostname.endsWith(".local")
    )
  )
    throw invalid();
  return url.origin;
}

export interface LocalPairingSession {
  token: string;
  tenant_id: string;
  user_id: string;
}

export function isLocalPairingSession(
  value: unknown,
): value is LocalPairingSession {
  if (!value || typeof value !== "object") return false;
  const session = value as Partial<LocalPairingSession>;
  const uuid =
    /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  return (
    typeof session.token === "string" &&
    session.token.length > 0 &&
    session.token.length <= 16_384 &&
    !hasWhitespaceOrControl(session.token) &&
    typeof session.tenant_id === "string" &&
    uuid.test(session.tenant_id) &&
    typeof session.user_id === "string" &&
    uuid.test(session.user_id)
  );
}
