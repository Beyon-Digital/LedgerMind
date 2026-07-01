import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { OverlayProvider, useOverlays } from "./overlay-provider";

/**
 * Unit tests for the OverlayProvider / useOverlays overlay manager.
 *
 * Covers the Requirement 7 interaction contract: complex entry opens in a
 * right-side Slideover (7.1), destructive confirmation resolves via a center
 * modal (7.2), a Slideover-launched confirmation keeps the drawer open (7.4),
 * and dismissal returns focus to the opener (7.5). The broader EXAMPLE coverage
 * of the overlay patterns lives in task 8.5.
 */

function Harness(): React.JSX.Element {
  const { openSlideover, closeSlideover, confirmDestructive } = useOverlays();
  return (
    <div>
      <button
        type="button"
        onClick={(event) =>
          openSlideover(<p>Drawer body</p>, event.currentTarget)
        }
      >
        Open drawer
      </button>
      <button type="button" onClick={() => closeSlideover()}>
        Close drawer
      </button>
      <button
        type="button"
        data-result="pending"
        onClick={(event) => {
          // Capture the element synchronously: `event.currentTarget` is reused
          // by React and becomes null after the first `await`.
          const button = event.currentTarget;
          void confirmDestructive({
            title: "Delete entry",
            body: "This cannot be undone.",
            confirmLabel: "Delete",
          }).then((confirmed) => {
            button.dataset.result = String(confirmed);
          });
        }}
      >
        Ask destructive
      </button>
    </div>
  );
}

function renderHarness() {
  return render(
    <OverlayProvider>
      <Harness />
    </OverlayProvider>,
  );
}

describe("OverlayProvider — Slideover (complex entry)", () => {
  it("presents complex-entry content in a right-side Slideover (Req 7.1)", () => {
    renderHarness();
    fireEvent.click(screen.getByText("Open drawer"));

    const slideover = document.querySelector('[data-overlay="slideover"]');
    expect(slideover).not.toBeNull();
    expect(screen.getByText("Drawer body")).toBeInTheDocument();
    // Complex entry is never shown in the center confirmation modal.
    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).toBeNull();
  });

  it("closes the Slideover and returns focus to the opener on dismiss (Req 7.5)", async () => {
    renderHarness();
    const opener = screen.getByText("Open drawer");
    fireEvent.click(opener);
    expect(screen.getByText("Drawer body")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Close drawer"));
    expect(screen.queryByText("Drawer body")).not.toBeInTheDocument();

    await waitFor(() => expect(opener).toHaveFocus());
  });

  it("dismisses the Slideover on Escape", () => {
    renderHarness();
    fireEvent.click(screen.getByText("Open drawer"));
    expect(screen.getByText("Drawer body")).toBeInTheDocument();

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByText("Drawer body")).not.toBeInTheDocument();
  });
});

describe("OverlayProvider — confirmDestructive (center modal)", () => {
  it("resolves true when the destructive action is confirmed (Req 7.2)", async () => {
    renderHarness();
    const ask = screen.getByText("Ask destructive");
    fireEvent.click(ask);

    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).not.toBeNull();
    expect(screen.getByText("Delete entry")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Delete" }));

    await waitFor(() =>
      expect(ask).toHaveAttribute("data-result", "true"),
    );
    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).toBeNull();
  });

  it("resolves false when the destructive action is cancelled", async () => {
    renderHarness();
    const ask = screen.getByText("Ask destructive");
    fireEvent.click(ask);

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    await waitFor(() =>
      expect(ask).toHaveAttribute("data-result", "false"),
    );
  });

  it("resolves false when dismissed with Escape", async () => {
    renderHarness();
    const ask = screen.getByText("Ask destructive");
    fireEvent.click(ask);

    fireEvent.keyDown(document, { key: "Escape" });

    await waitFor(() =>
      expect(ask).toHaveAttribute("data-result", "false"),
    );
  });

  it("keeps an open Slideover open when a confirmation is launched on top (Req 7.4)", () => {
    renderHarness();
    fireEvent.click(screen.getByText("Open drawer"));
    fireEvent.click(screen.getByText("Ask destructive"));

    // Both overlays coexist: the drawer stays open, the modal sits on top.
    expect(
      document.querySelector('[data-overlay="slideover"]'),
    ).not.toBeNull();
    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).not.toBeNull();
    expect(screen.getByText("Drawer body")).toBeInTheDocument();
  });
});

describe("useOverlays", () => {
  it("throws when used outside an OverlayProvider", () => {
    function Orphan(): React.JSX.Element {
      useOverlays();
      return <div />;
    }
    expect(() => render(<Orphan />)).toThrow(/OverlayProvider/);
  });
});
