/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";

const disk = { text: "" };
vi.mock("../api", () => ({
  api: {
    readTextFile: (path: string) =>
      Promise.resolve({ path, text: disk.text, size: disk.text.length, truncated: false }),
    fileStamp: () => Promise.resolve({ exists: true, size: disk.text.length, mtimeMs: 1 }),
    openPath: () => Promise.resolve(),
    locateFile: () => Promise.resolve({ found: [], looked: [] }),
  },
}));
vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));
const lang = vi.hoisted(() => ({ locale: "ko" as "ko" | "en" }));
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate(lang.locale, key, vars);
  return { useLocale: () => ({ locale: lang.locale, t }), useT: () => t };
});
// Each line colored in two pieces, split mid-word, so a hit crosses the spans.
vi.mock("../highlight", () => ({
  langFor: () => "ts",
  highlightLines: async (text: string) =>
    text.split("\n").map((line) => {
      const cut = Math.ceil(line.length / 2);
      return [
        { text: line.slice(0, cut), dark: "#fff", light: "#000" },
        { text: line.slice(cut), dark: "#aaa", light: "#333" },
      ].filter((tok) => tok.text);
    }),
}));

import { fileViewTakesKey } from "../fileFind";
import { FileView } from "./FileView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The WebView's CSS highlight registry, kept to look into.
const registry = new Map<string, { ranges: Range[] }>();
class FakeHighlight {
  priority = 0;
  ranges: Range[] = [];
  add(r: Range) {
    this.ranges.push(r);
  }
}

let root: Root | undefined;
let host: HTMLElement | undefined;

beforeEach(() => {
  lang.locale = "ko";
  registry.clear();
  vi.stubGlobal("Highlight", FakeHighlight);
  vi.stubGlobal("CSS", { ...(globalThis.CSS ?? {}), highlights: registry });
  Object.defineProperty(HTMLElement.prototype, "offsetTop", {
    configurable: true,
    get(this: HTMLElement) {
      const n = Number(this.getAttribute("data-line"));
      return n ? (n - 1) * 20 : 0;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 20 });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 100 });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

async function open(text: string) {
  disk.text = text;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root!.render(
      <FileView files={[{ path: "/tmp/qab/a.ts" }]} at={0} onPick={() => {}} onCloseTab={() => {}} onClose={() => {}} />,
    );
  });
  // The text, then its colors.
  await act(async () => {});
  await act(async () => {});
}

const pane = () => host!.querySelector<HTMLElement>(".file-view")!;
const field = () => host!.querySelector<HTMLInputElement>(".file-find-input");
const count = () => host!.querySelector(".file-find-count")?.textContent;
/** The line the hit the reader is on is in, by its mark. */
const nowLine = () =>
  registry.get("crew-find-now")?.ranges[0]?.startContainer.parentElement?.closest(".file-row")?.getAttribute("data-line");
const marked = (name: string) => (registry.get(name)?.ranges ?? []).map((r) => r.toString());

function key(el: Element, init: KeyboardEventInit) {
  const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  act(() => {
    el.dispatchEvent(e);
  });
  return e;
}

