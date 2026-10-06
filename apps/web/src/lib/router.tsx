import { useEffect, useState } from "react";

export function currentPath(): string {
  return window.location.pathname || "/";
}

export function navigate(path: string): void {
  if (path === currentPath()) return;
  window.history.pushState({}, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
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
}: {
  href: string;
  children: React.ReactNode;
  className?: string;
  onClick?: () => void;
}): React.JSX.Element {
  return (
    <a
      href={href}
      className={className}
      onClick={(event) => {
        if (href.startsWith("/")) {
          event.preventDefault();
          navigate(href);
        }
        onClick?.();
      }}
    >
      {children}
    </a>
  );
}
