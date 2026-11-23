import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { CopilotContextProvider, useCopilotRecord, useCopilotRecordChip } from "./copilot-context";
import type { RecordRef } from "./copilot-record";

afterEach(cleanup);

function Probe(): React.JSX.Element {
  const { record, remove } = useCopilotRecordChip();
  return (
    <>
      <output aria-label="chip">
        {record ? `${record.kind}|${record.id}|${record.label}` : "none"}
      </output>
      <button type="button" onClick={remove}>
        remove
      </button>
    </>
  );
}

function Screen({ record }: { record: Pick<RecordRef, "kind" | "id" | "label"> | null }) {
  useCopilotRecord(record);
  return null;
}

const chip = () => screen.getByLabelText("chip").textContent;

describe("the record context provider", () => {
  it("holds the record a screen registers while it is mounted", () => {
    const app = (screenRecord: RecordRef | null | "gone") => (
      <CopilotContextProvider>
        <Probe />
        {screenRecord === "gone" ? null : <Screen record={screenRecord} />}
      </CopilotContextProvider>
    );
    const { rerender } = render(app(null));
    expect(chip()).toBe("none");
    rerender(app({ kind: "bill", id: "b1", label: "VB-1" }));
    expect(chip()).toBe("bill|b1|VB-1");
    rerender(app({ kind: "bill", id: "b1", label: "VB-1 (approved)" }));
    expect(chip()).toBe("bill|b1|VB-1 (approved)");
    rerender(app("gone"));
    expect(chip()).toBe("none");
  });

  it("registers nothing until the record has loaded", () => {
    render(
      <CopilotContextProvider>
        <Probe />
        <Screen record={null} />
      </CopilotContextProvider>,
    );
    expect(chip()).toBe("none");
  });

  it("forgets a removal only when the record leaves the screen", () => {
    const record = { kind: "party", id: "p1", label: "Acme" } as const;
    const app = (shown: boolean, label: string = record.label) => (
      <CopilotContextProvider>
        <Probe />
        {shown ? <Screen record={{ ...record, label }} /> : null}
      </CopilotContextProvider>
    );
    const { rerender } = render(app(true));
    act(() => screen.getByRole("button", { name: "remove" }).click());
    expect(chip()).toBe("none");
    rerender(app(true, "Acme Traders"));
    expect(chip()).toBe("none");
    rerender(app(false));
    rerender(app(true));
    expect(chip()).toBe("party|p1|Acme");
  });

  it("does nothing for a screen rendered without the shell", () => {
    expect(() =>
      render(<Screen record={{ kind: "item", id: "i1", label: "Widget" }} />),
    ).not.toThrow();
  });
});
