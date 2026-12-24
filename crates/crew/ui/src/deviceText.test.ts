import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: vi.fn() }));

const SIZE = "crew.device.font-size";
const TRACK = "crew.device.letter-spacing";

let store: Map<string, string>;
let props: Map<string, string>;
let prefs: typeof import("./displayPrefs");

const pc = (over: Partial<import("./displayPrefs").DisplayPrefs> = {}) => async () => ({
  font: "",
  codeFont: "",
  fontSize: "17",
  letterSpacing: "0.02",
  lineHeight: "1.6",
  fontWeight: "500",
  ...over,
});
const scale = () => Number(props.get("--chat-scale") ?? 1);
const away = async () => {
  throw new Error("away");
};

/** A fresh page: modules forget, storage does not. */
async function reload() {
  vi.resetModules();
  props.clear();
  prefs = await import("./displayPrefs");
}

beforeEach(async () => {
  store = new Map();
  props = new Map();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  });
  vi.stubGlobal("document", {
    documentElement: {
      style: {
        setProperty: (k: string, v: string) => props.set(k, v),
        removeProperty: (k: string) => props.delete(k),
      },
    },
  });
  vi.stubGlobal("window", { __CREW_WEB__: true });
  await reload();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("a phone's text size", () => {
  it("keeps the first size read from the PC, once", async () => {
    await prefs.loadLaptopPrefs(pc());
    expect(store.get(SIZE)).toBe("17");
    await prefs.loadLaptopPrefs(pc({ fontSize: "20" }));
    expect(store.get(SIZE)).toBe("17");
    expect(scale()).toBeCloseTo(17 / 15);
  });

  it("shows 15 and saves nothing while the PC's size is unknown", async () => {
    await prefs.loadLaptopPrefs(away);
    prefs.applyDeviceText();
    await prefs.loadLaptopPrefs(pc({ fontSize: "" }));
    expect(scale()).toBe(1);
    expect(store.has(SIZE)).toBe(false);
    await prefs.loadLaptopPrefs(pc());
    expect(store.get(SIZE)).toBe("17");
  });

  it("is not overwritten by the PC, and the default is a value of its own", async () => {
    store.set(SIZE, "20");
    await prefs.loadLaptopPrefs(pc());
    expect(scale()).toBeCloseTo(20 / 15);
    prefs.setDeviceText("fontSize", 15);
    expect(store.get(SIZE)).toBe("15");
    await prefs.loadLaptopPrefs(pc());
    expect(scale()).toBe(1);
  });

  it("reads over a stored value that is not a number", async () => {
    store.set(SIZE, "huge");
    store.set(TRACK, "");
    await prefs.loadLaptopPrefs(pc());
    expect(store.get(SIZE)).toBe("17");
    expect(props.get("--chat-tracking")).toBe("0.02em");
  });
});

describe("a phone's other text settings", () => {
  const FOLLOW = "crew.device.follow-pc";
  const tracking = () => props.get("--chat-tracking");

  it("follow the PC while the switch is on, as it is at first", async () => {
    await prefs.loadLaptopPrefs(pc());
    expect(prefs.getDeviceText().follow).toBe(true);
    expect(store.has(TRACK)).toBe(false);
    await prefs.loadLaptopPrefs(pc({ letterSpacing: "0.08", lineHeight: "1.9" }));
    expect(tracking()).toBe("0.08em");
    expect(props.get("--chat-leading")).toBe("1.9");
  });

  it("start from the PC's values when turned off, and stop taking them", async () => {
    await prefs.loadLaptopPrefs(pc());
    prefs.setFollowPc(false);
    expect(tracking()).toBe("0.02em");
    await prefs.loadLaptopPrefs(pc({ letterSpacing: "0.08" }));
    expect(tracking()).toBe("0.02em");
  });

  it("go back to the PC when turned on, and bring this device's values back when turned off", async () => {
    await prefs.loadLaptopPrefs(pc());
    prefs.setFollowPc(false);
    prefs.setDeviceText("letterSpacing", 0.05);
    prefs.setFollowPc(true);
    expect(tracking()).toBe("0.02em");
    await prefs.loadLaptopPrefs(pc({ letterSpacing: "0.08" }));
    expect(tracking()).toBe("0.08em");
    prefs.setFollowPc(false);
    expect(tracking()).toBe("0.05em");
  });

  it("start from the first read when turned off before the PC is heard", async () => {
    prefs.setFollowPc(false);
    expect(store.has(TRACK)).toBe(false);
    await prefs.loadLaptopPrefs(pc());
    await prefs.loadLaptopPrefs(pc({ letterSpacing: "0.08" }));
    expect(tracking()).toBe("0.02em");
  });

  it("leave the text size to the device either way", async () => {
    await prefs.loadLaptopPrefs(pc());
    prefs.setDeviceText("fontSize", 20);
    prefs.setFollowPc(false);
    prefs.setFollowPc(true);
    expect(scale()).toBeCloseTo(20 / 15);
  });

  it("show this device's values after a reload with the PC away", async () => {
    prefs.setFollowPc(false);
    prefs.setDeviceText("fontSize", 20);
    prefs.setDeviceText("lineHeight", 1.8);
    await reload();
    prefs.applyDeviceText();
    expect(store.get(FOLLOW)).toBe("0");
    expect(scale()).toBeCloseTo(20 / 15);
    expect(props.get("--chat-leading")).toBe("1.8");
  });

  it("are never sent to the PC", () => {
    const send = vi.fn(async () => undefined);
    prefs.setFollowPc(false);
    prefs.setDeviceText("fontWeight", 600);
    prefs.mirrorDisplayPrefs(send);
    expect(send).not.toHaveBeenCalled();
  });

  it("still change in a browser that refuses storage", async () => {
    const refuse = () => {
      throw new Error("blocked");
    };
    vi.stubGlobal("localStorage", { getItem: refuse, setItem: refuse, removeItem: refuse });
    await prefs.loadLaptopPrefs(pc());
    prefs.setDeviceText("fontSize", 20);
    prefs.setFollowPc(false);
    prefs.setDeviceText("letterSpacing", 0.05);
    await prefs.loadLaptopPrefs(pc());
    expect(scale()).toBeCloseTo(20 / 15);
    expect(tracking()).toBe("0.05em");
  });
});
