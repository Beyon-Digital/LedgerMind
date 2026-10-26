import { useRef, useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Modal } from "@finops/ui";

function EditableDialog(): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  return (
    <>
      <button onClick={() => setOpen(true)}>Open record</button>
      <Modal open={open} title="Record details" onClose={() => setOpen(false)}>
        <input
          aria-label="Record note"
          value={note}
          onChange={(event) => setNote(event.target.value)}
        />
      </Modal>
    </>
  );
}

function NestedDialogs(): React.JSX.Element {
  const [open, setOpen] = useState(true);
  const [picker, setPicker] = useState(false);
  return (
    <>
      <Modal open={open} title="Account editor" onClose={() => setOpen(false)}>
        <button onClick={() => setPicker(true)}>Open source picker</button>
      </Modal>
      <Modal open={picker} title="Source picker" onClose={() => setPicker(false)}>
        <input aria-label="Find a source" />
      </Modal>
    </>
  );
}

function PointerDialog(): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLElement | null>(null);
  return (
    <>
      <button
        onClick={(event) => {
          opener.current = event.currentTarget;
          setOpen(true);
        }}
      >
        Open by pointer
      </button>
      <Modal
        open={open}
        title="Pointer record"
        onClose={() => setOpen(false)}
        returnFocusRef={opener}
      >
        Synthetic record
      </Modal>
    </>
  );
}

describe("dialog focus lifecycle", () => {
  it("restores an explicit opener even when a pointer click never focused it", () => {
    render(<PointerDialog />);
    const trigger = screen.getByRole("button", { name: "Open by pointer" });
    expect(document.activeElement).toBe(document.body);
    fireEvent.click(trigger);
    expect(screen.getByRole("button", { name: "Close" })).toHaveFocus();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(trigger).toHaveFocus();
  });

  it("labels nested dialogs distinctly and closes only the topmost one", () => {
    render(<NestedDialogs />);
    const trigger = screen.getByRole("button", { name: "Open source picker" });
    trigger.focus();
    fireEvent.click(trigger);
    expect(screen.getByRole("dialog", { name: "Source picker" })).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Account editor" })).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Source picker" })).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Account editor" })).toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("keeps typing focus across parent updates and returns to the trigger on Escape", async () => {
    render(<EditableDialog />);
    const trigger = screen.getByRole("button", { name: "Open record" });
    trigger.focus();
    fireEvent.click(trigger);
    expect(screen.getByRole("button", { name: "Close" })).toHaveFocus();
    const note = screen.getByRole("textbox", { name: "Record note" });
    note.focus();
    fireEvent.change(note, { target: { value: "Synthetic review note" } });
    expect(note).toHaveFocus();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(trigger).toHaveFocus());
  });
});
