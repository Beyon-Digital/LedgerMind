//! "+ New" reaches a list's own form through the address (`?new=1`, or
//! `?new=journal`). The screen opens the form and the mark leaves the address,
//! so a reload or Back does not open it again.

import { useEffect, useRef } from "react";

import { currentPath, replace, useSearch } from "./router";

export function useNewParam(open: (value: string) => void): void {
  const search = useSearch();
  const handler = useRef(open);
  handler.current = open;
  useEffect(() => {
    const query = new URLSearchParams(search);
    const value = query.get("new");
    if (value === null) return;
    query.delete("new");
    const rest = query.toString();
    replace(`${currentPath()}${rest ? `?${rest}` : ""}`);
    handler.current(value);
  }, [search]);
}
