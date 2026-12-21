import { expect, it } from "vitest";
import { isWindows } from "./hostOs";

it("names Windows from the desktop window's user agent", () => {
  expect(isWindows("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe(true);
  expect(isWindows("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")).toBe(false);
  expect(isWindows("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)")).toBe(false);
  expect(isWindows("")).toBe(false);
});
