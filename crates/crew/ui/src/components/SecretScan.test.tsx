/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { closeScan, resetScan, setSweepBackend, type SweepEvent, type SweepHit } from "../secretScan";
import type { AccountInfo, AgentInfo, SecretInfo } from "../types";
import { SecretScan } from "./SecretScan";
import { SecretSettings } from "./SecretSettings";

let locale: "ko" | "en" = "ko";
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate(locale, key, vars);
  return { useLocale: () => ({ locale, t }), useT: () => t };
});
vi.mock("../api", () => ({
  api: {
    secretList: async () => ({ secrets: [], accounts: [] }),
    siteIcon: async () => null,
  },
  errMsg: (e: unknown) => String(e),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const secret = (name: string, extra: Partial<SecretInfo> = {}): SecretInfo => ({
  name,
  scope: { kind: "all" },
  storage: "saved",
  keychain: false,
  domains: [],
  created_at: 1,
  short: false,
  ...extra,
});
const secrets = [secret("API_KEY"), secret("GITHUB_PW"), secret("PIN", { short: true })];
const accounts: AccountInfo[] = [
  {
    key: "all/GITHUB_PW",
    domains: ["github.com"],
    scope: { kind: "all" },
    keychain: false,
    user: "someone",
    user_name: "GITHUB_ID",
    pass_name: "GITHUB_PW",
  },
];
const agents = [{ id: "b1", name: "구현" } as AgentInfo];

const files: string[] = [];
const fileOf = (path: string) => (files.includes(path) ? files.indexOf(path) : files.push(path) - 1) + 1;

const hit = (id: string, path: string, count: number, kind: SweepHit["kind"] = "mask"): SweepHit => ({
  id: `all/${id}`,
  name: id,
  path,
  count,
  kind,
  // The daemon numbers each file of a search.
  file: fileOf(path),
});

/** A daemon the test speaks for: it keeps the listener of the last call. */
let send: (e: SweepEvent) => void;
let end: () => void;
let fail: (e: Error) => void;
const stream = (on: (e: SweepEvent) => void) =>
  new Promise<void>((resolve, reject) => {
    send = on;
    end = resolve;
    fail = reject;
  });
const daemon = {
  find: vi.fn(stream),
  mask: vi.fn((_t: number, _ids: string[], on: (e: SweepEvent) => void) => stream(on)),
  cancel: vi.fn(async () => {}),
  open: vi.fn(async (_t: number, _file: number) => {}),
};

let root: Root | undefined;
let host: HTMLDivElement;

async function mount(node = <SecretScan secrets={secrets} accounts={accounts} agents={agents} groups={[]} />) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root?.render(node));
}

beforeEach(() => {
  locale = "ko";
  resetScan();
  setSweepBackend(daemon);
  daemon.find.mockClear();
  daemon.mask.mockClear();
  daemon.cancel.mockClear();
  daemon.open.mockClear();
  files.length = 0;
});
afterEach(() => {
  act(() => root?.unmount());
  document.body.innerHTML = "";
  delete window.__CREW_WEB__;
});

const text = () => document.body.textContent ?? "";
const button = (label: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent === label || b.getAttribute("aria-label") === label);
const click = (el: Element | null | undefined) => {
  if (!(el instanceof HTMLElement)) throw new Error("nothing to press");
  return act(async () => el.click());
};
const say = (...events: SweepEvent[]) => act(async () => events.forEach((e) => send(e)));

const progress = (phase: "find" | "mask", done: number, total?: number): SweepEvent => ({
  type: "sweep_progress",
  phase,
  files_seen: done,
  files_done: done,
  skipped: 0,
  folder: "transcripts",
  files_total: total,
});
const found = (extra: Partial<Extract<SweepEvent, { type: "sweep_found" }>> = {}): SweepEvent => ({
  type: "sweep_found",
  ticket: 7,
  skipped: 0,
  ...extra,
});

async function search(hits: SweepHit[], last: SweepEvent = found(), before: SweepEvent[] = []) {
  await click(button("남은 값 찾기"));
  await say(progress("find", 1240, 1240), { type: "sweep_hits", hits }, ...before, last);
}

describe("secret values left in files", () => {
  it("shows progress and stops on cancel", async () => {
    await mount();
    await click(button("남은 값 찾기"));
    await say(progress("find", 5));
    // No total yet: no made-up one, and no bar to fill.
    expect(text()).toContain("파일 5개를 확인했어요.");
    expect(document.querySelector(".storage-bar i")).toBeNull();
    await say(progress("find", 412, 1240));
    expect(text()).toContain("파일 1,240개 중 412개를 확인했어요.");
    await click(button("취소"));
    expect(daemon.cancel).toHaveBeenCalled();
    expect(document.querySelector("[role=progressbar]")).toBeNull();
    // What the dropped search still says is not shown.
    await say({ type: "sweep_hits", hits: [hit("API_KEY", "transcripts/b1.jsonl", 3)] }, found());
    expect(text()).not.toContain("가릴 수 있는 곳");
  });

  it("masks only the picked secrets, after asking", async () => {
    await mount();
    await search([
      hit("API_KEY", "transcripts/b1.jsonl", 4),
      hit("API_KEY", "memory/b1.md", 1),
      hit("GITHUB_PW", "shared.md", 2),
    ]);
    expect(text()).toContain("시크릿 2개의 값이 7곳에 남아 있어요.");
    expect(text()).toContain("6자보다 짧은 시크릿 1개는 찾지 못해요.");
    // With several secrets each row starts shut.
    expect(text()).not.toContain("구현 · 대화 기록");
    await click(button("API_KEY 남은 곳 보기"));
    expect(text()).toContain("구현 · 대화 기록");
    expect(text()).toContain("github.com");
    await click(button("7곳 가리기") ?? document.querySelector(".vault-new-btn"));
    expect(document.querySelector(".storage-confirm")?.textContent).toContain("고른 시크릿 2개의 값 7곳을 •••로 바꿔요.");
    await click(button("취소"));
    expect(daemon.mask).not.toHaveBeenCalled();

    await click(document.querySelector('input[aria-label="github.com 비밀번호 가리기"]'));
    expect(text()).toContain("시크릿 2개 중 1개를 골랐어요.");
    await click(document.querySelector(".vault-new-btn"));
    await click(document.querySelector(".storage-confirm .danger"));
    expect(daemon.mask).toHaveBeenCalledWith(7, ["all/API_KEY"], expect.any(Function));
    expect(text()).toContain("설정을 닫아도 끝까지 해요.");
    expect(button("취소")).toBeUndefined();

    await say({ type: "sweep_done", masked_files: 2, masked: 5, report_only: 0, skipped: 0, cancelled: false, missed: [{ chat: "b1", path: "transcripts/b1.jsonl", file: 1 }] });
    expect(text()).toContain("5곳을 가렸어요.");
    expect(text()).toContain("고르지 않은 시크릿 1개는 2곳에 그대로 있어요.");
    expect(text()).toContain("대화 1개는 가리지 못했어요. 잠시 후 다시 찾아 주세요.");
    expect(button("다시 찾기")).toBeDefined();
  });

  it("tells two secrets of one name apart by who keeps them", async () => {
    await mount(<SecretScan secrets={secrets} accounts={[]} agents={agents} groups={[]} />);
    await search([
      hit("API_KEY", "transcripts/b1.jsonl", 1),
      { ...hit("API_KEY", "transcripts/b1.jsonl", 2), id: "bot/b1/API_KEY" },
    ]);
    const lines = [...document.querySelectorAll(".scan-item .vault-row-main > span")].map((el) => el.textContent);
    expect(lines).toEqual(["모든 봇 · 구현", "봇 · 구현"]);
  });

  it("turns the mask button off when nothing is picked", async () => {
    await mount();
    await search([hit("API_KEY", "transcripts/b1.jsonl", 4)]);
    await click(document.querySelector('input[aria-label="API_KEY 가리기"]'));
    expect(document.querySelector<HTMLButtonElement>(".vault-new-btn")?.disabled).toBe(true);
  });

  it("only points at team notes, other AIs' files and uploads", async () => {
    await mount();
    await search(
      [
        hit("API_KEY", "team-memory/acme.md", 1, "server"),
        hit("API_KEY", "uploads/note.txt", 2, "report"),
        hit("API_KEY", "/home/u/.claude/projects/shop/1.jsonl", 3, "ai"),
      ],
      found(),
      [{ type: "sweep_ai", cli: "claude", status: "files", root: "/home/u/.claude", scanned: 1, hits: 3, skipped: 0 }],
    );
    expect(text()).not.toContain("가릴 수 있는 곳");
    expect(text()).toContain("팀 메모 · acme");
    expect(text()).toContain("팀 메모에서 직접 고쳐 주세요.");
    expect(text()).toContain("Claude 대화 기록");
    // The team notes are edited in Crew, so they have no file to open.
    expect(document.querySelectorAll(".scan-reveal")).toHaveLength(2);
    await click(button("note.txt Finder에서 보기"));
    expect(daemon.open).toHaveBeenCalledWith(7, fileOf("uploads/note.txt"));

    daemon.open.mockRejectedValueOnce(new Error("find them first"));
    await click(button("note.txt Finder에서 보기"));
    expect(text()).toContain("파일을 열지 못했어요. 다시 찾아 주세요.");
  });

  it("keeps two files apart whose masked paths read the same", async () => {
    await mount();
    const one = hit("API_KEY", "uploads/•••.txt", 1, "report");
    await search([one, { ...one, file: one.file + 1 }]);
    expect(document.querySelectorAll(".scan-reveal")).toHaveLength(2);
  });

  it("names a file beside the chats as another Crew file", async () => {
    await mount();
    await search([
      hit("API_KEY", "transcripts/b1.jsonl.bak", 1, "report"),
      hit("API_KEY", "transcripts/old/b1.jsonl", 1, "report"),
      // The chat itself, with a value left in a place a mask does not rewrite.
      hit("API_KEY", "transcripts/b1.jsonl", 1, "mask"),
      hit("API_KEY", "transcripts/b1.jsonl", 1, "report"),
    ]);
    // The second block: the first is what can be masked.
    const places = document.querySelectorAll(".scan-block")[1];
    const titles = [...places.querySelectorAll(".scan-hit .vault-row-main > b")].map((el) => el.textContent);
    expect(titles).toEqual(["Crew의 다른 파일 · b1.jsonl.bak", "Crew의 다른 파일 · b1.jsonl", "구현 · 대화 기록"]);
  });

  it("does not call a cancelled search a mask", async () => {
    await mount();
    await click(button("남은 값 찾기"));
    await say({ type: "sweep_done", masked_files: 0, masked: 0, report_only: 0, skipped: 0, cancelled: true });
    expect(text()).not.toContain("가렸어요");
    expect(button("남은 값 찾기")).toBeDefined();
  });

  it("cuts a long path in the middle and keeps the file's name", async () => {
    await mount();
    const long = "/home/u/.claude/projects/shop/서버-접속-정보-그리고-아주-긴-이름-최종.jsonl";
    await search([hit("API_KEY", long, 1, "ai")]);
    const path = document.querySelector(".scan-path");
    expect(path?.getAttribute("title")).toBe(long);
    expect(path?.textContent).toBe(long);
    expect(path?.querySelector(".scan-path-dir")?.textContent).toBe("/home/u/.claude/projects/shop");
    expect(path?.querySelector(".scan-path-end")?.textContent).toBe(long.slice(-10));
  });

  it("names the file explorer on Windows", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
    await mount();
    await search([hit("API_KEY", "/home/u/.codex/a.jsonl", 1, "ai")]);
    expect(text()).toContain("파일 탐색기에서 보기");
    vi.restoreAllMocks();
  });

  it("folds many places by what they are", async () => {
    await mount();
    const hits = Array.from({ length: 6 }, (_, i) => hit("API_KEY", `skills/s${i}/SKILL.md`, 1, "report"));
    await search(hits);
    expect(document.querySelectorAll(".scan-path")).toHaveLength(0);
    await click(document.querySelector("button.vault-row"));
    expect(document.querySelectorAll(".scan-path")).toHaveLength(6);
  });

  it("says what could not be read when nothing was found", async () => {
    await mount();
    await click(button("남은 값 찾기"));
    await say(
      progress("find", 1240),
      found({ skipped: 3, unread: [{ path: "transcripts/b1.jsonl", why: "busy", file: 1 }] }),
    );
    expect(text()).toContain("읽은 파일에는 남은 값이 없어요.");
    expect(text()).toContain("파일 1,240개 중 1,237개를 확인했어요.");
    expect(text()).toContain("읽지 못한 파일 3개");
    expect(text()).toContain("다른 프로그램이 쓰고 있어요.");
    // The count is bigger than the list: say how many are named.
    expect(text()).toContain("아래에는 1개만 보여요.");
  });

  it("only mentions, in one line, what was not searched on purpose", async () => {
    await mount();
    await click(button("남은 값 찾기"));
    await say(progress("find", 1300), found({ left_out: 1200 }));
    expect(text()).toContain("남은 값이 없어요.");
    // What was left unopened is not counted as checked.
    expect(text()).toContain("파일 100개를 확인했어요.");
    expect(text()).toContain("그림처럼 글이 아닌 파일과 링크 1,200개는 찾지 않았어요.");
    expect(text()).not.toContain("읽지 못한");
    expect(text()).not.toContain("읽은 파일에는");

    // An older daemon sends no such count.
    await click(button("다시 찾기"));
    await say(progress("find", 10), found());
    expect(document.querySelector(".scan-left")).toBeNull();
  });

  it("asks for a new search when the saved secrets changed", async () => {
    await mount();
    await search([hit("API_KEY", "transcripts/b1.jsonl", 4)]);
    await click(document.querySelector(".vault-new-btn"));
    await click(document.querySelector(".storage-confirm .danger"));
    await act(async () => fail(new Error("the saved secrets changed; find them again")));
    expect(text()).toContain("저장된 시크릿이 바뀌었어요. 다시 찾아 주세요.");
    expect(button("남은 값 찾기")).toBeDefined();
  });

  it("says so when a search ends without a result", async () => {
    await mount();
    await click(button("남은 값 찾기"));
    await act(async () => end());
    expect(text()).toContain("찾지 못했어요: the sweep stopped");
  });

  it("closing Settings stops a search and leaves a mask running", async () => {
    await mount();
    await click(button("남은 값 찾기"));
    await act(async () => closeScan());
    expect(daemon.cancel).toHaveBeenCalledTimes(1);

    await search([hit("API_KEY", "transcripts/b1.jsonl", 4)]);
    await click(document.querySelector(".vault-new-btn"));
    await click(document.querySelector(".storage-confirm .danger"));
    await act(async () => closeScan());
    expect(daemon.cancel).toHaveBeenCalledTimes(1);
    await say({ type: "sweep_done", masked_files: 1, masked: 3, report_only: 0, skipped: 2, left_out: 4, cancelled: false });
    expect(text()).toContain("3곳을 가렸어요.");
    expect(text()).toContain("파일 2개는 바꾸지 못했어요.");
    expect(document.querySelector(".scan-left")).toBeNull();
    // Seen once, the next close forgets it.
    await act(async () => closeScan());
    expect(text()).not.toContain("가렸어요.");
  });

  it("is off until a secret is saved, and counts in English", async () => {
    locale = "en";
    await mount(<SecretScan secrets={[]} accounts={[]} agents={[]} groups={[]} />);
    expect(button("Find leftover values")?.disabled).toBe(true);
    expect(text()).toContain("Save a secret first");
  });

  it("agrees the verb with one secret left out, in English", async () => {
    locale = "en";
    await mount();
    await click(button("Find leftover values"));
    await say(
      { type: "sweep_hits", hits: [hit("API_KEY", "transcripts/b1.jsonl", 1), hit("GITHUB_PW", "shared.md", 1)] },
      found(),
    );
    await click(document.querySelector('input[aria-label="Mask github.com password"]'));
    await click(document.querySelector(".vault-new-btn"));
    await click(document.querySelector(".storage-confirm .danger"));
    await say({ type: "sweep_done", masked_files: 1, masked: 1, report_only: 0, skipped: 0, cancelled: false });
    expect(text()).toContain("Masked 1 place.");
    expect(text()).toContain("1 secret you left out remains in 1 place.");
  });

  it("is not on a phone", async () => {
    window.__CREW_WEB__ = true;
    await mount(<SecretSettings agents={agents} groups={[]} />);
    expect(text()).not.toContain("파일에 남은 시크릿 값");
  });
});
