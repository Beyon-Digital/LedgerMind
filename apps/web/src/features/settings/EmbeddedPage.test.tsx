import { useState } from "react";
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { PageHeader, PageHeaderSlotContext } from "@finops/ui";

import { EmbeddedPage } from "./EmbeddedPage";

afterEach(cleanup);

/** The shell's header, with the host page already holding it. */
function Shell({ children }: { children: React.ReactNode }): React.JSX.Element {
  const [actions, setActions] = useState<HTMLElement | null>(null);
  return (
    <>
      <header data-testid="header" ref={setActions} />
      <PageHeaderSlotContext.Provider
        value={{ title: null, actions, owner: "host", claim: () => () => undefined }}
      >
        {children}
      </PageHeaderSlotContext.Provider>
    </>
  );
}

describe("a page shown as a tab's body", () => {
  it("draws no title of its own and keeps its actions in the shared header", async () => {
    render(
      <Shell>
        <EmbeddedPage>
          <PageHeader title="Automations" actions={<button type="button">Add rule</button>} />
          <p>Body</p>
        </EmbeddedPage>
      </Shell>,
    );
    expect(screen.getByText("Body")).toBeVisible();
    expect(screen.queryByRole("heading")).not.toBeInTheDocument();
    expect(
      await within(screen.getByTestId("header")).findByRole("button", { name: "Add rule" }),
    ).toBeVisible();
  });
});
