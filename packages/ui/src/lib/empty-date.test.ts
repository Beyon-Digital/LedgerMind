import { expect, it } from "vitest";

import { isEmptyDate } from "./empty-date";

it("marks only a date box that holds no date", () => {
  expect(isEmptyDate("date", "")).toBe(true);
  expect(isEmptyDate("date", "2026-12-26")).toBeUndefined();
  expect(isEmptyDate("text", "")).toBeUndefined();
  // Nobody holds its value, so nothing is known about it.
  expect(isEmptyDate("date", undefined)).toBeUndefined();
});
