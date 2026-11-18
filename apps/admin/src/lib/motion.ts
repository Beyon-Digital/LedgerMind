import { useSyncExternalStore } from "react";
import { flushSync } from "react-dom";

/**
 * Motion helpers. Durations, easing and distances live in CSS custom properties
 * (src/styles/admin-theme.css and the Astryx theme); this file only decides whether a
 * view transition may run and wraps the update in one.
 */

const REDUCE_QUERY = "(prefers-reduced-motion: reduce)";

/** True for the OS setting or the in-app `reduce-motion` class on <html>. */
export function prefersReducedMotion(): boolean {
  if (typeof document === "undefined") return false;
  if (document.documentElement.classList.contains("reduce-motion")) return true;
  return typeof window.matchMedia === "function" && window.matchMedia(REDUCE_QUERY).matches;
}

function subscribe(listener: () => void): () => void {
  if (typeof window.matchMedia !== "function") return () => undefined;
  const list = window.matchMedia(REDUCE_QUERY);
  list.addEventListener("change", listener);
  return () => list.removeEventListener("change", listener);
}

export function useReducedMotion(): boolean {
  return useSyncExternalStore(subscribe, prefersReducedMotion, () => false);
}

let latest = 0;

type TransitionKind = "page" | "theme";

interface ViewTransitionLike {
  finished: Promise<unknown>;
}

type StartViewTransition = (update: () => void) => ViewTransitionLike;

/**
 * Run a state update inside a View Transition when the browser has them and the reader
 * has not asked for reduced motion. `kind` selects the CSS in admin-theme.css. Without
 * support the update simply runs and CSS keyframes (page entry) or nothing (theme) apply.
 */
export function withViewTransition(kind: TransitionKind, update: () => void): void {
  const start = (document as Document & { startViewTransition?: StartViewTransition })
    .startViewTransition;
  if (typeof start !== "function" || prefersReducedMotion()) {
    update();
    return;
  }
  const root = document.documentElement;
  root.dataset.vt = kind;
  // A newer transition skips this one; only the latest may clear the marker.
  const run = ++latest;
  const clear = () => {
    if (run === latest) delete root.dataset.vt;
  };
  try {
    const transition = start.call(document, () => flushSync(update));
    transition.finished.then(clear, clear);
  } catch {
    clear();
    update();
  }
}
