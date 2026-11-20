import { useRef, useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CopilotComposer } from "./CopilotComposer";

function ComposerHarness({
  submit,
  stop,
  running = false,
  busy = false,
  attach = () => undefined,
  addDocument = () => undefined,
}: {
  submit: () => void;
  stop: () => void;
  running?: boolean;
  busy?: boolean;
  attach?: (files: File[]) => void;
  addDocument?: (files: File[]) => void;
}) {
  const [text, setText] = useState("A question");
  const ref = useRef<HTMLTextAreaElement>(null);
  return (
    <CopilotComposer
      text={text}
      onTextChange={setText}
      inputRef={ref}
      mode="ask"
      onModeChange={() => undefined}
      modelId=""
      onModelChange={() => undefined}
      models={[]}
      busy={busy}
      running={running}
      uploading={false}
      stopPending={false}
      attachments={[]}
      onAttach={attach}
      onAddDocument={addDocument}
      onRemoveAttachment={() => undefined}
      onSubmit={submit}
      onStop={stop}
    />
  );
}

describe("Composer keyboard and run control", () => {
  it("keeps IME confirmation and Shift+Enter local, and submits ordinary Enter", () => {
    const submit = vi.fn();
    render(<ComposerHarness submit={submit} stop={vi.fn()} />);
    const input = screen.getByRole("textbox", { name: "Message Copilot" });
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(submit).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(submit).toHaveBeenCalledOnce();
  });
  it("allows drafting while a response runs and exposes an explicit stop action", () => {
    const submit = vi.fn();
    const stop = vi.fn();
    render(<ComposerHarness submit={submit} stop={stop} running />);
    const input = screen.getByRole("textbox", { name: "Message Copilot" });
    fireEvent.change(input, { target: { value: "My next question" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input).toHaveValue("My next question");
    expect(submit).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Send message" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Stop response" }));
    expect(stop).toHaveBeenCalledOnce();
  });
});

describe("Composer add menu", () => {
  afterEach(() => window.history.replaceState({}, "", "/"));

  it("lists the document group, a divider, then the manual route, in that order", async () => {
    const user = userEvent.setup();
    render(<ComposerHarness submit={vi.fn()} stop={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Add to message" }));
    const menu = await screen.findByRole("menu", { name: "Add to message" });
    const rows = screen.getAllByRole("menuitem").map((row) => row.textContent);
    expect(rows).toEqual(["Add a document", "Attach a file", "Review it myself"]);
    expect(screen.getAllByRole("separator")).toHaveLength(1);
    // The divider sits between the file rows and the manual route.
    const order = Array.from(menu.querySelectorAll('[role="menuitem"], [role="separator"]')).map(
      (node) => node.getAttribute("role"),
    );
    expect(order).toEqual(["menuitem", "menuitem", "separator", "menuitem"]);
  });

  it("hands a chosen document to Add a document and a chosen file to Attach a file", async () => {
    const user = userEvent.setup();
    const attach = vi.fn();
    const addDocument = vi.fn();
    render(
      <ComposerHarness submit={vi.fn()} stop={vi.fn()} attach={attach} addDocument={addDocument} />,
    );
    const bill = new File(["%PDF"], "bill.pdf", { type: "application/pdf" });
    const note = new File(["hello"], "note.txt", { type: "text/plain" });
    await user.upload(screen.getByLabelText("Choose a document to add"), bill);
    await user.upload(screen.getByLabelText("Choose files to attach"), note);
    expect(addDocument).toHaveBeenCalledOnce();
    expect(addDocument.mock.calls[0]?.[0]).toEqual([bill]);
    expect(attach).toHaveBeenCalledOnce();
    expect(attach.mock.calls[0]?.[0]).toEqual([note]);
  });

  it("opens the manual upload page from Review it myself", async () => {
    const user = userEvent.setup();
    render(<ComposerHarness submit={vi.fn()} stop={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Add to message" }));
    await user.click(await screen.findByRole("menuitem", { name: "Review it myself" }));
    expect(window.location.pathname).toBe("/app/money/documents/new");
  });

  it("closes on Escape with focus back on the control, and is off while a message is sending", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<ComposerHarness submit={vi.fn()} stop={vi.fn()} />);
    const control = screen.getByRole("button", { name: "Add to message" });
    await user.click(control);
    expect(await screen.findByRole("menu")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
    expect(control).toHaveFocus();
    rerender(<ComposerHarness submit={vi.fn()} stop={vi.fn()} busy />);
    expect(screen.getByRole("button", { name: "Add to message" })).toBeDisabled();
  });
});
