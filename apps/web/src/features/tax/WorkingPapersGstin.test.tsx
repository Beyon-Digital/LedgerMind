import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, json, mount, serve, TENANT } from "../lists/testTransport";
import { gstRegistration } from "../suite/lineTaxFixtures";
import { GstReturnPanel } from "./GstReturnPanel";

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

const second = {
  ...gstRegistration(),
  id: "reg-2",
  registration_number: "29AAACM5586C1Z2",
  is_default: false,
};
const start = (registrations: unknown[]) => {
  const server = serve((call) => {
    if (call.url.pathname === "/api/v1/preferences")
      return json({ base_currency: "INR", country: "IN" });
    if (call.name === "tax/registrations") return data({ registrations, can_configure: true });
    if (call.name === "tax/gst-draft") return data({ draft: null });
    return undefined;
  });
  mount(<GstReturnPanel tenant={TENANT} />);
  return server;
};
const asked = (server: ReturnType<typeof start>) =>
  server.reads("tax/gst-draft").at(-1)?.url.searchParams.get("registration_id") ?? null;

it("keeps working papers for each of several GSTINs, the default first", async () => {
  const server = start([gstRegistration(), second]);
  const user = userEvent.setup();
  const pick = await screen.findByRole("combobox", { name: "GSTIN" });
  expect(pick).toHaveTextContent(gstRegistration().registration_number);
  await waitFor(() => expect(asked(server)).toBe(gstRegistration().id));

  await user.click(pick);
  await user.click(screen.getByRole("option", { name: "29AAACM5586C1Z2" }));
  await waitFor(() => expect(asked(server)).toBe("reg-2"));

  // Papers made before there were several name no GSTIN, and are still there.
  await user.click(screen.getByRole("combobox", { name: "GSTIN" }));
  await user.click(screen.getByRole("option", { name: "Papers not kept by GSTIN" }));
  await waitFor(() => expect(asked(server)).toBeNull());
});

it("asks for no GSTIN where there is one", async () => {
  start([gstRegistration()]);
  await screen.findByRole("heading", { name: "Step 1 of 4 · Add records" });
  expect(screen.queryByRole("combobox", { name: "GSTIN" })).toBeNull();
});
