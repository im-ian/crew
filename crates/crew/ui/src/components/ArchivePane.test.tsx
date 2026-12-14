/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ArchivePane } from "./ArchivePane";

const { openPath, missing } = vi.hoisted(() => ({
  openPath: vi.fn(async (_path: string) => undefined),
  missing: new Set<string>(),
}));

vi.mock("../api", () => ({
  api: {
    archivePins: async () => [],
    setArchivePin: async () => [],
    githubStates: async () => ({}),
    fileStates: async (paths: string[]) =>
      Object.fromEntries(paths.map((p) => [p, missing.has(p) ? "missing" : "exists"])),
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
  missing.clear();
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
    expect(preview()?.querySelector(".img-preview-frame")?.getAttribute("style")).toContain("rotate(270deg)");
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

  it("gives the time a column of its own beside the buttons, off the text's lines", async () => {
    await mount(pane());
    click(button("파일 4")!);
    const notes = row("notes.md")!;
    expect(notes.querySelector(":scope > .archive-when + .archive-actions")).not.toBeNull();
  });
});

describe("a file that is gone from the archive", () => {
  it("shows an icon instead of the words, which stay as its name", async () => {
    missing.add("/tmp/a.png");
    missing.add("/tmp/notes.md");
    await mount(pane());
    const tab = (name: string) => {
      const found = button(name);
      if (!found) throw new Error(`no ${name} tab`);
      click(found);
    };

    tab("이미지 2");
    const [gone, kept] = ["a.png", "b.png"].map((name) =>
      [...document.querySelectorAll(".archive-shot")].find((el) => el.textContent?.includes(name))!,
    );
    expect(gone.textContent).toBe("a.png");
    expect(gone.querySelector(".archive-shot-gone svg")).not.toBeNull();
    expect(gone.getAttribute("aria-label")).toBe("a.png · 없어졌어요");
    expect(gone.getAttribute("title")).toBe("없어졌어요\n/tmp/a.png");
    expect(kept.querySelector(".archive-shot-gone")).toBeNull();
    expect(kept.getAttribute("aria-label")).toBe("b.png");

    tab("파일 4");
    const notes = row("notes.md")!;
    expect(notes.textContent).not.toContain("없어졌어요");
    expect(notes.querySelector(".archive-icon")?.getAttribute("aria-label")).toBe("없어졌어요");
    expect(notes.querySelector(".archive-icon")?.getAttribute("title")).toBe("없어졌어요");
    expect(row("clip.mp4")?.querySelector(".archive-icon")?.hasAttribute("aria-label")).toBe(false);
  });
});
