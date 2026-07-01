import "@testing-library/jest-dom/vitest";

import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// Unmount React trees between tests so each property-test iteration starts
// from a clean DOM.
afterEach(() => {
  cleanup();
});
