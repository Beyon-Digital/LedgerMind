import { useRef } from "react";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { CopilotModel } from "../../lib/copilot-api";
import { CopilotComposer } from "./CopilotComposer";

const model = (over: Partial<CopilotModel>): CopilotModel => ({
  provider_id: "p",
  model_id: "claude-x",
  tools: true,
  structured_output: true,
  vision: false,
  available: true,
  auto_default: false,
  ...over,
});

function Composer({ modelId, models }: { modelId: string; models: CopilotModel[] }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  return (
    <CopilotComposer
      text=""
      onTextChange={() => undefined}
      inputRef={ref}
      mode="ask"
      onModeChange={() => undefined}
      modelId={modelId}
      onModelChange={() => undefined}
      models={models}
      busy={false}
      running={false}
      uploading={false}
      stopPending={false}
      attachments={[]}
      onAttach={() => undefined}
      onAddDocument={() => undefined}
      onRemoveAttachment={() => undefined}
      onSubmit={() => undefined}
      onStop={() => undefined}
    />
  );
}

describe("the model picker and credits", () => {
  it("names a model's price in its label when it is not the standard one", () => {
    render(<Composer modelId="claude-x" models={[model({ credit_multiplier: "2.000000" })]} />);
    expect(screen.getByRole("combobox", { name: "AI model" })).toHaveTextContent("claude-x · 2×");
  });

  it("shows the plain name for the standard price, and when the server names none", () => {
    const { rerender } = render(
      <Composer modelId="claude-x" models={[model({ credit_multiplier: "1.000000" })]} />,
    );
    expect(screen.getByRole("combobox", { name: "AI model" })).toHaveTextContent(/^claude-x$/);
    rerender(<Composer modelId="claude-x" models={[model({})]} />);
    expect(screen.getByRole("combobox", { name: "AI model" })).toHaveTextContent(/^claude-x$/);
  });
});
