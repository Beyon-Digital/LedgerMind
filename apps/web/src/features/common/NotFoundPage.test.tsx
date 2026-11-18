import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";

import { NotFoundPage } from "./NotFoundPage";

afterEach(cleanup);

it("says what was not found and offers one way home", async () => {
  window.history.pushState({}, "", "/app/no-such-page");
  render(<NotFoundPage path="/app/no-such-page" />);
  expect(screen.getByRole("heading", { name: "We couldn’t find that page" })).toBeInTheDocument();
  expect(screen.getByText("/app/no-such-page")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Go to Home" }));
  expect(window.location.pathname).toBe("/app/home");
});
