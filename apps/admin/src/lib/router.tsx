import { type AnchorHTMLAttributes, type MouseEvent, type Ref, useSyncExternalStore } from "react";

import { withViewTransition } from "./motion";

import { stripBase, withBase } from "./base";

/** A deliberately small history router: enough for flat paths and one `:id` segment. */

const NAVIGATE_EVENT = "admin:navigate";

function subscribe(listener: () => void): () => void {
  window.addEventListener("popstate", listener);
  window.addEventListener(NAVIGATE_EVENT, listener);
  return () => {
    window.removeEventListener("popstate", listener);
    window.removeEventListener(NAVIGATE_EVENT, listener);
  };
}

function snapshot(): string {
  return `${stripBase(window.location.pathname)}${window.location.search}`;
}

export interface LocationState {
  pathname: string;
  search: string;
}

export function useLocation(): LocationState {
  const value = useSyncExternalStore(subscribe, snapshot, () => "/");
  const index = value.indexOf("?");
  return index === -1
    ? { pathname: value, search: "" }
    : { pathname: value.slice(0, index), search: value.slice(index) };
}

/** Destination of a navigation whose view transition has not applied yet. */
let pendingTo: string | null = null;

export function navigate(
  to: string,
  options: { replace?: boolean; transition?: boolean } = {},
): void {
  const current = snapshot();
  // A tab's click handler and its link can both ask for the same page in one tick.
  if (to === current || to === pendingTo) return;
  pendingTo = to;
  const apply = () => {
    pendingTo = null;
    if (options.replace) window.history.replaceState(null, "", withBase(to));
    else window.history.pushState(null, "", withBase(to));
    window.dispatchEvent(new Event(NAVIGATE_EVENT));
  };
  // Link clicks cross-fade the page; redirects such as the sign-in return do not.
  if (options.transition ?? !options.replace) withViewTransition("page", apply);
  else apply();
}

export interface RouteMatch {
  name: string;
  params: Record<string, string>;
}

const routes: { name: string; pattern: RegExp; keys: string[] }[] = [
  { name: "overview", pattern: /^\/$/, keys: [] },
  { name: "tenants", pattern: /^\/tenants$/, keys: [] },
  { name: "tenant", pattern: /^\/tenants\/([^/]+)$/, keys: ["id"] },
  { name: "users", pattern: /^\/users$/, keys: [] },
  { name: "user", pattern: /^\/users\/([^/]+)$/, keys: ["id"] },
  { name: "plans", pattern: /^\/plans$/, keys: [] },
  { name: "subscriptions", pattern: /^\/subscriptions$/, keys: [] },
  { name: "ai", pattern: /^\/ai-providers$/, keys: [] },
  { name: "ai-usage", pattern: /^\/ai-usage$/, keys: [] },
  { name: "audit", pattern: /^\/audit$/, keys: [] },
  { name: "settings", pattern: /^\/settings$/, keys: [] },
];

export function matchRoute(pathname: string): RouteMatch | null {
  const clean = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
  for (const route of routes) {
    const match = route.pattern.exec(clean);
    if (!match) continue;
    const params: Record<string, string> = {};
    route.keys.forEach((key, index) => {
      params[key] = decodeURIComponent(match[index + 1] ?? "");
    });
    return { name: route.name, params };
  }
  return null;
}

type RouterLinkProps = AnchorHTMLAttributes<HTMLAnchorElement> & {
  ref?: Ref<HTMLAnchorElement>;
  /** Astryx passes the destination as both `href` and `to`. */
  to?: string;
};

/**
 * Anchor that navigates in place for same-origin paths. Registered with Astryx's
 * `LinkProvider` so SideNavItem, Link and Button with `href` use it.
 */
export function RouterLink({ href: hrefProp, to, onClick, target, ref, ...rest }: RouterLinkProps) {
  const href = hrefProp ?? to;
  const handleClick = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event);
    if (
      event.defaultPrevented ||
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey ||
      (target && target !== "_self") ||
      !href ||
      !href.startsWith("/")
    ) {
      return;
    }
    event.preventDefault();
    navigate(href);
  };
  const shown = href?.startsWith("/") ? withBase(href) : href;
  return <a ref={ref} href={shown} target={target} onClick={handleClick} {...rest} />;
}
