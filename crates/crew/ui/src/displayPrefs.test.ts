import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: vi.fn() }));

import {
  getLaptopPrefs,
  loadLaptopPrefs,
  mirrorDisplayPrefs,
  type DisplayPrefs,
} from "./displayPrefs";

function fakeRoot() {
  const props = new Map<string, string>();
  const style = {
    setProperty: (k: string, v: string) => props.set(k, v),
    removeProperty: (k: string) => props.delete(k),
  };
  vi.stubGlobal("document", { documentElement: { style } });
  return props;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("mirrorDisplayPrefs", () => {
  it("tells the daemon what the laptop's window shows", () => {
    vi.stubGlobal("localStorage", {
      getItem: (k: string) =>
        ({
          "crew.font-family": "Pretendard",
          "crew.font-size": "large",
          "crew.letter-spacing": "0.04",
          "crew.line-height": "1.8",
          "crew.font-weight": "500",
        })[k] ?? null,
    });
    const send = vi.fn(async () => undefined);
    mirrorDisplayPrefs(send);
    expect(send).toHaveBeenCalledWith({
      font: "Pretendard",
      codeFont: "",
      fontSize: "17",
      letterSpacing: "0.04",
      lineHeight: "1.8",
      fontWeight: "500",
    });
  });

  it("sends nothing from a phone, which follows the laptop", () => {
    vi.stubGlobal("window", { __CREW_WEB__: true });
    const send = vi.fn(async () => undefined);
    mirrorDisplayPrefs(send);
    expect(send).not.toHaveBeenCalled();
  });
});

describe("loadLaptopPrefs", () => {
  it("shows chat as the laptop does and keeps what it read", async () => {
    const props = fakeRoot();
    const laptop: DisplayPrefs = {
      font: "Pretendard",
      codeFont: "D2Coding",
      fontSize: "large",
      letterSpacing: "0.04",
      lineHeight: "1.8",
      fontWeight: "500",
      userName: "민수",
    };
    await loadLaptopPrefs(async () => laptop);
    expect(getLaptopPrefs()).toEqual(laptop);
    expect(props.get("--font-user")).toContain('"Pretendard"');
    expect(props.get("--mono-user")).toContain('"D2Coding"');
    expect(Number(props.get("--chat-scale"))).toBeCloseTo(17 / 15);
    expect(props.get("--chat-tracking")).toBe("0.04em");
    expect(props.get("--chat-leading")).toBe("1.8");
    expect(props.get("--weight-shift")).toBe("100");
  });

  it("keeps the last read when the laptop is away", async () => {
    fakeRoot();
    const before = getLaptopPrefs();
    await loadLaptopPrefs(async () => {
      throw new Error("away");
    });
    expect(getLaptopPrefs()).toBe(before);
  });
});
