import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import {
  autonomyRead,
  install,
  makeWorld,
  refused,
  refusedOverHttp,
  routineRead,
  succeeded,
  type World,
} from "../home/surfaceWorld";
import { AutonomySection } from "./AutonomySection";

let client: QueryClient;

function renderSection(world: World): void {
  install(world);
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <AutonomySection />
    </QueryClientProvider>,
  );
}

/** The command a person's Save runs: it changes the world as the server would,
 * at the revision the person sent, and refuses a stale one. */
function applying(world: World): World["commands"][string] {
  return (payload, key) => {
    if (payload["expected_policy_revision"] !== world.autonomy.revision) {
      return refused("stale_policy_revision", "VERSION_CONFLICT");
    }
    const revision = world.autonomy.revision + 1;
    world.autonomy =
      payload["preset"] === "routine_on_its_own"
        ? routineRead(String(payload["cap"]), { revision, changed_by_name: "Me" })
        : autonomyRead({ revision, changed_by_name: "Me" });
    return succeeded({
      policy_set_id: "set-1",
      revision,
      policy_revision: key,
      preset: payload["preset"],
      ...(payload["cap"] ? { cap: payload["cap"], currency: payload["currency"] } : {}),
    });
  };
}

beforeEach(() => {
  window.history.replaceState({}, "", "/app/ask/settings");
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

/** The section has read the setting: its lists are there. */
const loaded = () => screen.findByRole("heading", { name: "Always needs a person" });
const radio = (name: RegExp) => screen.getByRole("radio", { name });
const save = () => screen.getByRole("button", { name: "Save" });
const applyCalls = (world: World) =>
  world.calls.filter((call) => call.path.endsWith("/workflow.policy.apply_preset"));

describe("Autonomy, reading it", () => {
  it("says in words which preset is active, what always needs a person and what Copilot can never do", async () => {
    renderSection(makeWorld());
    await loaded();
    const section = screen
      .getByRole("heading", { name: "Autonomy" })
      .closest("section") as HTMLElement;
    expect(
      within(section).getByText("Review everything", { selector: "[data-slot=badge]" }),
    ).toBeVisible();
    expect(
      within(section).getByText(/every change Copilot proposes waits for a person/),
    ).toBeVisible();
    expect(within(section).getByText(/Last changed by Asha Rao, 2 days ago/)).toBeVisible();
    expect(within(section).getByRole("heading", { name: "Always needs a person" })).toBeVisible();
    expect(within(section).getByText("Releasing a payment always needs a person")).toBeVisible();
    expect(within(section).getByRole("heading", { name: "Copilot can never" })).toBeVisible();
    expect(within(section).getByText("Copilot can never change these settings")).toBeVisible();
  });

  it("links to the activity log", async () => {
    renderSection(makeWorld());
    const link = await screen.findByRole("link", { name: "See what Copilot has done" });
    expect(link).toHaveAttribute("href", "/app/ask/activity");
  });

  it("shows Routine with its exact cap as text", async () => {
    renderSection(makeWorld({ autonomy: routineRead("5000.5000") }));
    expect(
      await screen.findByText(/Journals up to 5000.5000 INR dated in an open period/),
    ).toBeVisible();
    expect(radio(/Routine on its own/)).toBeChecked();
    expect(screen.getByLabelText("Cap for each journal")).toHaveValue("5000.5000");
    expect(screen.getByText("INR", { selector: "span" })).toBeVisible();
    expect(save()).toBeDisabled();
  });

  it("shows a person without permission the settings, who can change them, and no way to change them", async () => {
    renderSection(makeWorld({ autonomy: routineRead("5000.0000", { can_change: false }) }));
    expect(
      await screen.findByText(/You can read these settings but not change them/),
    ).toBeVisible();
    expect(screen.getByText(/Only the company owner can change this\./)).toBeVisible();
    expect(screen.queryByRole("radio")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Save" })).not.toBeInTheDocument();
  });

  it("lists a custom set's rules in words, read-only, and says a preset replaces it", async () => {
    renderSection(
      makeWorld({
        autonomy: autonomyRead({
          preset: "custom",
          label: "Custom",
          summary: "Custom rules apply, listed below. Anything no rule covers waits for a person.",
          rules: [
            { rule_key: "tiny", effect: "ALLOW", words: "Post journals up to 10.0000 INR" },
            { rule_key: "never_big", effect: "DENY", words: "Refuse journals over 90000.0000 INR" },
          ],
        }),
      }),
    );
    expect(await screen.findByRole("heading", { name: "Custom rules" })).toBeVisible();
    expect(screen.getByText("Post journals up to 10.0000 INR")).toBeVisible();
    expect(screen.getByText("Refuse journals over 90000.0000 INR")).toBeVisible();
    expect(
      screen.getByText(
        /Custom rules can’t be edited here\. Choosing a preset below replaces them\./,
      ),
    ).toBeVisible();
    expect(screen.getByRole("radio", { name: /Review everything/ })).not.toBeChecked();
    expect(screen.getByRole("radio", { name: /Routine on its own/ })).not.toBeChecked();
    expect(save()).toBeDisabled();
  });

  it("says why when it cannot be read, and reads again on Try again", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ fail: new Set(["autonomy"]) });
    renderSection(world);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Couldn’t load the autonomy settings",
    );
    world.fail.clear();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await loaded()).toBeVisible();
  });
});

