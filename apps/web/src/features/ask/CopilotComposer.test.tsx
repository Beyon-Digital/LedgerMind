import { useRef, useState } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CopilotComposer } from "./CopilotComposer";

function ComposerHarness({
  submit,
  stop,
  running = false,
}: {
  submit: () => void;
  stop: () => void;
  running?: boolean;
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
      busy={false}
      running={running}
      uploading={false}
      stopPending={false}
      attachments={[]}
      onAttach={() => undefined}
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
