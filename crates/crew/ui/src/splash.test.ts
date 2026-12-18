/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { splashDone, splashStage, splashStep } from "./splash";

// The page the window loads first, as it ships.
const page = readFileSync(resolve(__dirname, "../index.html"), "utf8");
const scripts = [...page.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]);
const themeScript = scripts.find((s) => s.includes("crew.theme"))!;
const splashScript = scripts.find((s) => s.includes("__crewSplash"))!;
const markup = page.slice(page.indexOf('<div id="splash"'), page.indexOf("<script>", page.indexOf('<div id="splash"')));

type Handle = { stage(i: number): void; done(): void };
const handle = () => (window as Window & { __crewSplash?: Handle }).__crewSplash!;
const splash = () => document.getElementById("splash");
const has = (cls: string) => !!splash()?.classList.contains(cls);

function boot({ reduced = false, lang = "ko", theme = "dark" } = {}) {
  localStorage.setItem("crew.theme", theme);
  document.documentElement.lang = lang;
  document.documentElement.removeAttribute("style");
  delete document.documentElement.dataset.glass;
  window.matchMedia = ((q: string) => ({ matches: reduced && q.includes("reduce"), media: q })) as never;
  new Function(themeScript)();
  // The theme script sets the language from storage, so the test sets it after.
  document.documentElement.lang = lang;
  document.body.innerHTML = markup + '<div id="root"></div>';
  new Function(splashScript)();
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
});
afterEach(() => {
  vi.useRealTimers();
  localStorage.clear();
  document.body.innerHTML = "";
  delete (window as Window & { __crewSplash?: Handle }).__crewSplash;
});

