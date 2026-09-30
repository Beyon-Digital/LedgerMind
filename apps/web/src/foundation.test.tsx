import { render, screen } from "@testing-library/react";
import "@testing-library/jest-dom/vitest";
import { describe, expect, it } from "vitest";
import { Modal } from "@finops/ui";
import { runtimeConfig } from "./lib/runtime-config";

describe("adaptive foundation", () => {
  it("uses safe, explicit runtime defaults", () => {
    expect(runtimeConfig()).toMatchObject({
      apiBaseUrl: expect.stringMatching(/^https?:\/\//),
      graphqlUrl: expect.stringMatching(/^https?:\/\//),
      websocketUrl: expect.stringMatching(/^wss?:\/\//),
    });
  });
  it("renders the shared dialog with an accessible close action", () => {
    render(
      <Modal open onClose={() => undefined} title="Choose a contact">
        <button>Confirm</button>
      </Modal>,
    );
    expect(screen.getByRole("dialog", { name: "Choose a contact" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Close" })).toBeVisible();
  });
});
