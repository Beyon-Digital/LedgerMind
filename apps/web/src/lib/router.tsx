import { useEffect, useState, useSyncExternalStore, type AnchorHTMLAttributes } from "react";

export function currentPath(): string {
  return window.location.pathname || "/";
}

/** How many screens deep in this app the current history entry is. It travels
 * with the entry, so the browser's own Back and Forward keep it true. An entry
 * the app did not push (a first load, a return from sign-in) is depth 0. */
export function historyDepth(): number {
  const state = window.history.state as { lmDepth?: unknown } | null;
  return typeof state?.lmDepth === "number" ? state.lmDepth : 0;
}

export function navigate(path: string): void {
  if (path === `${currentPath()}${window.location.search}${window.location.hash}`) return;
  window.history.pushState({ lmDepth: historyDepth() + 1 }, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
}

/** Replace a completed decision route without trapping Back in a redirect loop. */
export function replace(path: string): void {
  window.history.replaceState({ lmDepth: historyDepth() }, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
}

/** Go back one screen. With nothing of this app behind it (a shared link, a
 * reload in a new tab), go to the screen's parent instead, so Back never leaves
 * the app or does nothing. */
export function goBack(parent: string): void {
  if (historyDepth() > 0) window.history.back();
  else replace(parent);
}

function subscribeLocation(onChange: () => void): () => void {
  window.addEventListener("popstate", onChange);
  return () => window.removeEventListener("popstate", onChange);
}

/** Search changes must update a conversation even when its pathname stays the same. */
export function useSearch(): string {
  return useSyncExternalStore(
    subscribeLocation,
    () => window.location.search,
    () => "",
  );
}

export function usePathname(): string {
  const [path, setPath] = useState(currentPath);
  useEffect(() => {
    const update = () => setPath(currentPath());
    window.addEventListener("popstate", update);
    // A child may pushState + dispatch popstate in its own (earlier)
    // passive effect — e.g. a legacy-redirect landing — before this
    // listener attaches. Re-read the path now so nothing is missed.
    update();
    return () => window.removeEventListener("popstate", update);
  }, []);
  return path;
}

export function Link({
  href,
  children,
  className,
  onClick,
  ...props
}: AnchorHTMLAttributes<HTMLAnchorElement> & { href: string }): React.JSX.Element {
  return (
    <a
      href={href}
      className={className}
      {...props}
      onClick={(event) => {
        onClick?.(event);
        if (
          !event.defaultPrevented &&
          event.button === 0 &&
          !event.metaKey &&
          !event.ctrlKey &&
          !event.shiftKey &&
          !event.altKey &&
          (!props.target || props.target === "_self") &&
          !props.download &&
          href.startsWith("/") &&
          !href.startsWith("//")
        ) {
          event.preventDefault();
          navigate(href);
        }
      }}
    >
      {children}
    </a>
  );
}
