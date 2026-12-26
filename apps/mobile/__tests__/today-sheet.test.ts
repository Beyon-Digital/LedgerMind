import {
  CHATS_SHEET,
  NEW_SHEET,
  PAGE,
  TODAY_SHEET,
  overSheet,
} from "../src/app/(app)/_layout";

// Turning the header on after a modal opens rebuilds it endlessly on iOS.
it("opens chat history with its header already on", () => {
  expect(CHATS_SHEET).toMatchObject({
    presentation: "modal",
    headerShown: true,
    title: "Chats",
  });
});

it("opens + New with its header already on", () => {
  expect(NEW_SHEET).toMatchObject({
    presentation: "modal",
    headerShown: true,
    title: "New",
  });
});

it("opens the Today sheet with its header already on", () => {
  expect(TODAY_SHEET).toMatchObject({
    presentation: "modal",
    headerShown: true,
    title: "Today",
  });
});

// A link that arrives while a sheet is up: iOS opens its page as a sheet too.
it("opens a page over a sheet with its header on, and a way back", () => {
  expect(PAGE.headerShown).toBe(true);
  const routes = ["(tabs)", "reports", "create", "firm/join"].map((name) => ({
    name,
    key: `${name}-1`,
  }));
  expect(routes.map(({ key }) => overSheet(routes, key))).toEqual([
    false,
    false,
    false,
    true,
  ]);
});
