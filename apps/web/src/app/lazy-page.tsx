import { lazy, type ComponentType } from "react";

/** One step per page whose fetch failed: it lets the page be fetched again. */
const failures = new Set<() => void>();

/** Forget every failed page fetch, so the next time such a page is shown it is
 * fetched again. Called when a person asks to try again, never on its own: a
 * page that cannot be fetched must not be fetched in a loop. */
export function forgetFailedPages(): void {
  for (const forget of failures) forget();
  failures.clear();
}

/**
 * A page as a component whose code is fetched when it is first shown. Pages are
 * named exports, so `load` picks the one it wants from its module.
 */
export function lazyPage<P extends object>(
  load: () => Promise<ComponentType<P>>,
): (props: P) => React.JSX.Element {
  const fetched = () =>
    lazy(() =>
      load().then(
        (page) => ({ default: page }),
        (error: unknown) => {
          failures.add(() => {
            Page = fetched();
          });
          throw error;
        },
      ),
    );
  let Page = fetched();
  return function LazyPage(props: P) {
    const Current = Page;
    return <Current {...props} />;
  };
}
