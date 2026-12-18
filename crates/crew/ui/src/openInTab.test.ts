// @vitest-environment happy-dom
import { describe, expect, it, vi } from "vitest";
import { openInTab } from "./web";

describe("openInTab", () => {
  it("clicks a target=_blank link instead of window.open, and refuses other schemes", () => {
    const clicks: string[] = [];
    const spy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      clicks.push(`${this.href}|${this.target}|${this.rel}`);
    });
    const open = vi.spyOn(window, "open");
    expect(openInTab("https://github.com/im-ian/crew")).toBe(true);
    expect(openInTab("/api/file?path=%2Ftmp%2Fa.png")).toBe(true);
    expect(openInTab("javascript:alert(1)")).toBe(false);
    expect(clicks[0]).toBe("https://github.com/im-ian/crew|_blank|noopener noreferrer");
    expect(clicks).toHaveLength(2);
    expect(open).not.toHaveBeenCalled();
    spy.mockRestore();
    open.mockRestore();
  });
});
