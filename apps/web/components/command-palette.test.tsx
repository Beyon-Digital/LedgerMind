import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { CommandPaletteProvider, buildCommandResults, useCommandPalette } from "./command-palette";
import { OverlayProvider, useOverlays } from "./overlay-provider";

/**
 * Unit tests for the Command_Palette (task 8.3).
 *
 * Covers the Requirement 6 core behavior: Cmd/Ctrl+K opens with input focus
 * (6.1), a typed query yields transaction/navigate/initiate results (6.2),
 * initiate opens a Slideover (6.3), keyboard activation needs no mouse (6.4),
 * Escape closes and restores focus (6.5), and the palette is reachable over an
 * open Slideover (6.6). The broader EXAMPLE coverage lives in task 8.5.
 */

const push = vi.fn();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push }),
}));

function Harness(): React.JSX.Element {
  const { open, isOpen } = useCommandPalette();
  return (
    <div>
      <button type="button" onClick={() => open()}>
        Open palette
      </button>
      <span data-testid="palette-open">{String(isOpen)}</span>
    </div>
  );
}

function renderPalette() {
  return render(
    <OverlayProvider>
      <CommandPaletteProvider>
        <Harness />
      </CommandPaletteProvider>
    </OverlayProvider>,
  );
}

beforeEach(() => {
  push.mockClear();
});

describe("buildCommandResults", () => {
  it("returns no results for an empty or whitespace query", () => {
    expect(buildCommandResults("")).toEqual([]);
    expect(buildCommandResults("   ")).toEqual([]);
  });

  it("returns transaction, navigate, and initiate results for a query (Req 6.2)", () => {
    const results = buildCommandResults("acme");
    expect(results.map((r) => r.kind)).toEqual([
      "transaction",
      "navigate",
      "initiate-journal-entry",
    ]);
    const navigate = results.find((r) => r.kind === "navigate");
    expect(navigate).toMatchObject({ kind: "navigate", href: "/settings" });
  });
});

describe("CommandPaletteProvider — open/close", () => {
  it("opens on Cmd+K with input focus (Req 6.1)", async () => {
    renderPalette();
    fireEvent.keyDown(document, { key: "k", metaKey: true });

    const input = await screen.findByLabelText("Search commands and transactions");
    await waitFor(() => expect(input).toHaveFocus());
  });

  it("opens on Ctrl+K (Req 6.1)", async () => {
    renderPalette();
    fireEvent.keyDown(document, { key: "k", ctrlKey: true });
    expect(await screen.findByLabelText("Search commands and transactions")).toBeInTheDocument();
  });

  it("closes on Escape and restores focus to the opener (Req 6.5)", async () => {
    renderPalette();
    const opener = screen.getByText("Open palette");
    opener.focus();
    fireEvent.keyDown(document, { key: "k", metaKey: true });
    expect(await screen.findByLabelText("Search commands and transactions")).toBeInTheDocument();

    fireEvent.keyDown(document, { key: "Escape", capture: true });

    await waitFor(() =>
      expect(screen.queryByLabelText("Search commands and transactions")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(opener).toHaveFocus());
  });
});

describe("CommandPaletteProvider — results and activation", () => {
  it("shows the three result kinds for a typed query (Req 6.2)", async () => {
    renderPalette();
    fireEvent.keyDown(document, { key: "k", metaKey: true });
    const input = await screen.findByLabelText("Search commands and transactions");
    fireEvent.change(input, { target: { value: "rent" } });

    expect(document.querySelector('[data-command-result="transaction"]')).not.toBeNull();
    expect(document.querySelector('[data-command-result="navigate"]')).not.toBeNull();
    expect(document.querySelector('[data-command-result="initiate-journal-entry"]')).not.toBeNull();
  });

  it("navigates via the keyboard without a mouse (Req 6.4)", async () => {
    renderPalette();
    fireEvent.keyDown(document, { key: "k", metaKey: true });
    const input = await screen.findByLabelText("Search commands and transactions");
    fireEvent.change(input, { target: { value: "settings" } });

    // First result (transaction) is highlighted; arrow down to the navigate
    // command, then Enter to activate it — all keyboard.
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => expect(push).toHaveBeenCalledWith("/settings"));
  });

  it("opens the Journal_Entry_Form Slideover on initiate (Req 6.3)", async () => {
    renderPalette();
    fireEvent.keyDown(document, { key: "k", metaKey: true });
    const input = await screen.findByLabelText("Search commands and transactions");
    fireEvent.change(input, { target: { value: "journal" } });

    fireEvent.click(screen.getByText("Start a new journal entry"));

    await waitFor(() =>
      expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull(),
    );
    expect(document.querySelector('[data-command="journal-entry-form"]')).not.toBeNull();
  });
});

describe("CommandPaletteProvider — reachable over a Slideover (Req 6.6)", () => {
  function OverlayHarness(): React.JSX.Element {
    const { open } = useCommandPalette();
    return (
      <button type="button" onClick={() => open()}>
        Open palette
      </button>
    );
  }

  it("opens over an already-open Slideover and Escape closes only the palette", async () => {
    function Opener(): React.JSX.Element {
      const overlays = useOverlays();
      return (
        <button type="button" onClick={() => overlays.openSlideover(<p>Drawer body</p>)}>
          Open drawer
        </button>
      );
    }

    render(
      <OverlayProvider>
        <CommandPaletteProvider>
          <Opener />
          <OverlayHarness />
        </CommandPaletteProvider>
      </OverlayProvider>,
    );

    fireEvent.click(screen.getByText("Open drawer"));
    expect(screen.getByText("Drawer body")).toBeInTheDocument();

    // Palette opens on top of the drawer.
    fireEvent.keyDown(document, { key: "k", metaKey: true });
    expect(await screen.findByLabelText("Search commands and transactions")).toBeInTheDocument();

    // Escape closes only the palette; the drawer remains open.
    fireEvent.keyDown(document, { key: "Escape", capture: true });
    await waitFor(() =>
      expect(screen.queryByLabelText("Search commands and transactions")).not.toBeInTheDocument(),
    );
    expect(screen.getByText("Drawer body")).toBeInTheDocument();
  });
});

describe("useCommandPalette", () => {
  it("throws when used outside a CommandPaletteProvider", () => {
    function Orphan(): React.JSX.Element {
      useCommandPalette();
      return <div />;
    }
    expect(() => render(<Orphan />)).toThrow(/CommandPaletteProvider/);
  });
});
