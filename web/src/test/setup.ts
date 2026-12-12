// Adds DOM matchers (toBeInTheDocument, toHaveTextContent, …) to vitest's expect, and
// unmounts every rendered tree after each test so tests can't see each other's DOM.
import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
