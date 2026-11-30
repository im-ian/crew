/**
 * @vitest-environment happy-dom
 */
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./web", () => ({ isWeb: () => true }));
import { clearClipboardIf, loadPasteClear, readClipboard, savePasteClear } from "./clipboard";

let held = "";
Object.defineProperty(navigator, "clipboard", {
  configurable: true,
  value: { readText: async () => held, writeText: async (t: string) => void (held = t) },
});

afterEach(() => localStorage.clear());

describe("clipboard", () => {
  it("reads through the browser on the phone", async () => {
    held = "API_KEY=1";
    expect(await readClipboard()).toBe("API_KEY=1");
  });
  it("empties the clipboard only while it still holds what was read", async () => {
    held = "A=1";
    expect(await clearClipboardIf("A=1")).toBe(true);
    expect(held).toBe("");
    held = "copied since";
    expect(await clearClipboardIf("A=1")).toBe(false);
    expect(held).toBe("copied since");
  });
  it("leaves the clipboard alone after a paste unless turned on", () => {
    expect(loadPasteClear()).toBe(false);
    savePasteClear(true);
    expect(loadPasteClear()).toBe(true);
    savePasteClear(false);
    expect(loadPasteClear()).toBe(false);
  });
});
