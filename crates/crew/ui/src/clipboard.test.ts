/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";

vi.mock("./web", () => ({ isWeb: () => true }));
import { readClipboard } from "./clipboard";

Object.defineProperty(navigator, "clipboard", {
  configurable: true,
  value: { readText: async () => "API_KEY=1" },
});

describe("clipboard", () => {
  it("reads through the browser on the phone", async () => {
    expect(await readClipboard()).toBe("API_KEY=1");
  });
});
