import { DESKTOP_TAG_PREFIX, GITHUB_REPO } from "../config";

/**
 * The newest published desktop release, read from GitHub when the site is
 * built. Any failure (no network, rate limit, no release yet) returns null and
 * the download page shows its "coming soon" state, so a build never depends on
 * the network. Set SITE_OFFLINE=1 to skip the request altogether.
 */
export type Platform = "macos-arm64" | "macos-intel" | "windows" | "linux";

export interface Download {
  platform: Platform;
  /** Installer kind, as a person would name it: "dmg", "msi", "AppImage". */
  kind: string;
  url: string;
  sizeBytes: number;
}

export interface DesktopRelease {
  version: string;
  publishedAt: string;
  notesUrl: string;
  downloads: Download[];
}

interface GithubAsset {
  name: string;
  browser_download_url: string;
  size: number;
}

interface GithubRelease {
  tag_name: string;
  draft: boolean;
  prerelease: boolean;
  published_at: string | null;
  html_url: string;
  assets: GithubAsset[];
}

const INSTALLERS: { suffix: string; kind: string; platform: "macos" | "windows" | "linux" }[] = [
  { suffix: ".dmg", kind: "dmg", platform: "macos" },
  { suffix: ".msi", kind: "msi", platform: "windows" },
  { suffix: ".exe", kind: "exe", platform: "windows" },
  { suffix: ".deb", kind: "deb", platform: "linux" },
  { suffix: ".rpm", kind: "rpm", platform: "linux" },
  { suffix: ".AppImage", kind: "AppImage", platform: "linux" },
];

export function classifyAsset(asset: GithubAsset): Download | null {
  const installer = INSTALLERS.find((entry) => asset.name.endsWith(entry.suffix));
  if (!installer) return null;
  let platform: Platform;
  if (installer.platform === "macos") {
    platform = /aarch64|arm64/i.test(asset.name) ? "macos-arm64" : "macos-intel";
  } else {
    platform = installer.platform;
  }
  return {
    platform,
    kind: installer.kind,
    url: asset.browser_download_url,
    sizeBytes: asset.size,
  };
}

export function pickDesktopRelease(releases: GithubRelease[]): DesktopRelease | null {
  const published = releases
    .filter(
      (release) =>
        release.tag_name.startsWith(DESKTOP_TAG_PREFIX) &&
        !release.draft &&
        !release.prerelease &&
        release.published_at !== null,
    )
    .sort((a, b) => (b.published_at ?? "").localeCompare(a.published_at ?? ""));
  for (const release of published) {
    const downloads = release.assets
      .map(classifyAsset)
      .filter((download): download is Download => download !== null);
    if (downloads.length > 0 && release.published_at) {
      return {
        version: release.tag_name.slice(DESKTOP_TAG_PREFIX.length),
        publishedAt: release.published_at,
        notesUrl: release.html_url,
        downloads,
      };
    }
  }
  return null;
}

let cached: Promise<DesktopRelease | null> | undefined;

async function fetchDesktopRelease(): Promise<DesktopRelease | null> {
  if (process.env.SITE_OFFLINE === "1") return null;
  try {
    const response = await fetch(
      `https://api.github.com/repos/${GITHUB_REPO}/releases?per_page=50`,
      {
        headers: { Accept: "application/vnd.github+json", "User-Agent": "static-site-build" },
        signal: AbortSignal.timeout(8000),
      },
    );
    if (!response.ok) {
      console.warn(`[releases] GitHub answered ${response.status}; showing "coming soon".`);
      return null;
    }
    return pickDesktopRelease((await response.json()) as GithubRelease[]);
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    console.warn(`[releases] could not reach GitHub (${reason}); showing "coming soon".`);
    return null;
  }
}

/** One request per build, shared by every page that asks. */
export function latestDesktopRelease(): Promise<DesktopRelease | null> {
  cached ??= fetchDesktopRelease();
  return cached;
}
