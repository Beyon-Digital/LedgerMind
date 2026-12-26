// The line protocol between the desktop shell and the agent host.

import type { Host } from "./host.ts";
import { parseKey } from "./sealed.ts";

export type Start = { dataDir: string; agentBrowser: string; sessionKey: Buffer | null } & (
  | { origin: string; launchSecret: string; server?: undefined }
  | { server: string }
);

export function parseStart(line: string): Start {
  const value = JSON.parse(line) as Record<string, string | undefined>;
  const { origin, launchSecret, server, dataDir, agentBrowser } = value;
  const target = server ? { server } : origin && launchSecret ? { origin, launchSecret } : null;
  if (value.type !== "start" || !target || !dataDir || !agentBrowser) {
    throw new Error("The first line must start the agent.");
  }
  return { ...target, dataDir, agentBrowser, sessionKey: parseKey(value.sessionKey) };
}

type Params = Record<string, unknown>;

const str = (params: Params, key: string): string => {
  const value = params[key];
  if (typeof value !== "string" || !value) throw new Error(`${key} is required.`);
  return value;
};
const bool = (params: Params, key: string): boolean => {
  const value = params[key];
  if (typeof value !== "boolean") throw new Error(`${key} must be true or false.`);
  return value;
};

/** Everything the app window can ask for. */
export const METHODS: Record<string, (host: Host, params: Params) => unknown> = {
  state: (host) => host.snapshot(),
  send: (host, p) => host.send(str(p, "text")),
  newTask: (host) => host.newTask(),
  stop: (host) => host.stop(),
  approve: (host, p) => host.approve(str(p, "callId")),
  deny: (host, p) => host.deny(str(p, "callId")),
  addFolder: (host, p) => host.addFolder(str(p, "path")),
  removeFolder: (host, p) => host.removeFolder(str(p, "path")),
  addSite: (host, p) => host.addSite(str(p, "site")),
  removeSite: (host, p) => host.removeSite(str(p, "site")),
  addViewOnly: (host, p) => host.addViewOnly(str(p, "site")),
  removeViewOnly: (host, p) => host.removeViewOnly(str(p, "site")),
  setMcpAccess: (host, p) => host.setMcpAccess(bool(p, "enabled")),
  // The browser can take minutes: the answer arrives with the state.
  signIn: (host) => void host.signIn(),
  signOut: (host) => host.signOut(),
  chooseWorkspace: (host, p) => host.chooseWorkspace(str(p, "id")),
  connectModel: (host, p) =>
    host.connectModel(str(p, "baseUrl"), str(p, "model"), typeof p.key === "string" ? p.key : ""),
  disconnectModel: (host) => host.disconnectModel(),
  setSchedule: (host, p) => host.setSchedule(str(p, "id"), bool(p, "active")),
  deleteSchedule: (host, p) => host.deleteSchedule(str(p, "id")),
  previewImport: (host, p) => host.previewImport(str(p, "path"), str(p, "source"), str(p, "role")),
  commitImport: (host, p) => host.commitImport(str(p, "id")),
  dismissImport: (host) => host.dismissImport(),
};

export async function dispatch(host: Host, line: string): Promise<object | null> {
  let id: unknown = null;
  try {
    const request = JSON.parse(line) as { id?: unknown; method?: unknown; params?: Params };
    id = request.id ?? null;
    const method =
      typeof request.method === "string" && Object.hasOwn(METHODS, request.method)
        ? METHODS[request.method]
        : null;
    if (!method) throw new Error("Unknown request.");
    const result = await method(host, request.params ?? {});
    return { id, ok: true, result: result ?? null };
  } catch (error) {
    return { id, ok: false, error: error instanceof Error ? error.message : String(error) };
  }
}
