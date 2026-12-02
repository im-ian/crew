/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ArchivePane } from "./ArchivePane";

const { openPath } = vi.hoisted(() => ({ openPath: vi.fn(async (_path: string) => undefined) }));

vi.mock("../api", () => ({
  api: {
    archivePins: async () => [],
    setArchivePin: async () => [],
    githubStates: async () => ({}),
    fileStates: async () => ({}),
    openPath: (path: string) => openPath(path),
    openUrl: async () => undefined,
    getMessages: async () => [],
  },
}));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(node);
  });
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  openPath.mockClear();
});

const click = (el: Element) => {
  act(() => {
    el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
};

const doubleClick = (el: Element) => {
  act(() => {
    el.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  });
};

const button = (label: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === label);

const now = Date.now();
const agent = { id: "bot-a", name: "봇" } as AgentInfo;
const messages: ChatMessage[] = [
  {
    id: "m1",
    role: "user",
    from: "user",
    text: "![한 장](/tmp/a.png)\n![두 장](/tmp/b.png)",
    ts: now,
  },
  {
    id: "m2",
    role: "user",
    from: "user",
    text: "[clip](/tmp/clip.mp4)",
    ts: now,
  },
  {
    id: "m3",
    role: "assistant",
    from: "bot-a",
    text: "메모는 `/tmp/notes.md`",
    ts: now,
  },
];

function pane() {
  return (
    <ArchivePane open agent={agent} agents={[agent]} groups={[]} messages={messages} onJump={() => {}} />
  );
}

const row = (name: string) =>
  [...document.querySelectorAll(".archive-item")].find((el) => el.textContent?.includes(name));

describe("the archive opens pictures in Crew's preview", () => {
  it("opens the image grid on a double click, and steps across the pictures", async () => {
    await mount(pane());
    const tab = button("이미지 2");
    if (!tab) throw new Error("no image tab");
    click(tab);
    const shots = [...document.querySelectorAll(".archive-shot")];
    if (shots.length !== 2) throw new Error("no shots");
    doubleClick(shots[0]);
    const preview = () => document.querySelector(".img-preview");
    expect(preview()?.querySelector("img")?.getAttribute("src")).toContain("a.png");
    expect(preview()?.textContent).toContain("1 / 2");
    expect(preview()?.querySelector("[aria-label='왼쪽으로 돌리기']")).not.toBeNull();
    expect(preview()?.querySelector("[aria-label='클립보드에 복사']")).not.toBeNull();
    expect((preview()?.querySelector("[aria-label='창에 맞추기']") as HTMLButtonElement | null)?.disabled).toBe(true);
    click(shots[1]);
    expect(preview()?.querySelector("img")?.getAttribute("src")).toContain("b.png");
    expect(openPath).not.toHaveBeenCalled();
    const turn = preview()?.querySelector("[aria-label='왼쪽으로 돌리기']");
    if (!turn) throw new Error("no rotate button");
    click(turn);
    expect(preview()?.querySelector("img")?.style.transform).toContain("rotate(270deg)");
    const out = preview()?.querySelector("[aria-label='외부 프로그램으로 보기']");
    if (!out) throw new Error("no external button");
    click(out);
    expect(openPath).toHaveBeenCalledWith("/tmp/b.png");
  });

  it("opens a clip from the file list the same way, and still hands a document to its app", async () => {
    await mount(pane());
    const tab = button("파일 4");
    if (!tab) throw new Error("no file tab");
    click(tab);
    const clip = row("clip.mp4");
    if (!clip) throw new Error("no clip");
    doubleClick(clip);
    expect(document.querySelector(".img-preview video")?.getAttribute("src")).toContain("clip.mp4");
    expect(document.querySelector("[aria-label='클립보드에 복사']")).toBeNull();
    expect(openPath).not.toHaveBeenCalled();
    const notes = row("notes.md");
    const open = notes?.querySelector(".archive-open");
    if (!open) throw new Error("no open button");
    click(open);
    expect(openPath).toHaveBeenCalledWith("/tmp/notes.md");
  });
});
