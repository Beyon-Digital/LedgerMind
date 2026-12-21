/** Where the console is served from (`""` at the root, `"/platform"` under a sub-path). */
export const BASE_PATH = import.meta.env.BASE_URL.replace(/\/+$/, "");

/** An app path as the browser sees it. */
export function withBase(path: string, base: string = BASE_PATH): string {
  return `${base}${path}`;
}

/** A browser path as the app's routes know it. */
export function stripBase(pathname: string, base: string = BASE_PATH): string {
  if (!base) return pathname;
  if (pathname === base) return "/";
  return pathname.startsWith(`${base}/`) ? pathname.slice(base.length) : pathname;
}
