import { Suspense } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { PageBoundary } from "./ErrorBoundary";
import { lazyPage } from "./lazy-page";

function Invoice({ id }: { id: string }): React.JSX.Element {
  return <p>Invoice {id}</p>;
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("lazyPage", () => {
  it("fetches the page when it is first shown, once, and passes its props on", async () => {
    const load = vi.fn(async () => ({ Invoice, unrelated: 1 }));
    const Page = lazyPage(() => load().then((module) => module.Invoice));
    expect(load).not.toHaveBeenCalled();

    const { rerender } = render(
      <Suspense fallback={<p>placeholder</p>}>
        <Page id="INV-7" />
      </Suspense>,
    );
    expect(screen.getByText("placeholder")).toBeVisible();
    expect(await screen.findByText("Invoice INV-7")).toBeVisible();

    rerender(
      <Suspense fallback={<p>placeholder</p>}>
        <Page id="INV-8" />
      </Suspense>,
    );
    expect(screen.getByText("Invoice INV-8")).toBeVisible();
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("asks for the page again after a fetch that failed", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const load = vi
      .fn<() => Promise<{ Invoice: typeof Invoice }>>()
      .mockRejectedValueOnce(new Error("synthetic network failure"))
      .mockResolvedValue({ Invoice });
    const Page = lazyPage(() => load().then((module) => module.Invoice));
    const user = userEvent.setup();
    render(
      <PageBoundary>
        <Suspense fallback={<p>placeholder</p>}>
          <Page id="INV-7" />
        </Suspense>
      </PageBoundary>,
    );
    const retry = await screen.findByRole("button", { name: "Try again" });
    // Not fetched again until a person asks.
    expect(load).toHaveBeenCalledTimes(1);
    await user.click(retry);
    expect(await screen.findByText("Invoice INV-7")).toBeVisible();
    expect(load).toHaveBeenCalledTimes(2);
  });
});
