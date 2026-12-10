/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";
import { clearLeftovers } from "./mentionEditor";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  return { ...real, api: { ...real.api, saveUpload: vi.fn(async (name: string) => `/tmp/up/${name}`) } };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function device(phone: boolean) {
  window.matchMedia = ((q: string) => ({
    matches: q.includes("hover: none") || q.includes("max-width") ? phone : false,
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as never;
}

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

function composer() {
  mount(<Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={vi.fn(async () => true)} />);
  return document.querySelector<HTMLElement>(".composer-input")!;
}

function input(box: HTMLElement, html: string) {
  act(() => {
    box.innerHTML = html;
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function paste(box: HTMLElement, file: File) {
  const ev = new Event("paste", { bubbles: true, cancelable: true });
  Object.defineProperty(ev, "clipboardData", { value: { files: [file], getData: () => "" } });
  await act(async () => {
    box.dispatchEvent(ev);
  });
  // The upload reads the file first; wait for its chip.
  for (let i = 0; i < 50 && !document.querySelector(".attach-remove"); i++) {
    await act(async () => {
      await new Promise((r) => setTimeout(r, 5));
    });
  }
  expect(document.querySelector(".attach-remove")).not.toBeNull();
}

describe("clearLeftovers", () => {
  it("empties what WebKit leaves in a field with nothing typed", () => {
    for (const html of ["<br>", "<div><br></div>", "<div><br></div><div><br></div>", "​", "<span></span>"]) {
      const el = document.createElement("div");
      el.innerHTML = html;
      expect(clearLeftovers(el), html).toBe(true);
      expect(el.childNodes.length, html).toBe(0);
    }
  });

  it("keeps typed text, spaces and chips, and leaves an empty field alone", () => {
    for (const html of ["a<br>", "  ", "&nbsp;", '<span data-mention="a">@a</span>', "<img>"]) {
      const el = document.createElement("div");
      el.innerHTML = html;
      expect(clearLeftovers(el), html).toBe(false);
    }
    expect(clearLeftovers(document.createElement("div"))).toBe(false);
  });
});

describe.each([
  ["desktop", false],
  ["phone", true],
])("an emptied composer on a %s", (_name, phone) => {
  beforeEach(() => device(phone));

  it("is one empty line again after typing and deleting", () => {
    const box = composer();
    input(box, "안녕");
    expect(box.classList.contains("is-empty")).toBe(false);
    input(box, "<br>");
    expect(box.childNodes.length).toBe(0);
    expect(box.classList.contains("is-empty")).toBe(true);
  });

  it.each([
    ["a picture", new File([new Uint8Array([137, 80, 78, 71])], "shot.png", { type: "image/png" })],
    ["a file", new File(["x"], "notes.txt", { type: "text/plain" })],
  ])("is one empty line again after %s is attached and removed", async (_what, file) => {
    const box = composer();
    await paste(box, file);
    expect(document.querySelector(".composer-box")?.classList.contains("has-attach")).toBe(true);
    // What the webview leaves in the field around a paste or a drop.
    act(() => {
      box.innerHTML = "<div><br></div>";
    });
    await act(async () => {
      document.querySelector<HTMLElement>(".attach-remove")!.click();
    });
    expect(document.querySelector(".composer-box")?.classList.contains("has-attach")).toBe(false);
    expect(box.childNodes.length).toBe(0);
    expect(box.classList.contains("is-empty")).toBe(true);
  });

  it("keeps a draft's spaces and text when an attachment goes", async () => {
    const box = composer();
    await paste(box, new File(["x"], "notes.txt", { type: "text/plain" }));
    input(box, "메모");
    await act(async () => {
      document.querySelector<HTMLElement>(".attach-remove")!.click();
    });
    expect(box.textContent).toBe("메모");
    expect(box.classList.contains("is-empty")).toBe(false);
  });
});
