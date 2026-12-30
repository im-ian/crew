/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { translate } from "../i18n";
import { LocaleProvider } from "../LocaleContext";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("../LocaleContext", async () => {
  const real = await vi.importActual<typeof import("../LocaleContext")>("../LocaleContext");
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { ...real, useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.setConfig({ testTimeout: 30_000 });

class Quiet {
  observe() {}
  unobserve() {}
  disconnect() {}
}

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let asked: [string, Record<string, unknown>][] = [];
let marks: Record<string, string[]> = {};
let listFails = false;
let cards: string[] = [];
// The file names of the pictures bookmarked in one message of "impl".
let shots: string[] = [];
let thread: unknown[] = [];
let bots: [string, string][] = [];
let folders: [string, string[]][] = [];

const NOW = Date.now();
const rows = [
  { agent: "impl", id: "m1", mine: false, ts: NOW - 2000, at: 1, preview: "폭은 72px로 맞췄어요." },
  { agent: "rev", id: "r1", mine: true, ts: NOW - 1000, at: 2, preview: "@impl 머지해도 돼요." },
  { agent: "rev", id: "r2", mine: false, ts: NOW - 3 * 86_400_000, at: 3, preview: "", attachment: "file", name: "점검표.md" },
];

const person = (id: string, name: string) => ({
  id,
  name,
  status: "idle",
  cmd: ["claude"],
  headless: true,
  cwd: "/tmp",
  routines: [],
  last_ts: 1,
  preview: "",
  bookmarks: marks[id] ?? [],
  bookmarked_parts: [
    ...(cards.includes(id) ? [{ id: "c1", part: { kind: "card" } }] : []),
    ...(id === "impl" ? shots.map((n) => ({ id: "p1", part: { kind: "image", path: `/shots/${n}` } })) : []),
  ],
});

beforeEach(() => {
  asked = [];
  marks = { impl: ["m1"], rev: ["r1", "r2"] };
  listFails = false;
  thread = [];
  cards = [];
  shots = [];
  bots = [["impl", "구현"], ["rev", "리뷰어"]];
  folders = [["Crew", ["impl", "rev"]]];
  localStorage.clear();
  localStorage.setItem("crew.locale", "ko");
  localStorage.setItem("crew.last-chat", "impl");
  window.matchMedia = (() => ({
    matches: false,
    media: "",
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
  for (const name of ["ResizeObserver", "IntersectionObserver"]) {
    if (!(name in globalThis)) (globalThis as Record<string, unknown>)[name] = Quiet;
  }
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>;
      asked.push([cmd, a]);
      switch (cmd) {
        case "daemon_ping":
          return 1;
        case "list_agents":
          return bots.map(([id, name]) => person(id, name));
        case "list_groups":
          return folders.map(([name, ids]) => ({
            id: name,
            name,
            collapsed: false,
            items: ids.map((id) => `agent:${id}`),
          }));
        case "get_messages":
          return thread;
        case "get_messages_page":
          return { messages: thread, start: 0, total: thread.length };
        case "get_read_marks":
          return {};
        case "list_archived_groups":
        case "plan_usage":
        case "remote_list":
          return [];
        case "get_notify_prefs":
          return { enabled: false, leadOnly: false };
        case "bookmarks":
          if (listFails) return Promise.reject(new Error("daemon"));
          return [
            ...shots.map((name) => ({
              ...{ agent: "impl", id: "p1", mine: false, ts: NOW, at: 5, preview: "" },
              ...{ attachment: "image", name, path: `/shots/${name}` },
              ...{ part: { kind: "image", path: `/shots/${name}` } },
            })),
            ...rows.filter((r) => marks[r.agent]?.includes(r.id)),
            ...cards.map((agent) => ({
              ...{ agent, id: "c1", mine: false, ts: NOW, at: 4, preview: "" },
              ...{ card: "secret", part: { kind: "card" } },
            })),
          ];
        case "set_bookmark": {
          const agent = a.agent as string;
          const part = a.part as { kind: string; path: string } | undefined;
          if (part?.kind === "image") {
            shots = shots.filter((n) => `/shots/${n}` !== part.path);
            return null;
          }
          marks[agent] = (marks[agent] ?? []).filter((x) => x !== a.id);
          if (a.on) marks[agent].push(a.id as string);
          return null;
        }
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const settle = async (ms = 80) => act(async () => new Promise((done) => setTimeout(done, ms)));
const $ = <T extends Element = HTMLElement>(sel: string) => document.querySelector<T & HTMLElement>(sel)!;
const all = (sel: string) => [...document.querySelectorAll<HTMLElement>(sel)];
// As seen: a screen reader's copy with the group is not on screen.
const names = () => all(".bm-row .bm-name").map((e) => (e.querySelector("[aria-hidden]") ?? e).textContent);
const press = async (el: Element) => {
  await act(async () => (el as HTMLElement).click());
  await settle();
};
const key = async (el: Element, k: string) => {
  await act(async () => {
    el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  });
};
const type = async (input: HTMLInputElement, value: string) => {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
};

async function start() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root!.render(
      <LocaleProvider>
        <App />
      </LocaleProvider>,
    );
  });
  await settle(300);
}

const open = () => press($(".rail-bookmarks"));

describe("the bookmark list", () => {
  it("opens from the rail in the chat's place, newest message first", async () => {
    await start();
    expect($(".rail-bookmarks-count").textContent).toBe("3");
    await open();
    expect($("main").classList.contains("is-bookmarks")).toBe(true);
    expect($(".rail-bookmarks").getAttribute("aria-current")).toBe("page");
    expect(all(".rail-row.active")).toHaveLength(0);
    expect(names()).toEqual(["리뷰어", "구현", "리뷰어"]);
    expect(all(".bm-day-label").map((e) => e.textContent)).toEqual(["오늘", "이전"]);
    expect(all(".bm-row")[0].querySelector(".bm-me")?.textContent).toBe("나");
    expect(all(".bm-row")[1].querySelector(".bm-me")).toBeNull();
    expect(all(".bm-row")[2].textContent).toContain("점검표.md");
    expect(all(".bm-tabs button").map((b) => b.textContent)).toEqual(["모든 봇3", "리뷰어2", "구현1"]);
  });

  it("narrows by bot and words, and is left as it was after a jump", async () => {
    await start();
    await open();
    await press(all(".bm-tabs button")[1]);
    expect(names()).toEqual(["리뷰어", "리뷰어"]);
    await type($<HTMLInputElement>(".bm-search input"), "머지");
    expect(names()).toEqual(["리뷰어"]);
    await press($(".bm-open"));
    expect(document.querySelector(".bm-pane")).toBeNull();
    expect($("main").classList.contains("is-bookmarks")).toBe(false);
    await open();
    expect($<HTMLInputElement>(".bm-search input").value).toBe("머지");
    expect($(".bm-tabs button.on").textContent).toBe("리뷰어2");
    await type($<HTMLInputElement>(".bm-search input"), "없는 말");
    expect($(".bm-none").textContent).toBe("맞는 북마크가 없어요.");
    await type($<HTMLInputElement>(".bm-search input"), "");
    await press(all(".bm-tabs button")[0]);
    await type($<HTMLInputElement>(".bm-search input"), "구현");
    // The bot's name, and another bot's line that names it.
    expect(names()).toEqual(["리뷰어", "구현"]);
  });

  it("takes one off without opening it", async () => {
    await start();
    await open();
    await press(all(".bm-remove")[0]);
    expect(asked.filter(([c]) => c === "set_bookmark")).toEqual([
      ["set_bookmark", { agent: "rev", id: "r1", on: false }],
    ]);
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect($(".rail-bookmarks-count").textContent).toBe("2");
    expect(document.querySelector(".bm-pane")).not.toBeNull();
  });

  it("labels a card's line and takes off only that part", async () => {
    marks = {};
    cards = ["impl"];
    await start();
    await open();
    expect($(".bm-preview").textContent).toBe("시크릿 요청");
    await press($(".bm-remove"));
    expect(asked.find(([c]) => c === "set_bookmark")?.[1]).toEqual({
      agent: "impl",
      id: "c1",
      on: false,
      part: { kind: "card" },
    });
  });

  it("shows one message's pictures as one line and takes them all off", async () => {
    shots = ["a.png", "b.png", "c.png", "d.png", "e.png"];
    await start();
    expect($(".rail-bookmarks-count").textContent).toBe("4");
    await open();
    expect(all(".bm-row")).toHaveLength(4);
    expect(all(".bm-tabs button").map((b) => b.textContent)).toEqual(["모든 봇4", "구현2", "리뷰어2"]);
    expect(all(".bm-shot").map((b) => b.title)).toEqual(["a.png", "b.png", "c.png", "d.png"]);
    expect($(".bm-shot-more").textContent).toBe("+1");
    expect($(".bm-album .bm-attach-name").textContent).toBe("사진 5장");
    // A name past the pictures drawn still finds the line.
    await type($<HTMLInputElement>(".bm-search input"), "e.png");
    expect(all(".bm-row")).toHaveLength(1);
    await press($(".bm-remove"));
    expect(
      asked.filter(([c]) => c === "set_bookmark").map(([, a]) => (a.part as { path: string }).path),
    ).toEqual(["a", "b", "c", "d", "e"].map((n) => `/shots/${n}.png`));
    await type($<HTMLInputElement>(".bm-search input"), "");
    expect(all(".bm-row")).toHaveLength(3);
    expect($(".rail-bookmarks-count").textContent).toBe("3");
  });

  it("names a single picture by its file, and opens the chat from a picture of several", async () => {
    shots = ["a.png"];
    await start();
    await open();
    expect($(".bm-attach-name").textContent).toBe("a.png");
    expect(document.querySelector(".bm-album")).toBeNull();
    await press($(".rail-bookmarks"));
    shots = ["a.png", "b.png"];
    await settle(2600);
    await open();
    await press(all(".bm-shot")[1]);
    expect(document.querySelector(".bm-pane")).toBeNull();
  });

  it("goes from each picture of a line to that picture", async () => {
    shots = ["a.png", "b.png"];
    // Words between them, so each is drawn apart from the other.
    const text = "![](/shots/a.png)\n\n그리고\n\n![](/shots/b.png)";
    thread = [{ id: "p1", role: "assistant", from: "impl", text, ts: NOW }];
    await start();
    // Kept as each flash goes on: a busy machine can poll after it is gone.
    const flashed: string[] = [];
    const seen = new MutationObserver((changes) => {
      for (const { target } of changes) {
        const cell = target as HTMLElement;
        if (cell.dataset.shot && cell.classList.contains("flash")) flashed.push(JSON.parse(cell.dataset.shot)[0]);
      }
    });
    seen.observe(document.body, { subtree: true, attributeFilter: ["class"] });
    for (const at of [1, 0]) {
      flashed.length = 0;
      await open();
      await press(all(".bm-shot")[at]);
      await vi.waitFor(() => expect(flashed).not.toEqual([]), { timeout: 10_000, interval: 20 });
      expect([...new Set(flashed)]).toEqual([`/shots/${shots[at]}`]);
      // The first jump's clock would cut the next one on this message short.
      await vi.waitFor(() => expect(document.querySelector("[data-shot].flash")).toBeNull(), { timeout: 10_000 });
    }
    seen.disconnect();
  }, 30_000);

  it("follows a change made in another window", async () => {
    marks = { impl: ["m1"] };
    await start();
    await open();
    expect(names()).toEqual(["구현"]);
    marks = { impl: ["m1"], rev: ["r1"] };
    await settle(2600);
    expect(names()).toEqual(["리뷰어", "구현"]);
    expect($(".rail-bookmarks-count").textContent).toBe("2");
  });

  it("moves between rows with the arrows and leaves on Escape", async () => {
    await start();
    await open();
    const lines = all(".bm-open");
    lines[0].focus();
    await key(lines[0], "ArrowDown");
    expect(document.activeElement).toBe(lines[1]);
    await key(lines[1], "ArrowUp");
    expect(document.activeElement).toBe(lines[0]);
    await key(lines[0], "Escape");
    expect(document.querySelector(".bm-pane")).toBeNull();
  });

  it("closes when a bot is picked", async () => {
    await start();
    await open();
    await press(all(".rail-row")[0]);
    expect(document.querySelector(".bm-pane")).toBeNull();
  });

  it("counts what the list holds, not ids whose message is gone", async () => {
    marks = { impl: ["m1", "gone"] };
    await start();
    expect($(".rail-bookmarks-count").textContent).toBe("1");
  });

  it("shows no number and says so when there are none", async () => {
    marks = {};
    await start();
    expect(document.querySelector(".rail-bookmarks-count")).toBeNull();
    await open();
    expect($(".bm-empty-title").textContent).toBe("아직 북마크가 없어요.");
  });

  it("says a failed read, never that there are none", async () => {
    marks = {};
    listFails = true;
    await start();
    await open();
    expect($(".bm-failed").textContent).toContain("북마크를 불러오지 못했어요.");
    expect(document.querySelector(".bm-empty")).toBeNull();
    listFails = false;
    await press($(".bm-failed button"));
    expect(document.querySelector(".bm-failed")).toBeNull();
    expect(document.querySelector(".bm-empty")).not.toBeNull();
  });

  const tabNames = () => all(".bm-tabs button").map((b) => b.textContent);
  const spoken = () => all(".bm-tabs button").map((b) => b.getAttribute("aria-label"));

  it.each([
    ["in two groups", [["Crew", ["impl"]], ["Acorn", ["rev"]]], ["Acorn · 구현", "Crew · 구현"]],
    ["in one group", [["Crew", ["impl", "rev"]]], ["Crew · 구현 #2", "Crew · 구현 #1"]],
    ["one of them loose", [["Crew", ["impl"]]], ["구현", "Crew · 구현"]],
    ["both loose", [], ["구현 #2", "구현 #1"]],
  ] as [string, [string, string[]][], string[]][])("adds the group to bots of one name %s", async (_, groups, labels) => {
    // In one group the two read the same, so each also takes its sidebar number.
    bots = [["impl", "구현"], ["rev", "구현"]];
    folders = groups;
    await start();
    await open();
    // The number sits against the name on screen, with a space when read out.
    const seen = labels.map((label) => label.replace(" #", "#"));
    expect(tabNames()).toEqual(["모든 봇3", `${seen[0]}2`, `${seen[1]}1`]);
    expect(spoken()).toEqual([null, `${labels[0]} 2`, `${labels[1]} 1`]);
    expect(all(".bm-tabs .bm-tab-face")).toHaveLength(2);
    expect(all(".bm-row .bm-name").map((e) => e.title)).toEqual([labels[0], labels[1], labels[0]]);
    // The list's numbers are the sidebar's own.
    const marked = labels.filter((label) => label.includes(" #")).length;
    const inSidebar = all(".rail-row .name-ordinal").map((e) => e.textContent);
    expect(inSidebar.slice().sort()).toEqual(["#1", "#2"]);
    expect(all(".bm-tabs .name-ordinal").map((e) => e.textContent)).toEqual(marked ? ["#2", "#1"] : []);
  });

  it("keeps a lone name short, says its group to hover and readers, and finds by it", async () => {
    folders = [["Crew", ["impl"]], ["Acorn", ["rev"]]];
    await start();
    await open();
    expect(tabNames()).toEqual(["모든 봇3", "리뷰어2", "구현1"]);
    expect(spoken()).toEqual([null, "Acorn · 리뷰어 2", "Crew · 구현 1"]);
    const name = all(".bm-row .bm-name")[0];
    expect(name.title).toBe("Acorn · 리뷰어");
    expect(name.querySelector("[aria-hidden]")?.textContent).toBe("리뷰어");
    expect(name.querySelector(".sr-only")?.textContent).toBe("Acorn · 리뷰어");
    await type($<HTMLInputElement>(".bm-search input"), "acorn");
    expect(all(".bm-row")).toHaveLength(2);
  });
});
