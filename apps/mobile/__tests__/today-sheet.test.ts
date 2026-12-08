import { TODAY_SHEET } from "../src/app/(app)/_layout";

// Turning the header on after a modal opens rebuilds it endlessly on iOS.
it("opens the Today sheet with its header already on", () => {
  expect(TODAY_SHEET).toMatchObject({
    presentation: "modal",
    headerShown: true,
    title: "Today",
  });
});