describe("the splash index.html draws", () => {
  it("is the app icon: a background and four faces, each with eyes", () => {
    boot();
    expect(splash()?.querySelectorAll(".splash-logo .lbg")).toHaveLength(1);
    const faces = splash()!.querySelectorAll(".splash-logo .lf");
    expect(faces).toHaveLength(4);
    faces.forEach((f) => expect(f.querySelector(".eyes")).not.toBeNull());
    expect(splash()?.getAttribute("aria-hidden")).toBe("true");
  });

  it("paints the theme's colour under it from the first frame, and clears it when it goes", () => {
    boot({ theme: "light" });
    expect(document.documentElement.style.background).toMatch(/#ffffff|rgb\(255, 255, 255\)/);
    handle().done();
    vi.advanceTimersByTime(1500);
    expect(splash()).toBeNull();
    expect(document.documentElement.style.background).toBe("");
    boot({ theme: "dark" });
    expect(document.documentElement.style.background).toMatch(/#19191b|rgb\(25, 25, 27\)/);
  });

  it("leaves a glass window see-through", () => {
    boot({ theme: "glass" });
    expect(document.documentElement.dataset.glass).toBe("");
    expect(document.documentElement.style.background).toBe("");
  });

  it("shows from the first frame, and a quick start still plays the whole motion before it leaves", () => {
    boot();
    expect(has("shown")).toBe(true);
    handle().stage(1);
    handle().done(); // loading was over at once
    // Faces fly in 0.6s + the last one's 0.24s wait, then the 0.32s blink: 1.16s.
    vi.advanceTimersByTime(1150);
    expect(has("leaving")).toBe(false);
    expect(splash()).not.toBeNull();
    vi.advanceTimersByTime(20);
    expect(has("leaving")).toBe(true);
    expect(has("scatter")).toBe(true);
    vi.advanceTimersByTime(330);
    expect(splash()).toBeNull();
  });

  it("leaves right after the motion when loading ends later", () => {
    boot();
    handle().stage(1);
    vi.advanceTimersByTime(2000);
    handle().done();
    vi.advanceTimersByTime(10);
    expect(has("leaving")).toBe(true);
    vi.advanceTimersByTime(330);
    expect(splash()).toBeNull();
  });

  it("has a top strip that moves the window", () => {
    boot();
    expect(splash()!.querySelector(".splash-drag")!.hasAttribute("data-tauri-drag-region")).toBe(true);
  });

  it("says each step, in the app's language, and marks the steps behind", () => {
    boot();
    const text = () => splash()!.querySelector(".splash-text")!.textContent;
    const dots = () => [...splash()!.querySelectorAll(".splash-dots i")].map((d) => d.className);
    expect(text()).toBe("데몬 연결 중…");
    expect(dots()).toEqual(["on", "", ""]);
    handle().stage(2);
    expect(text()).toBe("대화 여는 중…");
    expect(dots()).toEqual(["done", "done", "on"]);
    boot({ lang: "en" });
    expect(splash()!.querySelector(".splash-text")!.textContent).toBe("Connecting to Crew…");
  });

  it("brings the icon together on its own if no word comes in 0.6s, and blinks once it has", () => {
    boot();
    vi.advanceTimersByTime(590);
    expect(has("gather")).toBe(false);
    vi.advanceTimersByTime(20);
    expect(has("gather")).toBe(true);
    vi.advanceTimersByTime(850);
    expect(has("blink")).toBe(true);
  });

  it("steps aside when the daemon has not answered in 3s, for the connection banner", () => {
    boot();
    vi.advanceTimersByTime(2990);
    expect(has("leaving")).toBe(false);
    vi.advanceTimersByTime(20);
    expect(has("leaving")).toBe(true);
    vi.advanceTimersByTime(400);
    expect(splash()).toBeNull();
  });

  it("waits past 3s once the daemon answered, but never past 15s", () => {
    boot();
    handle().stage(1);
    vi.advanceTimersByTime(5000);
    expect(splash()).not.toBeNull();
    expect(has("leaving")).toBe(false);
    vi.advanceTimersByTime(10_000);
    vi.advanceTimersByTime(400);
    expect(splash()).toBeNull();
  });

  it("with less motion: stands finished from the start and only fades", () => {
    boot({ reduced: true });
    expect(has("gather")).toBe(true);
    vi.advanceTimersByTime(200);
    handle().done();
    vi.advanceTimersByTime(400);
    expect(has("leaving")).toBe(true);
    expect(has("scatter")).toBe(false);
    vi.advanceTimersByTime(1000);
    expect(has("blink")).toBe(false);
  });

  it("ignores a late word once it is on its way out", () => {
    boot();
    vi.advanceTimersByTime(200);
    handle().done();
    handle().stage(2);
    expect(splash()!.querySelector(".splash-text")!.textContent).toBe("데몬 연결 중…");
  });

  it("keeps its motion off when less motion is asked for, in its own CSS", () => {
    expect(page).toMatch(/@media \(prefers-reduced-motion: reduce\)\s*\{[\s\S]*#splash \.lf[\s\S]*transition: none !important/);
  });
});

describe("splash.ts", () => {
  it("passes steps on, and does nothing on a page with no splash", () => {
    expect(() => splashStage(1)).not.toThrow();
    expect(() => splashDone()).not.toThrow();
    const calls: unknown[] = [];
    (window as Window & { __crewSplash?: Handle }).__crewSplash = {
      stage: (i) => calls.push(i),
      done: () => calls.push("done"),
    };
    splashStage(1);
    splashStage(2);
    splashDone();
    expect(calls).toEqual([1, 2, "done"]);
  });

  it("follows loading: answered, listed, then the open chat's rows", () => {
    const at = (s: Partial<Parameters<typeof splashStep>[0]>) =>
      splashStep({ connected: null, listed: false, selected: "a", messagesFor: null, ...s });
    expect(at({})).toBe(0);
    expect(at({ connected: true })).toBe(1);
    expect(at({ connected: true, listed: true })).toBe(2);
    expect(at({ connected: true, listed: true, messagesFor: "b" })).toBe(2);
    expect(at({ connected: true, listed: true, messagesFor: "a" })).toBe("done");
    // No chat to open: the list is the end.
    expect(at({ connected: true, listed: true, selected: null })).toBe("done");
    // The connection banner takes over.
    expect(at({ connected: false })).toBe("done");
  });
});
