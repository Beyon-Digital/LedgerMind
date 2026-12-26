import { Component, type ReactNode } from "react";
import { Button, InlineError } from "@finops/ui/primitives";

import { Link, usePathname, useSearch } from "../lib/router";
import { forgetFailedPages } from "./lazy-page";
import { HOME } from "./nav";

interface BoundaryProps {
  /** The screen the children belong to. A new one clears the error. */
  screen: string;
  fallback: (retry: () => void) => ReactNode;
  children: ReactNode;
}

interface BoundaryState {
  failed: boolean;
  screen: string;
}

/** Catches a render failure below it and shows `fallback` in its place. React
 * reports each caught error to the console once on its own, so nothing is
 * logged here: a second line would only repeat it. */
class Boundary extends Component<BoundaryProps, BoundaryState> {
  state: BoundaryState = { failed: false, screen: this.props.screen };

  static getDerivedStateFromError(): Partial<BoundaryState> {
    return { failed: true };
  }

  static getDerivedStateFromProps(
    props: BoundaryProps,
    state: BoundaryState,
  ): BoundaryState | null {
    return props.screen === state.screen ? null : { failed: false, screen: props.screen };
  }

  retry = (): void => {
    // The failure may have been a page whose code did not arrive.
    forgetFailedPages();
    this.setState({ failed: false });
  };

  render(): ReactNode {
    return this.state.failed ? this.props.fallback(this.retry) : this.props.children;
  }
}

function Failure({
  retry,
  home,
  className,
}: {
  retry: () => void;
  home: ReactNode;
  className: string;
}): React.JSX.Element {
  return (
    <InlineError
      className={className}
      message="This page couldn’t be shown."
      action={
        <>
          <Button size="compact" onClick={retry}>
            Try again
          </Button>
          {home}
        </>
      }
    />
  );
}

/** Around the open page, inside the shell: a page that fails to render leaves
 * the menu, the header and Back working. */
export function PageBoundary({ children }: { children: ReactNode }): React.JSX.Element {
  const path = usePathname();
  const search = useSearch();
  return (
    <Boundary
      screen={`${path}${search}`}
      fallback={(retry) => (
        <Failure
          retry={retry}
          className="py-6"
          home={
            path === HOME.href ? null : (
              <Button asChild variant="ghost" size="compact">
                <Link href={HOME.href}>Home</Link>
              </Button>
            )
          }
        />
      )}
    >
      {children}
    </Boundary>
  );
}

/** Around the whole app, for a failure no page boundary is there to catch. Its
 * Home link is a plain one: it loads the app again and relies on nothing that
 * may have failed. */
export function AppBoundary({ children }: { children: ReactNode }): React.JSX.Element {
  const path = usePathname();
  return (
    <Boundary
      screen={path}
      fallback={(retry) => (
        <main className="p-8">
          <Failure
            retry={retry}
            className=""
            home={
              <Button asChild variant="ghost" size="compact">
                <a href={HOME.href}>Home</a>
              </Button>
            }
          />
        </main>
      )}
    >
      {children}
    </Boundary>
  );
}
