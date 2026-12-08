// Which files the agent may touch (ADR-0016 §5): only inside folders the person
// picked, after symlinks are resolved, and never a protected path.

import { realpath, stat } from "node:fs/promises";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";

export interface PathRules {
  home: string;
  /** The app's own data directory: secrets, database and device token. */
  dataDir: string;
  platform: NodeJS.Platform;
}

export type PathCheck = { ok: true; path: string } | { ok: false; reason: string };

/** Directory names that hold keys or credentials wherever they sit. */
const SECRET_DIRS = [".ssh", ".gnupg", ".aws", ".azure", ".kube", ".docker", ".password-store"];

/** Folders under the home directory that hold credentials or browser sessions. */
const HOME_PROTECTED = [
  ".config/gcloud",
  ".config/gh",
  ".config/google-chrome",
  ".config/chromium",
  ".mozilla",
  "Library/Keychains",
  "Library/Cookies",
  "Library/Application Support/Google/Chrome",
  "Library/Application Support/Firefox",
  "Library/Application Support/BraveSoftware",
  "Library/Application Support/Microsoft Edge",
  "Library/Application Support/Arc",
  "Library/Safari",
  ".cargo/credentials",
  ".cargo/credentials.toml",
  ".gem",
  ".m2/settings.xml",
  ".gradle/gradle.properties",
  ".terraform.d",
  ".config/op",
  ".config/rclone",
  ".config/BraveSoftware",
  ".config/microsoft-edge",
  "Library/Application Support/Chromium",
  "Library/Application Support/Vivaldi",
  "Library/Application Support/Slack",
  "Library/Messages",
  "Library/Mail",
  "AppData/Roaming/Mozilla",
  "AppData/Local/Google/Chrome",
  "AppData/Local/Microsoft/Edge",
];

const SECRET_FILE =
  /^(\.pgpass|\.my\.cnf|\.boto|\.htpasswd|credentials(\.(json|toml))?|.*\.tfstate(\.backup)?|\.env(\..*)?|\.netrc|\.npmrc|\.pypirc|\.git-credentials|id_(rsa|dsa|ecdsa|ed25519)(\.pub)?|.*\.(pem|key|p12|pfx|keychain|keychain-db|kdbx))$/i;

/** macOS and Windows file systems ignore case by default; compare that way. */
function fold(path: string, platform: NodeJS.Platform): string {
  return platform === "linux" ? path : path.toLowerCase();
}

export function isWithin(child: string, parent: string, platform: NodeJS.Platform): boolean {
  const rel = relative(fold(parent, platform), fold(child, platform));
  return rel === "" || (rel !== ".." && !rel.startsWith(`..${sep}`) && !isAbsolute(rel));
}

export function protectedReason(path: string, rules: PathRules): string | null {
  const { platform, home, dataDir } = rules;
  if (isWithin(path, dataDir, platform))
    return "LedgerMind's own data is never readable by the agent.";
  const parts = fold(path, platform).split(sep);
  if (parts.some((part) => SECRET_DIRS.includes(part)))
    return "That folder holds keys or credentials.";
  if (HOME_PROTECTED.some((entry) => isWithin(path, join(home, entry), platform))) {
    return "That folder holds credentials or browser sessions.";
  }
  if (SECRET_FILE.test(basename(path))) return "That file usually holds a key or password.";
  return null;
}

export function expandHome(path: string, home: string): string {
  if (path === "~") return home;
  return path.startsWith("~/") || path.startsWith("~\\") ? join(home, path.slice(2)) : path;
}

/** Resolve symlinks in the part of `path` that exists; a new file keeps its
 * not-yet-existing tail under the real parent. */
export async function resolveReal(path: string): Promise<string> {
  const tail: string[] = [];
  let current = resolve(path);
  for (;;) {
    try {
      return join(await realpath(current), ...tail);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
      const parent = dirname(current);
      if (parent === current) return resolve(path);
      tail.unshift(basename(current));
      current = parent;
    }
  }
}

/** Whether `requested` is inside one of `folders` and not protected. */
export async function checkPath(
  requested: string,
  folders: readonly string[],
  rules: PathRules,
): Promise<PathCheck> {
  if (typeof requested !== "string" || requested.includes("\0"))
    return { ok: false, reason: "That is not a path." };
  const expanded = expandHome(requested, rules.home);
  if (!isAbsolute(expanded)) return { ok: false, reason: "Use a full path." };
  let real: string;
  try {
    real = await resolveReal(expanded);
  } catch {
    return { ok: false, reason: "That path cannot be opened." };
  }
  const blocked = protectedReason(real, rules) ?? protectedReason(resolve(expanded), rules);
  if (blocked) return { ok: false, reason: blocked };
  for (const folder of folders) {
    const realFolder = await resolveReal(folder).catch(() => null);
    if (realFolder && isWithin(real, realFolder, rules.platform)) return { ok: true, path: real };
  }
  return { ok: false, reason: "That is outside the folders you picked." };
}

/** Whether the person may add `folder` at all. */
export async function checkFolder(folder: string, rules: PathRules): Promise<PathCheck> {
  if (!isAbsolute(folder)) return { ok: false, reason: "Pick a folder." };
  let real: string;
  try {
    real = await realpath(folder);
    if (!(await stat(real)).isDirectory())
      return { ok: false, reason: "Pick a folder, not a file." };
  } catch {
    return { ok: false, reason: "That folder cannot be opened." };
  }
  const home = await resolveReal(rules.home);
  if (dirname(real) === real)
    return { ok: false, reason: "The whole disk cannot be shared. Pick one folder." };
  if (isWithin(home, real, rules.platform)) {
    return {
      ok: false,
      reason: "Your whole home folder cannot be shared. Pick one folder inside it.",
    };
  }
  // Application settings folders hold other programs' secrets.
  const settings = ["Library", "AppData"].some(
    (name) => fold(real, rules.platform) === fold(join(home, name), rules.platform),
  );
  const hiddenInHome = dirname(real) === home && basename(real).startsWith(".");
  if (settings || hiddenInHome) {
    return {
      ok: false,
      reason: "That folder holds settings and secrets of your apps. Pick another.",
    };
  }
  const dataDir = await resolveReal(rules.dataDir);
  if (isWithin(dataDir, real, rules.platform))
    return { ok: false, reason: "That folder contains LedgerMind's own data." };
  const blocked = protectedReason(real, rules);
  return blocked ? { ok: false, reason: blocked } : { ok: true, path: real };
}
