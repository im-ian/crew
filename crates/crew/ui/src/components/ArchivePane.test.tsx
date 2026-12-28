/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ArchiveAsk, ArchiveItem, ArchiveKind, ArchivePage } from "../archive";
import type { AgentInfo } from "../types";
import { ArchivePane } from "./ArchivePane";

const { openPath, missing, index, dropped, asks, answer, dropArchive } = vi.hoisted(() => {
  const dropped = new Set<string>();
  return {
    openPath: vi.fn(async (_path: string) => undefined),
    missing: new Set<string>(),
    /** The daemon's index, as `archive_items` pages it. */
    index: [] as ArchiveItem[],
    dropped,
    asks: [] as ArchiveAsk[],
    /** What the daemon does with an ask before it answers: fail, or wait. */
    answer: { before: async (_ask: ArchiveAsk): Promise<void> => {} },
    dropArchive: vi.fn(async (_agent: string, keys: string[]) => {
      keys.forEach((k) => dropped.add(k));
      return [...dropped];
    }),
  };
});

vi.mock("../api", () => ({
  api: {
    archivePins: async () => [],
    setArchivePin: async () => [],
    dropArchive: (agent: string, keys: string[]) => dropArchive(agent, keys),
    githubStates: async () => ({}),
    fileStates: async (paths: string[]) =>
      Object.fromEntries(paths.map((p) => [p, missing.has(p) ? "missing" : "exists"])),
    openPath: (path: string) => openPath(path),
    openUrl: async () => undefined,
    archiveItems: async (ask: ArchiveAsk): Promise<ArchivePage> => {
      asks.push(ask);
      await answer.before(ask);
      const all = index.filter((i) => !dropped.has(i.key));
      const files = all.filter((i) => i.section === "files");
      const counts = { links: all.length - files.length, files: files.length, images: files.filter((i) => i.kind === "image").length };
      const tab =
        ask.tab === "gone"
          ? files.filter((i) => missing.has(i.key))
          : all.filter((i) => (ask.tab === "links" ? i.section === "links" : ask.tab === "files" ? i.section === "files" : i.kind === "image"));
      const found = tab.filter((i) => i.title.includes(ask.query)).sort((a, b) => b.ts - a.ts);
      const from = ask.after ? found.findIndex((i) => i.key === ask.after!.key) + 1 : 0;
      const items = ask.tab === "gone" ? found : found.slice(from, from + ask.limit);
      const last = items[items.length - 1];
      const next = ask.tab !== "gone" && from + ask.limit < found.length ? { ts: last.ts, key: last.key } : null;
      return { items, pinned: [], counts, next };
    },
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
  dropArchive.mockClear();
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
const file = (path: string, kind: ArchiveKind, ts = now): ArchiveItem => ({
  key: path,
  section: "files",
  kind,
  title: path.split("/").pop()!,
  where: "/tmp",
  path,
  from: "named",
  ts,
  msgId: "m1",
  agent: "bot-a",
});

beforeEach(() => {
  index.length = 0;
  index.push(file("/tmp/a.png", "image"), file("/tmp/b.png", "image"), file("/tmp/clip.mp4", "file"), file("/tmp/notes.md", "text"));
  dropped.clear();
  asks.length = 0;
  answer.before = async () => {};
  (window as unknown as { __TAURI_INTERNALS__: { convertFileSrc: (path: string) => string } }).__TAURI_INTERNALS__ = {
    convertFileSrc: (path: string) => `asset://localhost${path}`,
  };
});

function pane() {
  return <ArchivePane open agent={agent} agents={[agent]} groups={[]} messages={null} onJump={() => {}} />;
}

/** A tab asks the daemon for its rows: let them come in. */
const show = async (tab: Element | undefined) => {
  if (!tab) throw new Error("no tab");
  click(tab);
  await act(async () => {});
};

const row = (name: string) =>
  [...document.querySelectorAll(".archive-item")].find((el) => el.textContent?.includes(name));

describe("the archive opens pictures in Crew's preview", () => {
  it("keeps a stored path whose name really contains %20", async () => {
    index.push(file("/tmp/a%20b.png", "image", now + 1));
    await mount(pane());
    await show(button("이미지 3"));
    const img = [...document.querySelectorAll(".archive-shot img")].find((el) => el.getAttribute("src")?.includes("%20"));
    expect(img?.getAttribute("src")).toBe("asset://localhost/tmp/a%20b.png");
    const shot = [...document.querySelectorAll(".archive-shot")].find((el) => el.textContent?.includes("a%20b.png"));
    if (!shot) throw new Error("no percent shot");
    doubleClick(shot);
    expect(document.querySelector(".img-preview img")?.getAttribute("src")).toBe("asset://localhost/tmp/a%20b.png");
  });

  it("opens the image grid on a double click, and steps across the pictures", async () => {
    await mount(pane());
    await show(button("이미지 2"));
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
    await show(button("파일 4"));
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
    await show(button("파일 4"));
    const notes = row("notes.md")!;
    expect(notes.querySelector(":scope > .archive-when + .archive-actions")).not.toBeNull();
  });
});

describe("a file that is gone from the archive", () => {
  it("shows an icon instead of the words, which stay as its name", async () => {
    missing.add("/tmp/a.png");
    missing.add("/tmp/notes.md");
    await mount(pane());
    await show(button("이미지 2"));
    const [gone, kept] = ["a.png", "b.png"].map((name) =>
      [...document.querySelectorAll(".archive-shot")].find((el) => el.textContent?.includes(name))!,
    );
    expect(gone.textContent).toBe("a.png");
    expect(gone.querySelector(".archive-shot-gone svg")).not.toBeNull();
    expect(gone.getAttribute("aria-label")).toBe("a.png · 파일 없음");
    expect(gone.getAttribute("title")).toBe("파일 없음\n/tmp/a.png");
    expect(kept.querySelector(".archive-shot-gone")).toBeNull();
    expect(kept.getAttribute("aria-label")).toBe("b.png");

    await show(button("파일 4"));
    const notes = row("notes.md")!;
    expect(notes.textContent).not.toContain("파일 없음");
    expect(notes.querySelector(".archive-icon")?.getAttribute("aria-label")).toBe("파일 없음");
    expect(notes.querySelector(".archive-icon")?.getAttribute("title")).toBe("파일 없음");
    expect(row("clip.mp4")?.querySelector(".archive-icon")?.hasAttribute("aria-label")).toBe(false);
  });

  it("offers one clear of every gone file on each tab, and drops them only after confirm", async () => {
    missing.add("/tmp/a.png");
    missing.add("/tmp/notes.md");
    await mount(pane());
    const label = "없는 파일 2개 지우기";
    const drop = () => document.querySelector<HTMLButtonElement>(".archive-drop");
    expect(drop()?.getAttribute("title")).toBe(label);
    expect(drop()?.getAttribute("aria-label")).toBe(label);
    expect(drop()?.textContent?.trim()).toBe("");
    expect(drop()?.closest(".archive-tools")?.querySelector(".archive-search")).not.toBeNull();
    expect(document.querySelector(".dialog")).toBeNull();

    await show(button("이미지 2"));
    expect(drop()?.getAttribute("title")).toBe(label);
    await show(button("파일 4"));
    expect(drop()?.getAttribute("title")).toBe(label);
    expect(row("notes.md")).not.toBeUndefined();

    const search = document.querySelector("input[type='search']") as HTMLInputElement;
    search.value = "없는 이름";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    await act(async () => {});
    expect(drop()?.getAttribute("title")).toBe(label);

    click(drop()!);
    const dialog = () => document.querySelector(".dialog");
    expect(dialog()?.textContent).toContain("파일이 제거된 항목 2개를 보관함에서 지울까요?");
    expect(dialog()?.textContent).toContain("제거된 보관함 목록은 복구할 수 없어요.");
    click(dialog()!.querySelector(".ghost")!);
    expect(document.querySelector(".dialog")).toBeNull();
    expect(row("notes.md")).not.toBeUndefined();
    expect(dropArchive).not.toHaveBeenCalled();

    click(drop()!);
    await act(async () => {
      document.querySelector(".dialog .danger")!.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });
    expect(dropArchive).toHaveBeenCalledTimes(1);
    expect(dropArchive.mock.calls[0][0]).toBe("bot-a");
    expect([...(dropArchive.mock.calls[0][1] as string[])].sort()).toEqual(["/tmp/a.png", "/tmp/notes.md"]);
    expect(row("notes.md")).toBeUndefined();
    expect(row("clip.mp4")).not.toBeUndefined();
    expect(drop()).toBeNull();
    await show(button("이미지 1"));
    const shots = [...document.querySelectorAll(".archive-shot")];
    expect(shots.map((el) => el.textContent)).toEqual(["b.png"]);
  });

  it("hides the clear when every file is still there", async () => {
    await mount(pane());
    expect(document.querySelector(".archive-drop")).toBeNull();
  });
});

// Drawing a hundred rows and more takes a while on a busy machine.
describe("the archive comes a page at a time", { timeout: 30_000 }, () => {
  let see: () => void = () => {};
  beforeEach(() => {
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        constructor(back: (seen: { isIntersecting: boolean }[]) => void) {
          see = () => back([{ isIntersecting: true }]);
        }
        observe() {}
        disconnect() {}
      },
    );
    index.length = 0;
    for (let i = 0; i < 130; i++) index.push(file(`/tmp/f${i}.md`, "text", now - i));
  });
  afterEach(() => vi.unstubAllGlobals());

  const rows = () => document.querySelectorAll(".archive-item").length;

  it("counts every entry, draws the first page, and asks for more at the end of the list", async () => {
    await mount(pane());
    await show(button("파일 130"));
    expect(rows()).toBe(60);
    await act(async () => see());
    expect(rows()).toBe(120);
    await act(async () => see());
    expect(rows()).toBe(130);
    expect(document.querySelector(".archive-more")).toBeNull();
  });

  it("says a page did not load under the rows it has, and asks for that page again", async () => {
    await mount(pane());
    await show(button("파일 130"));
    answer.before = async () => Promise.reject("broken");
    await act(async () => see());
    expect(rows()).toBe(60);
    expect(button("파일 130")).toBeTruthy();
    expect(document.querySelector("[role='alert']")?.textContent).toContain("보관함을 불러오지 못했어요.");
    answer.before = async () => {};
    await show(button("다시 시도"));
    expect(rows()).toBe(120);
    expect(document.querySelector("[role='alert']")).toBeNull();
  });

  it("asks the daemon to search all of it, not only the rows drawn", async () => {
    await mount(pane());
    await show(button("파일 130"));
    const search = document.querySelector("input[type='search']") as HTMLInputElement;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(search, "f129");
      search.dispatchEvent(new Event("input", { bubbles: true }));
      await new Promise((done) => setTimeout(done, 200));
    });
    expect(rows()).toBe(1);
    expect(asks.some((a) => a.query === "f129" && a.tab === "files")).toBe(true);
  });
});