describe("Autonomy, changing it", () => {
  it("applies Routine with the cap canonicalised, at the revision it was looking at, after a confirmation in words", async () => {
    const user = userEvent.setup();
    const world = makeWorld();
    world.commands["workflow.policy.apply_preset"] = applying(world);
    renderSection(world);
    await loaded();
    expect(save()).toBeDisabled();

    await user.click(radio(/Routine on its own/));
    expect(save()).toBeDisabled();
    await user.type(screen.getByLabelText("Cap for each journal"), "5000.5");
    expect(save()).toBeEnabled();
    await user.click(save());

    const dialog = await screen.findByRole("dialog", {
      name: "Let Copilot do routine work on its own?",
    });
    expect(within(dialog).getByText(/journals up to INR 5000.5000 on its own/)).toBeVisible();
    expect(within(dialog).getByText(/No one approves them first/)).toBeVisible();
    expect(within(dialog).getByText(/Paying and filing always need a person/)).toBeVisible();
    expect(applyCalls(world)).toHaveLength(0);

    await user.click(within(dialog).getByRole("button", { name: "Change autonomy" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    expect(applyCalls(world)).toHaveLength(1);
    expect(applyCalls(world)[0]?.body).toMatchObject({
      payload: {
        preset: "routine_on_its_own",
        cap: "5000.5000",
        currency: "INR",
        expected_policy_revision: 3,
      },
    });
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Routine on its own is on. Copilot posts journals up to INR 5000.5000 on its own.",
    );
    // The section reads the new setting, at its new revision.
    expect(await screen.findByText(/Last changed by Me/)).toBeVisible();
    expect(radio(/Routine on its own/)).toBeChecked();
    expect(save()).toBeDisabled();
  });

  it("applies Review everything without a cap and says what stops", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ autonomy: routineRead() });
    world.commands["workflow.policy.apply_preset"] = applying(world);
    renderSection(world);
    await loaded();
    await user.click(radio(/Review everything/));
    await user.click(save());
    const dialog = await screen.findByRole("dialog", {
      name: "Review everything Copilot proposes?",
    });
    expect(within(dialog).getByText(/Nothing is done on its own/)).toBeVisible();
    expect(within(dialog).getByText(/already made are not touched/)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Change autonomy" }));
    await waitFor(() => expect(applyCalls(world)).toHaveLength(1));
    expect(applyCalls(world)[0]?.body).toEqual({
      idempotency_key: expect.stringMatching(/^workflow\.policy\.apply_preset-/),
      payload: { preset: "review_everything", expected_policy_revision: 3 },
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Review everything is on.");
  });

  it("changes nothing when the confirmation is cancelled or dismissed with Escape", async () => {
    const user = userEvent.setup();
    const world = makeWorld();
    renderSection(world);
    await loaded();
    await user.click(radio(/Routine on its own/));
    await user.type(screen.getByLabelText("Cap for each journal"), "100");
    await user.click(save());
    await screen.findByRole("dialog");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    await user.click(save());
    await screen.findByRole("dialog");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(applyCalls(world)).toHaveLength(0);
    expect(save()).toHaveFocus();
  });

  it("names the cap problem under the field and keeps Save off until the cap is an amount above zero", async () => {
    const user = userEvent.setup();
    renderSection(makeWorld());
    await loaded();
    await user.click(radio(/Routine on its own/));
    const cap = screen.getByLabelText("Cap for each journal");
    await user.type(cap, "0");
    expect(screen.getByRole("alert")).toHaveTextContent("Enter an amount above zero, in INR.");
    expect(cap).toHaveAttribute("aria-invalid", "true");
    expect(save()).toBeDisabled();
    await user.clear(cap);
    await user.type(cap, "12.34567");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at most four digits after the decimal point.",
    );
    expect(save()).toBeDisabled();
    await user.clear(cap);
    await user.type(cap, "12.3456");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(save()).toBeEnabled();
  });

  it("does not offer Save for the preset and cap already in force", async () => {
    const user = userEvent.setup();
    renderSection(makeWorld({ autonomy: routineRead("5000.0000") }));
    await loaded();
    const cap = screen.getByLabelText("Cap for each journal");
    await user.clear(cap);
    await user.type(cap, "5000");
    expect(save()).toBeDisabled();
    await user.type(cap, ".01");
    expect(save()).toBeEnabled();
  });

  it("says someone else changed it, shows what is in force now and changes nothing, when the revision is stale", async () => {
    const user = userEvent.setup();
    const world = makeWorld();
    renderSection(world);
    await loaded();
    await user.click(radio(/Routine on its own/));
    await user.type(screen.getByLabelText("Cap for each journal"), "900");
    // Another person applied Routine with another cap while this one looked.
    world.autonomy = routineRead("100.0000", { revision: 4, changed_by_name: "Asha Rao" });
    world.commands["workflow.policy.apply_preset"] = () =>
      refusedOverHttp("stale_policy_revision", "VERSION_CONFLICT", 409);
    await user.click(save());
    await user.click(await screen.findByRole("button", { name: "Change autonomy" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Someone else changed these settings while you were looking");
    expect(alert).toHaveTextContent("Nothing was changed");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    // The form shows what is in force now, not the person's unsaved choice.
    await waitFor(() =>
      expect(screen.getByLabelText("Cap for each journal")).toHaveValue("100.0000"),
    );
    expect(screen.getByText(/Journals up to 100.0000 INR dated in an open period/)).toBeVisible();
    expect(save()).toBeDisabled();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("says a missing permission in words when the server refuses the person", async () => {
    const user = userEvent.setup();
    const world = makeWorld();
    world.commands["workflow.policy.apply_preset"] = () =>
      refusedOverHttp("capability:policy:manage", "FORBIDDEN", 403);
    renderSection(world);
    await loaded();
    await user.click(radio(/Routine on its own/));
    await user.type(screen.getByLabelText("Cap for each journal"), "100");
    await user.click(save());
    await user.click(await screen.findByRole("button", { name: "Change autonomy" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "You don’t have permission to change this. Ask a workspace owner",
    );
  });

  it("sends a new idempotency key for each confirmed attempt", async () => {
    const user = userEvent.setup();
    const world = makeWorld();
    let attempts = 0;
    world.commands["workflow.policy.apply_preset"] = () => {
      attempts += 1;
      return attempts === 1
        ? refused("cap_too_precise")
        : succeeded({ preset: "review_everything" });
    };
    renderSection(world);
    await loaded();
    await user.click(radio(/Routine on its own/));
    await user.type(screen.getByLabelText("Cap for each journal"), "100");
    await user.click(save());
    await user.click(await screen.findByRole("button", { name: "Change autonomy" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("at most four digits");
    await user.click(save());
    await user.click(await screen.findByRole("button", { name: "Change autonomy" }));
    await waitFor(() => expect(applyCalls(world)).toHaveLength(2));
    const keys = applyCalls(world).map(
      (call) => (call.body as { idempotency_key: string }).idempotency_key,
    );
    expect(new Set(keys).size).toBe(2);
  });

  it("says no policy is active, without custom rules, a default or a starting setting", async () => {
    const user = userEvent.setup();
    const world = makeWorld({
      autonomy: autonomyRead({
        preset: "custom",
        label: "Custom",
        summary:
          "No policy is active, so every change Copilot proposes is refused until one is chosen.",
        revision: 0,
        policy_set_id: null,
        changed_by_name: null,
        changed_at: null,
        rules: [],
      }),
    });
    world.commands["workflow.policy.apply_preset"] = applying(world);
    renderSection(world);
    expect(await screen.findByRole("heading", { name: "No policy is active" })).toBeVisible();
    expect(screen.getByText(/every change Copilot proposes is refused/)).toBeVisible();
    expect(screen.getByText("Choose a preset below to start one.")).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Custom rules" })).not.toBeInTheDocument();
    expect(screen.queryByText(/Anything no rule covers/)).not.toBeInTheDocument();
    expect(screen.queryByText(/replaces them/)).not.toBeInTheDocument();
    expect(screen.queryByText(/starting setting/)).not.toBeInTheDocument();
    await user.click(radio(/Review everything/));
    await user.click(save());
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByText(/replaces the custom rules/)).not.toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Change autonomy" }));
    await waitFor(() => expect(applyCalls(world)).toHaveLength(1));
    expect(applyCalls(world)[0]?.body).toMatchObject({ payload: { expected_policy_revision: 0 } });
  });

  it("replaces a custom set only after saying so, and sends the revision it read", async () => {
    const user = userEvent.setup();
    const world = makeWorld({
      autonomy: autonomyRead({ preset: "custom", label: "Custom", revision: 7 }),
    });
    world.commands["workflow.policy.apply_preset"] = applying(world);
    renderSection(world);
    await screen.findByRole("heading", { name: "Custom rules" });
    await user.click(radio(/Review everything/));
    expect(save()).toBeEnabled();
    await user.click(save());
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("This replaces the custom rules now in place.")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Change autonomy" }));
    await waitFor(() => expect(applyCalls(world)).toHaveLength(1));
    expect(applyCalls(world)[0]?.body).toMatchObject({ payload: { expected_policy_revision: 7 } });
  });

  it("cannot be dismissed while the change is on its way, and says it is saving", async () => {
    const user = userEvent.setup();
    let release: () => void = () => undefined;
    const world = makeWorld({
      hold: { "workflow.policy.apply_preset": new Promise((r) => (release = r)) },
    });
    world.commands["workflow.policy.apply_preset"] = applying(world);
    renderSection(world);
    await loaded();
    await user.click(radio(/Routine on its own/));
    await user.type(screen.getByLabelText("Cap for each journal"), "100");
    await user.click(save());
    await user.click(await screen.findByRole("button", { name: "Change autonomy" }));
    expect(await screen.findByRole("button", { name: "Saving" })).toBeDisabled();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog")).toBeVisible();
    release();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await screen.findByRole("status")).toHaveTextContent("Routine on its own is on.");
  });
});
