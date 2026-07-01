import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  CommandPaletteProvider,
  useCommandPalette,
} from "./command-palette";
import { OverlayProvider, useOverlays } from "./overlay-provider";

/**
 * EXAMPLE test for the Command_Palette + overlay interaction patterns (task 8.5).
 *
 * Where the unit tests in `command-palette.test.tsx` and `overlay-provider.test.tsx`
 * verify each surface in isolation, this file exercises the two together as a
 * cohesive user journey and pins the ui-spec interaction contract with concrete,
 * end-to-end examples:
 *
 * - `Cmd/Ctrl+K` opens the palette with input focus (Requirement 6.1).
 * - A typed query yields transaction-search, jump-to-settings, and
 *   initiate-journal-entry results (Requirement 6.2).
 * - Selecting initiate-journal-entry opens the `Journal_Entry_Form` in a
 *   right-side `Slideover` (Requirements 6.3, 7.1).
 * - `Escape` closes the palette and restores focus to the prior element
 *   (Requirement 6.5).
 * - The palette is reachable over an already-open `Slideover` (Requirement 6.6).
 * - Complex entry is presented in a `Slideover`, destructive confirmation in a
 *   center `Confirmation_Modal`, and a center modal is never used for complex
 *   entry (Requirements 7.1, 7.2, 7.3).
 * - A destructive delete inside an open `Slideover` keeps the drawer open and
 *   launches a separate center modal on top of it; confirming resolves and
 *   dismisses only the modal (Requirement 7.4).
 * - Dismissing a `Slideover` returns focus to the control that opened it
 *   (Requirement 7.5).
 */

const push = vi.fn();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push }),
}));

/**
 * A miniature dashboard that stitches the real providers together the way the
 * live shell does (Overlay outer, Command_Palette inner) and offers the entry
 * points a user would reach for: a ledger "Edit" control that opens an editing
 * Slideover containing a "Delete" destructive control, and a button to open the
 * palette imperatively for the reachability example.
 */
function DashboardHarness(): React.JSX.Element {
  return (
    <OverlayProvider>
      <CommandPaletteProvider
        renderJournalEntryForm={() => (
          <div data-command="journal-entry-form">
            <h2>New journal entry</h2>
            <label>
              Description
              <input aria-label="Description" />
            </label>
          </div>
        )}
      >
        <LedgerViewStub />
        <OpenPaletteButton />
      </CommandPaletteProvider>
    </OverlayProvider>
  );
}

/** Imperative opener used to prove the palette is reachable from a view. */
function OpenPaletteButton(): React.JSX.Element {
  const { open } = useCommandPalette();
  return (
    <button type="button" onClick={() => open()}>
      Open palette
    </button>
  );
}

/**
 * A stand-in ledger row whose "Edit" action opens an editing Slideover. The
 * drawer hosts a "Delete" destructive control that must launch a separate
 * center confirmation modal while keeping the drawer open (Requirement 7.4).
 */
function LedgerViewStub(): React.JSX.Element {
  const { openSlideover, confirmDestructive } = useOverlays();

  function EditDrawer(): React.JSX.Element {
    return (
      <div data-command="ledger-edit-form">
        <h2>Edit ledger entry</h2>
        <input aria-label="Memo" defaultValue="Office rent" />
        <button
          type="button"
          onClick={(event) => {
            const trigger = event.currentTarget;
            void confirmDestructive({
              title: "Delete entry",
              body: "This permanently removes the ledger entry.",
              confirmLabel: "Delete",
            }).then((confirmed) => {
              trigger.dataset.confirmed = String(confirmed);
            });
          }}
        >
          Delete entry
        </button>
      </div>
    );
  }

  return (
    <button
      type="button"
      onClick={(event) => openSlideover(<EditDrawer />, event.currentTarget)}
    >
      Edit row
    </button>
  );
}

function openPaletteViaShortcut(): void {
  fireEvent.keyDown(document, { key: "k", metaKey: true });
}

beforeEach(() => {
  push.mockClear();
});

