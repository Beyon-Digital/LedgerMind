import { runErrorText } from "../src/screens/copilot/runError";

const SERVER_DETAIL =
  "No AI provider is configured. A platform administrator sets one in the admin console under AI providers.";

describe("runErrorText", () => {
  it("shows the server's location detail as it is", () => {
    expect(
      runErrorText({ code: "model_not_configured", message: SERVER_DETAIL }),
    ).toBe(SERVER_DETAIL);
  });

  it("falls back to the code when the run carries no message", () => {
    expect(runErrorText({ code: "model_not_configured" })).toBe(
      "model_not_configured",
    );
    expect(runErrorText({ code: "model_not_configured", message: "" })).toBe(
      "model_not_configured",
    );
  });

  it("says the run failed when nothing readable came back", () => {
    expect(runErrorText(null)).toBe("The run failed before finishing.");
    expect(runErrorText({})).toBe("The run failed before finishing.");
    expect(runErrorText("model_not_configured")).toBe(
      "The run failed before finishing.",
    );
  });
});
