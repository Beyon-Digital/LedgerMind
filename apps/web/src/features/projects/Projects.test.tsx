import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { BackStepContext } from "../../app/back-step";
import { ProjectsPage } from "./ProjectsPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const page = (items: unknown[], next_cursor: string | null = null) =>
  json({ ok: true, data: { items, next_cursor } });

const ALPHA = {
  project_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
  code: "PRJ-001",
  name: "Harbour fit-out",
  customer_name: "Harbour Cafe",
  currency: "USD",
  lifecycle: "ON_HOLD",
  start_date: "2026-03-01",
  end_date: null,
};
const BETA = {
  ...ALPHA,
  project_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
  code: "PRJ-002",
  name: "Roof repairs",
  customer_name: null,
  lifecycle: "ACTIVE",
  start_date: "2026-04-10",
  end_date: "2026-09-30",
};

let client: QueryClient;
let requests: URL[];
let handler: (url: URL) => Response;

beforeEach(() => {
  requests = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "projects-tenant",
    fetchImpl: vi.fn(async (input) => {
      const url = new URL(String(input));
      requests.push(url);
      return handler(url);
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

/** The step the header's Back would leave, as the shell would hold it. */
let backStep: (() => void) | null = null;
const registerStep = (step: () => void) => {
  backStep = step;
  return () => {
    backStep = null;
  };
};

const view = () =>
  render(
    <QueryClientProvider client={client}>
      <BackStepContext.Provider value={registerStep}>
        <ProjectsPage />
      </BackStepContext.Provider>
    </QueryClientProvider>,
  );

const list = (url: URL) => {
  const lifecycle = url.searchParams.get("lifecycle");
  const q = url.searchParams.get("q")?.toLowerCase();
  const items = [ALPHA, BETA]
    .filter((p) => !lifecycle || p.lifecycle === lifecycle)
    .filter((p) => !q || `${p.code} ${p.name}`.toLowerCase().includes(q));
  return page(items);
};

it("lists projects with code, name, customer, status in words and dates, with no lookup copy", async () => {
  handler = list;
  view();
  const name = await screen.findByRole("button", { name: "Harbour fit-out" });
  const row = name.closest("tr")!;
  expect(within(row).getByText("PRJ-001")).toBeInTheDocument();
  expect(within(row).getByText("Harbour Cafe")).toBeInTheDocument();
  expect(within(row).getByText("On hold")).toBeInTheDocument();
  expect(within(row).getByText("Mar 1, 2026")).toBeInTheDocument();
  expect(screen.queryByText(/no list read/i)).toBeNull();
  expect(screen.queryByPlaceholderText(/uuid/i)).toBeNull();
});

it("filters by status and by search", async () => {
  handler = list;
  view();
  await screen.findByRole("button", { name: "Harbour fit-out" });

  await userEvent.click(screen.getByRole("combobox", { name: "Status" }));
  await userEvent.click(await screen.findByRole("option", { name: "Active" }));
  expect(await screen.findByRole("button", { name: "Roof repairs" })).toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole("button", { name: "Harbour fit-out" })).toBeNull());
  expect(requests.at(-1)!.searchParams.get("lifecycle")).toBe("ACTIVE");

  await userEvent.type(screen.getByRole("searchbox", { name: /search projects/i }), "zzz");
  expect(await screen.findByText(/No projects match/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Clear filters" }));
  expect(await screen.findByRole("button", { name: "Harbour fit-out" })).toBeInTheDocument();
});

it("opens the detail from the row and goes back to the list", async () => {
  handler = (url) =>
    url.pathname.endsWith("/projects/get_project")
      ? json({
          ok: true,
          data: {
            ...ALPHA,
            privacy: "RESTRICTED",
            created_at: "2026-02-01T12:00:00Z",
            cost_center_id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            customer_party_id: "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
          },
        })
      : list(url);
  view();
  await userEvent.click(await screen.findByRole("button", { name: "Harbour fit-out" }));

  expect(await screen.findByText("PRJ-001 — Harbour fit-out")).toBeInTheDocument();
  expect(screen.getByText("Harbour Cafe")).toBeInTheDocument();
  expect(screen.getByText("Restricted")).toBeInTheDocument();
  expect(
    requests
      .find((r) => r.pathname.endsWith("/projects/get_project"))!
      .searchParams.get("project_id"),
  ).toBe(ALPHA.project_id);
  expect(document.body.textContent).not.toMatch(/aaaaaaaa|cccccccc|dddddddd/);

  // The header's Back returns to the list.
  act(() => backStep!());
  expect(await screen.findByRole("button", { name: "Roof repairs" })).toBeInTheDocument();
});

it("shows an inline error when the detail cannot load", async () => {
  handler = (url) =>
    url.pathname.endsWith("/projects/get_project")
      ? json({ error: { message: "Project not found." } }, 404)
      : list(url);
  view();
  await userEvent.click(await screen.findByRole("button", { name: "Harbour fit-out" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t load this project.");
  expect(within(alert).getByRole("button", { name: "Try again" })).toBeInTheDocument();
});

it("shows an empty state and an inline error with retry for the list", async () => {
  let mode: "empty" | "fail" | "ok" = "empty";
  handler = (url) =>
    mode === "empty"
      ? page([])
      : mode === "fail"
        ? json({ error: { message: "Projects are unavailable." } }, 500)
        : list(url);
  view();
  expect(await screen.findByText(/No projects yet/)).toBeInTheDocument();
  cleanup();
  client.clear();

  mode = "fail";
  view();
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t load projects.");
  mode = "ok";
  await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("button", { name: "Harbour fit-out" })).toBeInTheDocument();
});

it("pages with Show more", async () => {
  handler = (url) => (url.searchParams.get("cursor") ? page([BETA]) : page([ALPHA], "next-1"));
  view();
  await screen.findByRole("button", { name: "Harbour fit-out" });
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByRole("button", { name: "Roof repairs" })).toBeInTheDocument();
  expect(requests.at(-1)!.searchParams.get("cursor")).toBe("next-1");
});
