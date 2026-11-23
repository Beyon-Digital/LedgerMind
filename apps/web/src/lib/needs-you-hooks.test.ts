import { QueryClient, type InfiniteData } from "@tanstack/react-query";
import type { NeedsYouPage } from "@finops/api-client";
import { afterEach, describe, expect, it } from "vitest";

import { needItem } from "../features/home/surfaceWorld";
import { dropNeed } from "./needs-you-hooks";
import { workspaceKeys } from "./query";

const T = "tenant-a";
const clients: QueryClient[] = [];
afterEach(() => clients.splice(0).forEach((c) => c.clear()));

function seeded() {
  const client = new QueryClient();
  clients.push(client);
  const a = needItem({ key: "approval:a", id: "a" });
  const b = needItem({ key: "approval:b", id: "b" });
  const c = needItem({ key: "approval:c", id: "c" });
  client.setQueryData<NeedsYouPage>(workspaceKeys.needsYouHome(T), {
    items: [a, b],
    next_cursor: null,
    count: 3,
  });
  client.setQueryData<InfiniteData<NeedsYouPage, string | undefined>>(
    workspaceKeys.needsYouPages(T),
    {
      pages: [
        { items: [a, b], next_cursor: "2", count: 3 },
        { items: [c], next_cursor: null, count: 3 },
      ],
      pageParams: [undefined, "2"],
    },
  );
  return client;
}

describe("dropNeed", () => {
  it("takes a decided row out of Home and out of every Tasks page, and counts one less", () => {
    const client = seeded();
    dropNeed(client, T, "approval:a");
    const home = client.getQueryData<NeedsYouPage>(workspaceKeys.needsYouHome(T));
    expect(home?.items.map((i) => i.key)).toEqual(["approval:b"]);
    expect(home?.count).toBe(2);
    const pages = client.getQueryData<InfiniteData<NeedsYouPage, string | undefined>>(
      workspaceKeys.needsYouPages(T),
    );
    expect(pages?.pages.map((p) => p.items.map((i) => i.key))).toEqual([
      ["approval:b"],
      ["approval:c"],
    ]);
    // Every page carries the whole list's count, and the last one is read.
    expect(pages?.pages.map((p) => p.count)).toEqual([2, 2]);
  });

  it("marks Coming up stale, since a decided approval no longer lapses", async () => {
    const client = seeded();
    client.setQueryData(workspaceKeys.comingUp(T), { items: [] });
    dropNeed(client, T, "approval:a");
    expect(client.getQueryState(workspaceKeys.comingUp(T))?.isInvalidated).toBe(true);
    client.setQueryData(workspaceKeys.comingUp("tenant-b"), { items: [] });
    expect(client.getQueryState(workspaceKeys.comingUp("tenant-b"))?.isInvalidated).toBe(false);
  });

  it("leaves the counts alone for a row that is not listed", () => {
    const client = seeded();
    dropNeed(client, T, "approval:zzz");
    expect(client.getQueryData<NeedsYouPage>(workspaceKeys.needsYouHome(T))?.count).toBe(3);
    const pages = client.getQueryData<InfiniteData<NeedsYouPage, string | undefined>>(
      workspaceKeys.needsYouPages(T),
    );
    expect(pages?.pages.map((p) => p.count)).toEqual([3, 3]);
  });

  it("does not touch another workspace's cache", () => {
    const client = seeded();
    client.setQueryData<NeedsYouPage>(workspaceKeys.needsYouHome("tenant-b"), {
      items: [needItem({ key: "approval:a", id: "a" })],
      next_cursor: null,
      count: 1,
    });
    dropNeed(client, T, "approval:a");
    expect(
      client.getQueryData<NeedsYouPage>(workspaceKeys.needsYouHome("tenant-b"))?.items,
    ).toHaveLength(1);
  });
});
