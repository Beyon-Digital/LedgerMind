import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { type FakeBackend, createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

import { USAGE_ROW_LIMIT, defaultRange, usageTotals } from "./AiUsagePage";

const usageCalls = (backend: FakeBackend) => backend.calls.filter((c) => c.path === "/ai-usage");

/** Serve fixed usage data; everything else comes from the fake backend. */
function serveUsage(
  backend: FakeBackend,
  body: unknown | ((query: Record<string, string>) => unknown),
) {
  const original = backend.handle;
  backend.handle = (method, target, payload, bearer) => {
    const served = original(method, target, payload, bearer);
    if (method !== "GET" || !target.includes("/ai-usage")) return served;
    const query = Object.fromEntries(new URL(target, "http://fake.local").searchParams.entries());
    return { status: 200, body: typeof body === "function" ? body(query) : body };
  };
}

const FIXED = {
  items: [
    {
      day: "2026-12-01",
      model_id: "gpt-4o",
      runs: 12,
      prompt_tokens: 12000,
      completion_tokens: 4800,
      credits: "0.100000",
    },
    {
      day: "2026-12-01",
      model_id: "gpt-4o-mini",
      runs: 1500,
      prompt_tokens: 1500000,
      completion_tokens: 600000,
      credits: "0.200000",
    },
    {
      day: "2026-12-02",
      model_id: "gpt-4o",
      runs: 3,
      prompt_tokens: 3000,
      completion_tokens: 1200,
      credits: "1234567.500000",
    },
  ],
};

/** The figures behind the charts, opened from the page. */
async function table() {
  const open = screen.queryByRole("table", { name: "AI usage" });
  if (open) return open;
  await userEvent.click(await screen.findByRole("button", { name: "Show table" }));
  return screen.findByRole("table", { name: "AI usage" });
}

const customRange = async () =>
  userEvent.click(await screen.findByRole("radio", { name: "Custom" }));

describe("AI usage page", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    // jsdom has neither; the export test defines them and they must not leak.
    Reflect.deleteProperty(URL, "createObjectURL");
    Reflect.deleteProperty(URL, "revokeObjectURL");
  });

  it("is reachable from the sidebar next to AI providers", async () => {
    renderApp();
    const nav = await screen.findByRole("navigation", { name: "Admin sections" });
    const links = within(nav)
      .getAllByRole("link")
      .map((link) => link.textContent);
    expect(links.indexOf("AI usage")).toBe(links.indexOf("AI providers") + 1);
    await userEvent.click(within(nav).getByRole("link", { name: "AI usage" }));
    expect(await screen.findByRole("heading", { name: "AI usage", level: 1 })).toBeInTheDocument();
    expect(document.title).toBe("AI usage | LedgerMind admin");
  });

  it("asks for the last 30 days, UTC, with every model, and a page of 200 rows", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-usage" });
    await table();
    const { from, to } = defaultRange();
    expect(usageCalls(backend)[0]?.query).toEqual({ from, to, limit: String(USAGE_ROW_LIMIT) });
    expect(from < to).toBe(true);
    expect((Date.parse(to) - Date.parse(from)) / 86_400_000).toBe(29);
  });

  it("lists days and models with runs, tokens and credits, and a totals row", async () => {
    const backend = createFakeBackend();
    serveUsage(backend, FIXED);
    renderApp({ backend, path: "/ai-usage" });
    const grid = await table();
    for (const header of [
      "Day",
      "Model",
      "Runs",
      "Prompt tokens",
      "Completion tokens",
      "Credits",
    ]) {
      expect(within(grid).getByRole("columnheader", { name: header })).toBeInTheDocument();
    }
    const rows = within(grid).getAllByRole("row");
    // Header, three usage rows and the total.
    expect(rows).toHaveLength(5);
    const first = within(rows[1] as HTMLElement);
    expect(first.getByText("2026-12-01")).toBeInTheDocument();
    expect(first.getByText("gpt-4o")).toBeInTheDocument();
    expect(first.getByText("12")).toBeInTheDocument();
    expect(first.getByText("12,000")).toBeInTheDocument();
    expect(first.getByText("0.10")).toBeInTheDocument();
    expect(within(rows[2] as HTMLElement).getByText("1,500")).toBeInTheDocument();
    expect(within(rows[3] as HTMLElement).getByText("1,234,567.50")).toBeInTheDocument();

    // Summed exactly from the rows when the server sent no totals: 0.1 + 0.2 + 1234567.5.
    const total = within(rows[4] as HTMLElement);
    expect(total.getByText("Total")).toBeInTheDocument();
    expect(total.getByText("1,515")).toBeInTheDocument();
    expect(total.getByText("1,515,000")).toBeInTheDocument();
    expect(total.getByText("606,000")).toBeInTheDocument();
    expect(total.getByText("1,234,567.80")).toBeInTheDocument();
  });

  it("uses the totals the server sends", async () => {
    const backend = createFakeBackend();
    serveUsage(backend, {
      ...FIXED,
      totals: {
        runs: 9999,
        prompt_tokens: 1,
        completion_tokens: 2,
        credits: "9007199254740993.100000",
      },
    });
    renderApp({ backend, path: "/ai-usage" });
    const total = within((await within(await table()).findAllByRole("row")).at(-1) as HTMLElement);
    expect(total.getByText("9,999")).toBeInTheDocument();
    expect(total.getByText("9,007,199,254,740,993.10")).toBeInTheDocument();
  });

  it("tolerates missing and partial totals", () => {
    expect(usageTotals({ items: [] })).toMatchObject({
      runs: 0,
      prompt_tokens: 0,
      completion_tokens: 0,
      credits: "0.000000",
    });
    expect(usageTotals({ items: FIXED.items, totals: { runs: 7 } })).toMatchObject({
      runs: 7,
      prompt_tokens: 1_515_000,
      credits: "1234567.800000",
    });
  });

  it("shows the server's response as it is, including a row with no model", async () => {
    const backend = createFakeBackend();
    // The body of `GET /api/v2/admin/ai-usage` (apps/core/src/admin/credits.rs).
    serveUsage(backend, {
      from: "2026-11-08T00:00:00+00:00",
      to: null,
      items: [
        {
          day: "2026-12-01",
          provider_id: null,
          model_id: null,
          runs: 2,
          prompt_tokens: 20,
          completion_tokens: 10,
          credits: "0.000000",
        },
      ],
      totals: { runs: 2, prompt_tokens: 20, completion_tokens: 10, credits: "0.000000" },
    });
    renderApp({ backend, path: "/ai-usage" });
    const rows = within(await table()).getAllByRole("row");
    expect(rows).toHaveLength(3);
    expect(within(rows[1] as HTMLElement).getByText("Unknown model")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("combobox", { name: "Model" }));
    expect(await screen.findByRole("option", { name: "All models" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: "Unknown model" })).not.toBeInTheDocument();
  });

  it("draws totals, a column for every day and a bar for each model", async () => {
    const backend = createFakeBackend();
    const { from, to } = defaultRange();
    serveUsage(backend, {
      items: [
        { ...FIXED.items[0], day: to, model_id: "gpt-4o", runs: 3, credits: "3.000000" },
        { ...FIXED.items[0], day: from, model_id: "gpt-4o-mini", runs: 1, credits: "1.000000" },
      ],
    });
    renderApp({ backend, path: "/ai-usage" });
    const totals = await screen.findByRole("group", { name: "Totals" });
    const credits = within(totals).getByRole("button", { name: /Credits/ });
    expect(credits).toHaveAttribute("aria-pressed", "true");
    expect(credits).toHaveTextContent("4.00");
    expect(credits).toHaveTextContent("1.00 per run");

    const chart = screen.getByRole("group", { name: /Credits per day/ });
    expect(chart.querySelectorAll(".usage-column")).toHaveLength(30);
    expect(chart.querySelectorAll(".usage-bar:not([data-empty])")).toHaveLength(2);

    const models = within(screen.getByRole("list", { name: "Usage by model" })).getAllByRole(
      "button",
    );
    expect(models.map((model) => model.textContent)).toEqual([
      "gpt-4o3.0075%",
      "gpt-4o-mini1.0025%",
    ]);

    await userEvent.click(within(totals).getByRole("button", { name: /Runs/ }));
    expect(screen.getByRole("heading", { name: "Runs per day" })).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  it("reads out a day from the keyboard", async () => {
    const backend = createFakeBackend();
    const { from, to } = defaultRange();
    serveUsage(backend, { items: [{ ...FIXED.items[0], day: to }] });
    renderApp({ backend, path: "/ai-usage" });
    const chart = await screen.findByRole("group", { name: /Credits per day/ });
    expect(screen.getByText(new RegExp(`^${to}: 0.10 credits, 12 runs`))).toBeInTheDocument();
    chart.focus();
    await userEvent.keyboard("{ArrowLeft}");
    expect(screen.queryByText(new RegExp(`^${to}:`))).not.toBeInTheDocument();
    expect(from < to).toBe(true);
  });

  it("starts on runs when nothing was priced, and filters from a model bar", async () => {
    const backend = createFakeBackend();
    serveUsage(backend, {
      items: [{ ...FIXED.items[0], day: defaultRange().to, credits: "0.000000" }],
    });
    renderApp({ backend, path: "/ai-usage" });
    expect(await screen.findByRole("heading", { name: "Runs per day" })).toBeInTheDocument();
    const bar = within(screen.getByRole("list", { name: "Usage by model" })).getByRole("button");
    await userEvent.click(bar);
    await waitFor(() =>
      expect(usageCalls(backend).some((c) => c.query.model_id === "gpt-4o")).toBe(true),
    );
  });

  it("filters by model and sends the model id to the API", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-usage" });
    await table();
    await userEvent.click(screen.getByRole("combobox", { name: "Model" }));
    expect(await screen.findByRole("option", { name: "All models" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "gpt-4o-mini" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "mock-1" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("option", { name: "gpt-4o-mini" }));
    await waitFor(() =>
      expect(usageCalls(backend).some((c) => c.query.model_id === "gpt-4o-mini")).toBe(true),
    );
    const grid = await table();
    await waitFor(() => {
      expect(within(grid).queryByText("mock-1")).not.toBeInTheDocument();
      expect(within(grid).getAllByText("gpt-4o-mini").length).toBeGreaterThan(0);
    });
  });

  it("asks for a new range when a date changes", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-usage" });
    await table();
    await customRange();
    const from = screen.getByRole("combobox", { name: "From" });
    await userEvent.clear(from);
    await userEvent.type(from, "December 1, 2026");
    await userEvent.tab();
    await waitFor(() =>
      expect(usageCalls(backend).some((c) => c.query.from === "2026-12-01")).toBe(true),
    );
    const last = usageCalls(backend).at(-1)?.query;
    expect(last?.to).toBe(defaultRange().to);
  });

  it("holds the request until both dates are set", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-usage" });
    await table();
    const before = usageCalls(backend).length;
    await customRange();
    const from = screen.getByRole("combobox", { name: "From" });
    await userEvent.clear(from);
    await userEvent.tab();
    await expectMessage(screen, "Choose a start and an end date.");
    expect(usageCalls(backend)).toHaveLength(before);
    expect(screen.getByRole("button", { name: "Export CSV" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
  });

  it("says so when the range has no usage", async () => {
    const backend = createFakeBackend();
    serveUsage(backend, { items: [] });
    renderApp({ backend, path: "/ai-usage" });
    await expectMessage(screen, "No AI usage in this range.");
    expect(screen.getByRole("button", { name: "Export CSV" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
  });

  it("shows an error with retry", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    let fail = true;
    backend.handle = (method, target, body, bearer) =>
      fail && target.includes("/ai-usage")
        ? { status: 500, body: { error: { code: "INTERNAL", message: "Usage store is down." } } }
        : original(method, target, body, bearer);
    renderApp({ backend, path: "/ai-usage" });
    await expectMessage(screen, "Usage store is down.");
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await table()).toBeInTheDocument();
  });

  it("says when a full page may hide more rows", async () => {
    const backend = createFakeBackend();
    serveUsage(backend, {
      items: Array.from({ length: USAGE_ROW_LIMIT }, (_, index) => ({
        day: `2026-01-${String((index % 28) + 1).padStart(2, "0")}`,
        model_id: `model-${index}`,
        runs: 1,
        prompt_tokens: 10,
        completion_tokens: 5,
        credits: "0.010000",
      })),
    });
    renderApp({ backend, path: "/ai-usage" });
    await expectMessage(
      screen,
      `Showing the first ${USAGE_ROW_LIMIT} rows. Narrow the date range.`,
    );
  });

  it("exports the rows as a CSV file without calling the server again", async () => {
    const backend = createFakeBackend();
    serveUsage(backend, {
      items: [
        ...FIXED.items,
        {
          day: "2026-12-02",
          model_id: "=cmd|calc",
          runs: 1,
          prompt_tokens: 1,
          completion_tokens: 1,
          credits: "0.000001",
        },
      ],
    });
    renderApp({ backend, path: "/ai-usage" });
    await table();
    const callsBefore = backend.calls.length;

    let blob: Blob | null = null;
    const create = vi.fn((value: Blob) => {
      blob = value;
      return "blob:ai-usage";
    });
    const revoke = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: create, configurable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revoke, configurable: true });
    const downloads: { name: string; href: string }[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      downloads.push({ name: this.download, href: this.href });
    });

    await userEvent.click(screen.getByRole("button", { name: "Export CSV" }));

    expect(downloads).toHaveLength(1);
    const { from, to } = defaultRange();
    expect(downloads[0]?.name).toBe(`ai-usage_${from}_${to}.csv`);
    expect(downloads[0]?.href).toBe("blob:ai-usage");
    expect(blob).not.toBeNull();
    const text = await new Promise<string>((resolve) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.readAsText(blob as unknown as Blob);
    });
    expect(text.split("\r\n")).toEqual([
      "day,model_id,runs,prompt_tokens,completion_tokens,credits",
      "2026-12-01,gpt-4o,12,12000,4800,0.100000",
      "2026-12-01,gpt-4o-mini,1500,1500000,600000,0.200000",
      "2026-12-02,gpt-4o,3,3000,1200,1234567.500000",
      "2026-12-02,'=cmd|calc,1,1,1,0.000001",
      "",
    ]);
    expect(backend.calls).toHaveLength(callsBefore);
    await waitFor(() => expect(revoke).toHaveBeenCalledWith("blob:ai-usage"));
  });
});
