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
  it("follow the PC except the ones changed here, until given back", async () => {
    await prefs.loadLaptopPrefs(pc());
    prefs.setDeviceText("letterSpacing", 0.05);
    await prefs.loadLaptopPrefs(pc({ letterSpacing: "0.08", lineHeight: "1.9" }));
    expect(props.get("--chat-tracking")).toBe("0.05em");
    expect(props.get("--chat-leading")).toBe("1.9");

    prefs.setDeviceText("letterSpacing", null);
    expect(store.has(TRACK)).toBe(false);
    expect(props.get("--chat-tracking")).toBe("0.08em");
  });

  it("show this device's values after a reload with the PC away", async () => {
    prefs.setDeviceText("fontSize", 20);
    prefs.setDeviceText("lineHeight", 1.8);
    await reload();
    prefs.applyDeviceText();
    expect(scale()).toBeCloseTo(20 / 15);
    expect(props.get("--chat-leading")).toBe("1.8");
  });

  it("are never sent to the PC", () => {
    const send = vi.fn(async () => undefined);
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
    await prefs.loadLaptopPrefs(pc());
    expect(scale()).toBeCloseTo(20 / 15);
  });
});