function type(value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  act(() => {
    set.call(field()!, value);
    field()!.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

// Twenty lines; "needle" on lines 3, 10 and 18, in three cases.
const TEXT = Array.from({ length: 20 }, (_, i) =>
  i === 2 ? "let needle = 1;" : i === 9 ? "  NEEDLE();" : i === 17 ? "// Needle and needles" : `line ${i + 1}`,
).join("\n");

describe("find in the file panel", () => {
  it("opens on ⌘F in the panel, marks every hit across the colored spans, and counts them", async () => {
    await open(TEXT);
    expect(host!.querySelectorAll(".file-src span").length).toBeGreaterThan(0);
    expect(field()).toBeNull();
    const e = key(pane(), { key: "f", metaKey: true });
    expect(e.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(field());
    type("needle");
    expect(count()).toBe("1/4");
    expect(marked("crew-find-now")).toEqual(["needle"]);
    // Only the hits near the screen are marked (the panel shows five lines here)…
    expect(marked("crew-find")).toEqual(["needle", "NEEDLE"]);
    // …and the rest as it scrolls to them.
    const body = host!.querySelector<HTMLElement>(".file-body")!;
    body.scrollTop = 300;
    await act(async () => {
      body.dispatchEvent(new Event("scroll"));
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(marked("crew-find")).toEqual(["Needle", "needle"]);
    expect(nowLine()).toBe("3");
  });

  it("steps with Enter, ⇧Enter, ⌘G and ⌘⇧G, round the ends, and brings the hit into view", async () => {
    await open(TEXT);
    key(pane(), { key: "f", metaKey: true });
    type("needle");
    key(field()!, { key: "Enter" });
    expect(count()).toBe("2/4");
    expect(nowLine()).toBe("10");
    // Line 10 sits below the 100px the panel shows: it is scrolled to the middle.
    expect(host!.querySelector<HTMLElement>(".file-body")!.scrollTop).toBe(9 * 20 - 50 + 10);
    key(field()!, { key: "g", metaKey: true });
    expect(count()).toBe("3/4");
    key(field()!, { key: "G", metaKey: true, shiftKey: true });
    expect(count()).toBe("2/4");
    key(field()!, { key: "Enter", shiftKey: true });
    key(field()!, { key: "Enter", shiftKey: true });
    expect(count()).toBe("4/4");
    key(field()!, { key: "Enter" });
    expect(count()).toBe("1/4");
    // ⌘G works with the focus on the code too.
    key(pane(), { key: "g", metaKey: true });
    expect(count()).toBe("2/4");
  });

  it("tells capitals apart when asked", async () => {
    await open(TEXT);
    key(pane(), { key: "f", metaKey: true });
    type("Needle");
    expect(count()).toBe("1/4");
    const toggle = host!.querySelector<HTMLButtonElement>('.file-find-btn[aria-pressed]')!;
    expect(toggle.getAttribute("aria-label")).toBe("대소문자 구분");
    act(() => toggle.click());
    expect(toggle.getAttribute("aria-pressed")).toBe("true");
    expect(count()).toBe("1/1");
    expect(nowLine()).toBe("18");
  });

  it("says when there is nothing, with nowhere to step", async () => {
    await open(TEXT);
    key(pane(), { key: "f", metaKey: true });
    type("haystack");
    expect(count()).toBe("없음");
    const steps = [...host!.querySelectorAll<HTMLButtonElement>(".file-find-btn")].filter((b) => !b.hasAttribute("aria-pressed"));
    expect(steps.slice(0, 2).every((b) => b.disabled)).toBe(true);
    expect(registry.size).toBe(0);
  });

  it("closes on Esc, the marks with it, and gives the next Esc back to the app", async () => {
    await open(TEXT);
    key(pane(), { key: "f", metaKey: true });
    type("needle");
    expect(registry.size).toBe(2);
    const esc = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    Object.defineProperty(esc, "target", { value: field() });
    expect(fileViewTakesKey(esc)).toBe(true);
    key(field()!, { key: "Escape" });
    expect(field()).toBeNull();
    expect(registry.size).toBe(0);
    expect(document.activeElement).toBe(pane());
    const again = new KeyboardEvent("keydown", { key: "Escape", bubbles: true });
    Object.defineProperty(again, "target", { value: pane() });
    expect(fileViewTakesKey(again)).toBe(false);
  });

  it("tints the line of the hit where the WebView has no CSS highlights", async () => {
    vi.stubGlobal("CSS", {});
    await open(TEXT);
    key(pane(), { key: "f", metaKey: true });
    type("needle");
    expect(host!.querySelector(".file-row.is-found")?.getAttribute("data-line")).toBe("3");
    key(field()!, { key: "Enter" });
    expect([...host!.querySelectorAll(".file-row.is-found")].map((r) => r.getAttribute("data-line"))).toEqual(["10"]);
    key(field()!, { key: "Escape" });
    expect(host!.querySelector(".file-row.is-found")).toBeNull();
  });

  it("opens from the head's button where there is no ⌘F, in both languages", async () => {
    lang.locale = "en";
    await open(TEXT);
    const button = host!.querySelector<HTMLButtonElement>('.head-action[aria-label="Find"]')!;
    expect(button.getAttribute("aria-pressed")).toBe("false");
    act(() => button.click());
    expect(field()?.getAttribute("aria-label")).toBe("Text to find in the file");
    type("needle");
    expect(host!.querySelector(".file-find-count")?.getAttribute("aria-label")).toBe("1 of 4");
    act(() => button.click());
    expect(field()).toBeNull();
  });
});

describe("fileViewTakesKey", () => {
  it("leaves ⌘F in the composer to the app's search, and ⌘G to the island while find is shut", async () => {
    await open(TEXT);
    const composer = document.createElement("textarea");
    document.body.appendChild(composer);
    const at = (target: Element, init: KeyboardEventInit) => {
      const e = new KeyboardEvent("keydown", init);
      Object.defineProperty(e, "target", { value: target });
      return fileViewTakesKey(e);
    };
    expect(at(composer, { key: "f", metaKey: true })).toBe(false);
    expect(at(pane(), { key: "f", metaKey: true })).toBe(true);
    // Focus on nothing, with the panel open: the panel.
    expect(at(document.body, { key: "f", metaKey: true })).toBe(true);
    expect(at(pane(), { key: "g", metaKey: true })).toBe(false);
    expect(at(pane(), { key: "k", metaKey: true })).toBe(false);
  });
});