describe("EXAMPLE: Command_Palette keyboard journey (Req 6.1, 6.2, 6.3, 6.5)", () => {
  it("opens on Cmd+K with input focus, lists the three result kinds, and initiates a journal entry in a Slideover", async () => {
    render(<DashboardHarness />);

    // 6.1 — Cmd+K opens the palette and focuses its search field.
    openPaletteViaShortcut();
    const input = await screen.findByLabelText("Search commands and transactions");
    await waitFor(() => expect(input).toHaveFocus());

    // 6.2 — a typed query surfaces transaction, navigate, and initiate results.
    fireEvent.change(input, { target: { value: "office rent" } });
    const listbox = screen.getByRole("listbox");
    expect(
      within(listbox).getByText('Search transactions for "office rent"'),
    ).toBeInTheDocument();
    expect(within(listbox).getByText("Jump to Settings")).toBeInTheDocument();
    expect(within(listbox).getByText("Start a new journal entry")).toBeInTheDocument();
    expect(
      listbox.querySelector('[data-command-result="transaction"]'),
    ).not.toBeNull();
    expect(listbox.querySelector('[data-command-result="navigate"]')).not.toBeNull();
    expect(
      listbox.querySelector('[data-command-result="initiate-journal-entry"]'),
    ).not.toBeNull();

    // 6.3 + 7.1 — initiate opens the Journal_Entry_Form in a right-side Slideover.
    fireEvent.click(screen.getByText("Start a new journal entry"));
    await waitFor(() =>
      expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull(),
    );
    expect(document.querySelector('[data-command="journal-entry-form"]')).not.toBeNull();
    // The palette closed itself before handing off to the drawer.
    expect(
      screen.queryByLabelText("Search commands and transactions"),
    ).not.toBeInTheDocument();
  });

  it("activates a navigate result entirely by keyboard (Req 6.2, 6.4)", async () => {
    render(<DashboardHarness />);
    openPaletteViaShortcut();
    const input = await screen.findByLabelText("Search commands and transactions");
    fireEvent.change(input, { target: { value: "settings" } });

    // Highlight starts on the transaction result; arrow down to the navigate
    // command and press Enter — no mouse involved.
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => expect(push).toHaveBeenCalledWith("/settings"));
  });

  it("closes on Escape and restores focus to the element that was focused before opening (Req 6.5)", async () => {
    render(<DashboardHarness />);
    const opener = screen.getByText("Open palette");
    opener.focus();
    expect(opener).toHaveFocus();

    openPaletteViaShortcut();
    expect(
      await screen.findByLabelText("Search commands and transactions"),
    ).toBeInTheDocument();

    fireEvent.keyDown(document, { key: "Escape", capture: true });
    await waitFor(() =>
      expect(
        screen.queryByLabelText("Search commands and transactions"),
      ).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(opener).toHaveFocus());
  });
});

describe("EXAMPLE: Command_Palette reachable over an open overlay (Req 6.6)", () => {
  it("opens on top of an open Slideover and Escape closes only the palette", async () => {
    render(<DashboardHarness />);

    // Open an editing Slideover first.
    fireEvent.click(screen.getByText("Edit row"));
    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();
    expect(screen.getByText("Edit ledger entry")).toBeInTheDocument();

    // The palette is still reachable via Cmd+K and layers over the drawer.
    openPaletteViaShortcut();
    expect(
      await screen.findByLabelText("Search commands and transactions"),
    ).toBeInTheDocument();
    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();

    // Escape closes only the palette; the drawer beneath it stays open.
    fireEvent.keyDown(document, { key: "Escape", capture: true });
    await waitFor(() =>
      expect(
        screen.queryByLabelText("Search commands and transactions"),
      ).not.toBeInTheDocument(),
    );
    expect(screen.getByText("Edit ledger entry")).toBeInTheDocument();
  });
});

describe("EXAMPLE: Slideover for entry, center modal for destructive confirmation (Req 7.1–7.5)", () => {
  it("opens editing in a Slideover, launches a delete confirmation in a center modal on top of it, and keeps the drawer open (Req 7.1, 7.2, 7.4)", async () => {
    render(<DashboardHarness />);

    // 7.1 — the editing task is presented in a right-side Slideover.
    const editButton = screen.getByText("Edit row");
    fireEvent.click(editButton);
    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();
    expect(screen.getByText("Edit ledger entry")).toBeInTheDocument();
    // 7.3 — complex entry never appears in the center confirmation modal.
    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).toBeNull();

    // 7.4 — the in-drawer Delete launches a separate center modal while the
    // Slideover stays open; the two overlays coexist.
    fireEvent.click(screen.getByText("Delete entry"));
    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).not.toBeNull();
    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();
    expect(screen.getByText("Edit ledger entry")).toBeInTheDocument();

    // 7.2 — confirming resolves the destructive action via the center modal and
    // dismisses only the modal, leaving the drawer intact.
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() =>
      expect(screen.getByText("Delete entry")).toHaveAttribute(
        "data-confirmed",
        "true",
      ),
    );
    expect(
      document.querySelector('[data-overlay="confirmation-modal"]'),
    ).toBeNull();
    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();
  });

  it("resolves the destructive confirmation as declined when cancelled (Req 7.2)", async () => {
    render(<DashboardHarness />);
    fireEvent.click(screen.getByText("Edit row"));
    fireEvent.click(screen.getByText("Delete entry"));

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(screen.getByText("Delete entry")).toHaveAttribute(
        "data-confirmed",
        "false",
      ),
    );
    // The drawer remains open after declining.
    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();
  });

  it("returns focus to the control that opened the Slideover when it is dismissed (Req 7.5)", async () => {
    render(<DashboardHarness />);
    const editButton = screen.getByText("Edit row");
    editButton.focus();
    fireEvent.click(editButton);
    expect(screen.getByText("Edit ledger entry")).toBeInTheDocument();

    // Dismiss the drawer via its close control.
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() =>
      expect(screen.queryByText("Edit ledger entry")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(editButton).toHaveFocus());
  });
});
