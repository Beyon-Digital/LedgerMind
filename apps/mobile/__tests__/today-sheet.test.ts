import { CHATS_SHEET, NEW_SHEET, TODAY_SHEET } from "../src/app/(app)/_layout";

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