describe("an archive that is not in yet", () => {
  const tabs = () => [...document.querySelectorAll("[role='tab']")].map((el) => el.textContent?.trim());

  it("says it could not be loaded, not that it holds nothing, and loads on a retry", async () => {
    answer.before = async () => Promise.reject("the daemon closed the connection");
    await mount(pane());
    expect(tabs()).toEqual(["링크", "파일", "이미지"]);
    const said = document.querySelector("[role='alert']");
    expect(said?.textContent).toContain("보관함을 불러오지 못했어요.");
    expect(document.body.textContent).not.toContain("아직 없어요");
    // Another tab asks again, and says the same.
    await show(button("파일"));
    expect(document.querySelectorAll("[role='alert']")).toHaveLength(1);

    answer.before = async () => {};
    await show(button("다시 시도"));
    expect(tabs()).toEqual(["링크 0", "파일 4", "이미지 2"]);
    expect(row("notes.md")).toBeTruthy();
    expect(document.querySelector("[role='alert']")).toBeNull();
  });

  it("shows no count and says it is loading while the daemon still reads the chat", async () => {
    let done = () => {};
    const wait = new Promise<void>((resolve) => (done = resolve));
    answer.before = () => wait;
    await mount(pane());
    expect(tabs()).toEqual(["링크", "파일", "이미지"]);
    expect(document.querySelector(".archive [role='status']")?.textContent).toBe("불러오는 중…");
    await act(async () => done());
    expect(tabs()).toEqual(["링크 0", "파일 4", "이미지 2"]);
    expect(document.querySelector(".archive [role='status']")).toBeNull();
    expect(document.body.textContent).toContain("링크가 아직 없어요.");
  });
});
