/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { escapeLayerOpen } from "../escapeLayer";
import { translate } from "../i18n";
import type { ReplyHead } from "../reply";
import type { AgentInfo } from "../types";
import { ReplyQuotes } from "./ReplyQuotes";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../clipboard", () => ({ writeClipboardImage: vi.fn(), canWriteClipboardImage: () => false }));
vi.mock("../transport", () => {
  const fileSrc = (path: string) => `asset://localhost${encodeURI(path)}`;
  return { fileSrc, knownFileSrc: fileSrc };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const agents = ["a", "b"].map((id) => ({ id, name: id }) as AgentInfo);
const said = (n: number, from = "a"): ReplyHead => ({ id: `${n}`, from, snippet: `말 ${n}` });
const picture: ReplyHead = { id: "pic-1", from: "picture", snippet: "/Users/me/a.png" };
const jumped: string[] = [];
let root: Root;
let host: HTMLDivElement;

function show(replies: ReplyHead[]) {
  act(() => root.render(<ReplyQuotes replies={replies} agents={agents} whoOf={(from) => from} onJump={(id) => jumped.push(id)} />));
}

beforeEach(() => {
  vi.useFakeTimers();
  jumped.length = 0;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.useRealTimers();
});

const more = () => host.querySelector<HTMLButtonElement>(".reply-quotes-more");
const list = () => host.querySelector<HTMLElement>(".reply-quotes-list:not([hidden])");
function openList() {
  act(() => more()!.click());
  act(() => void vi.runAllTimers());
}
function escape() {
  const seen = vi.fn();
  document.body.addEventListener("keydown", seen);
  act(() => void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
  document.body.removeEventListener("keydown", seen);
  return seen;
}

describe("the quotes a sent message opens with", () => {
  it("shows three and counts the rest", () => {
    show([said(1), said(2), said(3), said(4), said(5)]);
    expect(host.querySelectorAll(".reply-quotes-row > .reply-quote")).toHaveLength(3);
    expect(more()!.querySelector(".is-wide")?.textContent).toBe("+2");
    expect(more()!.querySelector(".is-narrow")?.textContent).toBe("+3");
    expect(more()!.getAttribute("aria-label")).toBe("인용 5개 모두 보기");
  });

  it("counts a third one only where the chat is narrow, and nothing for two", () => {
    show([said(1), said(2), said(3)]);
    expect(more()!.classList.contains("is-narrow-only")).toBe(true);
    show([said(1), said(2)]);
    expect(more()).toBeNull();
  });

  it("lists every quote with its name, and goes to the one pressed", () => {
    show([said(1), said(2), said(3), said(4, "b"), said(5, "b")]);
    openList();
    expect([...list()!.querySelectorAll(".reply-quote-who")].map((el) => el.textContent)).toEqual(["a", "a", "a", "b", "b"]);
    act(() => list()!.querySelectorAll<HTMLButtonElement>(".reply-quote")[4].click());
    expect(jumped).toEqual(["5"]);
    expect(list()).toBeNull();
  });

  it("closes on Escape alone, before anything behind it hears the key", () => {
    show([said(1), said(2), said(3), said(4)]);
    openList();
    expect(escapeLayerOpen(document)).toBe(true);
    expect(escape()).not.toHaveBeenCalled();
    expect(list()).toBeNull();
    expect(escapeLayerOpen(document)).toBe(false);
    expect(escape()).toHaveBeenCalled();
  });

  it("closes on a press outside", () => {
    show([said(1), said(2), said(3), said(4)]);
    openList();
    act(() => void document.body.dispatchEvent(new Event("pointerdown", { bubbles: true })));
    expect(list()).toBeNull();
  });

  it("keeps a picture opened from the list after the list is put away", () => {
    show([said(1), said(2), said(3), picture]);
    openList();
    act(() => list()!.querySelector<HTMLButtonElement>(".is-picture")!.click());
    expect(list()).toBeNull();
    expect(document.querySelector(".img-preview img")?.getAttribute("src")).toBe("asset://localhost/Users/me/a.png");
    act(() => document.querySelector<HTMLElement>(".img-preview .close-btn")!.click());
    expect(document.querySelector(".img-preview")).toBeNull();
    expect(host.querySelector(".reply-quotes-list")).toBeNull();
  });
});
