export interface PublicLink {
  token: string;
  /** `/d/{token}/stop`: the page that stops reminders. */
  stop: boolean;
}

/** What `/d/{token}` or `/d/{token}/stop` names; `null` for any other shape. */
export function linkOf(path: string): PublicLink | null {
  const found = /^\/d\/([^/]+)(\/stop)?\/?$/.exec(path);
  if (!found?.[1]) return null;
  try {
    const named = decodeURIComponent(found[1]);
    return { token: named, stop: found[2] !== undefined };
  } catch {
    return null;
  }
}

export const documentHref = (token: string): string => `/d/${encodeURIComponent(token)}`;
export const stopHref = (token: string): string => `${documentHref(token)}/stop`;
