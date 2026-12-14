/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, Skill } from "../types";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  const skills: Skill[] = [
    { name: "인사하기", body: "안녕이라고 해" },
    { name: "weekly", body: "recap" },
  ];
  // The daemon keeps a skill to its bots; this stands in for it.
  const theirs: Skill[] = [{ name: "review", body: "look", about: "diff를 읽고 문제만 말해요" }];
  return { ...real, api: { ...real.api, listSkills: vi.fn(async (bot?: string) => (bot === "b" ? theirs : skills)) } };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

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

function show(bot: string) {
  act(() =>
    root?.render(
      <Composer agents={bots} selected={bot} selectedKind="agent" placeholder="메시지" onSend={vi.fn(async () => true)} />,
    ),
  );
}

function composer() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  show("a");
  return document.querySelector<HTMLElement>(".composer-input")!;
}

function caret(node: Node, offset: number) {
  const range = document.createRange();
  range.setStart(node, offset);
  range.collapse(true);
  const sel = window.getSelection()!;
  sel.removeAllRanges();
  sel.addRange(range);
}

/** `text` in the field with the caret at its end, as typing leaves it. */
async function type(box: HTMLElement, text: string) {
  await act(async () => {
    box.focus();
    box.textContent = text;
    if (box.firstChild) caret(box.firstChild, text.length);
    else caret(box, 0);
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function key(box: HTMLElement, name: string) {
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));
  });
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keyup", { key: name, bubbles: true }));
  });
}

const listed = () => [...document.querySelectorAll(".mention-menu .mention-name")].map((n) => n.textContent);

describe("the / list", () => {
  it("goes when the slash is deleted", async () => {
    const box = composer();
    await type(box, "/");
    expect(listed()).toEqual(["/인사하기", "/weekly"]);
    await type(box, "");
    expect(listed()).toEqual([]);
  });

  it("goes when the caret leaves the word after the slash, and comes back with it", async () => {
    const box = composer();
    await type(box, "go /we");
    expect(listed()).toEqual(["/weekly"]);
    await act(async () => caret(box.firstChild!, 1));
    await key(box, "ArrowLeft");
    expect(listed()).toEqual([]);
    await act(async () => caret(box.firstChild!, 6));
    await key(box, "ArrowRight");
    expect(listed()).toEqual(["/weekly"]);
  });

  it("goes when the field loses the caret", async () => {
    const box = composer();
    await type(box, "/");
    await act(async () => box.blur());
    expect(listed()).toEqual([]);
  });

  it("stays shut after Escape", async () => {
    const box = composer();
    await type(box, "/");
    await key(box, "Escape");
    expect(listed()).toEqual([]);
  });
});

describe("the / list of a bot", () => {
  it("offers only that bot's skills, with what each is for", async () => {
    const box = composer();
    await type(box, "/");
    expect(listed()).toEqual(["/인사하기", "/weekly"]);
    expect(document.querySelector(".skill-about")).toBeNull();
    await type(box, "");
    show("b");
    await type(box, "/");
    expect(listed()).toEqual(["/review"]);
    expect(document.querySelector(".skill-about")?.textContent).toBe("diff를 읽고 문제만 말해요");
  });
});
