// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { forwardsOf } from "../forward";
import { LocaleProvider } from "../LocaleContext";
import { waitingEdit } from "../queuePick";
import { wrapReplies } from "../reply";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

class Quiet {
  observe() {}
  unobserve() {}
  disconnect() {}
}

const say = (id: string, from: string, text: string, more: object = {}) =>
  ({ id, from, role: from === "user" ? "user" : "assistant", text, ts: 1_000, ...more });

let chats: Record<string, unknown[]> = {};
let sent: { to: string; text: string }[] = [];
let status: Record<string, string> = {};
let edited: string[] = [];
let root: Root | undefined;
let host: HTMLDivElement | undefined;

beforeEach(() => {
  chats = { pm: [say("p1", "pm", "알림을 켜는 사람이 줄었어요.")], arch: [], dev: [] };
  sent = [];
  status = {};
  edited = [];
  localStorage.clear();
  localStorage.setItem("crew.locale", "ko");
  localStorage.setItem("crew.last-chat", "pm");
  window.matchMedia = (() => ({
    matches: false,
    media: "",
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
  for (const name of ["ResizeObserver", "IntersectionObserver"]) {
    if (!(name in globalThis)) (globalThis as Record<string, unknown>)[name] = Quiet;
  }
  Element.prototype.scrollIntoView = () => {};
  // happy-dom rejects a canceled animation as an error nobody takes.
  vi.spyOn(Element.prototype, "animate").mockReturnValue({ cancel() {}, finished: Promise.resolve() } as unknown as Animation);
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, string>;
      switch (cmd) {
        case "daemon_ping":
          return 1;
        case "list_agents":
          return [["pm", "PM"], ["arch", "설계자"], ["dev", "개발자"]].map(([id, name]) => ({
            id, name, status: status[id] ?? "idle", cmd: ["claude"], headless: true, cwd: "/tmp", routines: [], last_ts: 1, preview: "",
          }));
        case "get_messages":
          return chats[a.agent] ?? [];
        case "get_messages_page":
          return { messages: chats[a.agent] ?? [], start: 0, total: (chats[a.agent] ?? []).length };
        case "resolve_file":
          return { path: a.path, state: "exists" };
        case "path_kinds":
          return (a.paths as unknown as string[]).map(() => "file");
        case "get_read_marks":
          return {};
        case "list_groups":
        case "list_archived_groups":
        case "plan_usage":
        case "remote_list":
        case "bookmarks":
        case "forwards":
          return [];
        case "get_notify_prefs":
          return { enabled: false, leadOnly: false };
        case "send_message":
          sent.push({ to: a.to ?? a.agent, text: a.text });
          return null;
        case "save_upload":
          return "/tmp/note.txt";
        case "edit_queued":
          edited.push(a.text);
          return null;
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
const press = async (el: Element) => {
  await act(async () => (el as HTMLElement).click());
  await settle();
};

async function start() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<LocaleProvider><App /></LocaleProvider>));
  await settle(200);
}

const box = () => $(".composer-input");
const type = async (words: string) => {
  await act(async () => {
    box().textContent = words;
    box().dispatchEvent(new InputEvent("input", { bubbles: true }));
  });
};
const send = async () => press($(".composer button[type=submit]"));
const chips = () => all(".composer .forward-draft");
const row = (name: string) => all(".quick-switch-row").find((r) => r.querySelector(".quick-switch-name")!.textContent === name)!;
const openChat = async (name: string) =>
  press(all(".rail-row").find((e) => e.textContent!.includes(name))!);
const forwardTo = async (name: string) => {
  await press($('[data-msg-id="p1"] .forward-btn'));
  await press(row(name));
};

describe("forwarding a message to another bot", () => {
  it("lists the other bots only, and Escape closes the list", async () => {
    await start();
    await press($('[data-msg-id="p1"] .forward-btn'));
    const names = all(".quick-switch-name").map((e) => e.textContent);
    expect(names).toContain("설계자");
    expect(names).not.toContain("PM");
    await act(async () => {
      $(".quick-switch-input").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    expect(all(".quick-switch")).toHaveLength(0);
  });

  it("puts a chip on that bot's draft, keeps what was typed, and sends it without words", async () => {
    await start();
    await forwardTo("설계자");
    expect(chips()).toHaveLength(1);
    expect(chips()[0].textContent).toContain("PM의 메시지");
    expect(chips()[0].textContent).toContain("알림을 켜는 사람이 줄었어요.");
    expect(($(".composer button[type=submit]") as HTMLButtonElement).disabled).toBe(false);
    await send();
    expect(sent).toHaveLength(1);
    expect(sent[0].text).toContain("[crew forward:p1 chat:pm from:pm at:1000]");
    expect(sent[0].text).toContain("알림을 켜는 사람이 줄었어요.\n[/crew forward]");
    expect(chips()).toHaveLength(0);
  });

  it("keeps words already typed there, adds no message twice, and the chip can be taken off", async () => {
    chats.pm.push(say("p2", "pm", "원인은 아직 몰라요."));
    await start();
    await forwardTo("설계자");
    await type("이 이유가 뭘까?");
    await openChat("PM");
    expect(chips()).toHaveLength(0);
    await forwardTo("설계자");
    await openChat("PM");
    await press($('[data-msg-id="p2"] .forward-btn'));
    await press(row("설계자"));
    expect(box().textContent).toBe("이 이유가 뭘까?");
    expect(chips()).toHaveLength(2);
    await press(chips()[1].querySelector("button")!);
    expect(chips()).toHaveLength(1);
  }, 20_000);

  it("sends two forwarded messages one after the other", async () => {
    chats.pm.push(say("p2", "pm", "원인은 아직 몰라요."));
    await start();
    await forwardTo("설계자");
    await openChat("PM");
    await press($('[data-msg-id="p2"] .forward-btn'));
    await press(row("설계자"));
    await send();
    expect(sent).toHaveLength(1);
    expect(sent[0].text.match(/\[crew forward:p\d/g)).toEqual(["[crew forward:p1", "[crew forward:p2"]);
  }, 20_000);

  it("keeps the quote and the attachment already on that bot's draft", async () => {
    chats.arch = [say("a1", "arch", "시안을 볼게요.")];
    await start();
    await openChat("설계자");
    await press($('[data-msg-id="a1"] .reply-btn'));
    const paste = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(paste, "clipboardData", {
      value: { files: [new File(["x"], "note.txt", { type: "text/plain" })], getData: () => "" },
    });
    await act(async () => void box().dispatchEvent(paste));
    await settle();
    const draft = () => $(".composer").textContent!;
    expect(draft()).toContain("시안을 볼게요.");
    expect(draft()).toContain("TXTnote");
    await openChat("PM");
    await forwardTo("설계자");
    expect(chips()).toHaveLength(1);
    expect(draft()).toContain("시안을 볼게요.");
    expect(draft()).toContain("TXTnote");
    await openChat("PM");
    await openChat("설계자");
    expect(chips()).toHaveLength(1);
    await send();
    expect(sent[0].text).toContain("[crew forward:p1 ");
    expect(sent[0].text).toContain("[crew reply:a1 ");
    expect(sent[0].text).toContain("/tmp/note.txt");
  }, 20_000);

  it("offers no forwarding on a question card or a secret card", async () => {
    const card = (id: string, more: object) => say(id, "pm", "", more);
    chats.pm = [
      card("c1", {
        choice: {
          id: "ask-1",
          state: "pending",
          title: "다음 단계 고르기",
          questions: [{ question: "무엇을 할까요?", options: [{ id: "A", label: "머지" }] }],
        },
      }),
      card("s1", {
        secret: {
          id: "sec-1",
          fields: [{ name: "API_KEY", domains: ["api.example.com"] }],
          scope: "bot",
          storage: "memory",
          keychain: false,
          state: "saved",
        },
      }),
    ];
    await start();
    for (const id of ["c1", "s1"]) {
      const message = $(`[data-msg-id="${id}"]`);
      expect(message).toBeTruthy();
      expect(all(`[data-msg-id="${id}"] .forward-btn`)).toHaveLength(0);
      await act(async () => {
        const at = message.querySelector(".ask-card, .secret-card") ?? message;
        at.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
      });
      expect(document.querySelector(".bubble-menu")?.textContent ?? "").not.toContain("다른 봇에게 전달");
    }
  });

  it("has no button on the reply the bot is still writing", async () => {
    status = { pm: "working" };
    chats.pm = [say("p1", "pm", "첫 번째 답"), say("u1", "user", "더 알려 줘."), say("p3", "pm", "쓰는 중인 답")];
    await start();
    expect(all('[data-msg-id="p1"] .forward-btn').length).toBeGreaterThan(0);
    expect(all('[data-msg-id="p3"] .forward-btn')).toHaveLength(0);
  });

  it("edits a waiting forward that has no words of its own, and saves it", async () => {
    const carried = { id: "p9", chat: "arch", from: "arch", ts: 5, text: "처음 글" };
    const wire = wrapReplies("", [], [carried]);
    status = { pm: "working" };
    chats.pm = [say("q1", "user", wire, { queued: true })];
    await start();
    await press(all('[data-msg-id="q1"] button').find((b) => b.textContent === "수정")!);
    expect(chips()).toHaveLength(1);
    expect(box().textContent).toBe("");
    expect(($(".composer button[type=submit]") as HTMLButtonElement).disabled).toBe(false);
    await send();
    expect(edited).toEqual([wire]);
    expect(chips()).toHaveLength(0);
  });

  const rightClick = async (el: Element) => {
    await act(async () => {
      el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
    });
    await settle();
  };
  const menu = () => all(".file-menu .ctx button");

  it("forwards a message of pictures only from the picture's right click menu", async () => {
    chats.pm = [say("p1", "pm", "![차트](/tmp/chart.png)\n![표](/tmp/table.png)")];
    await start();
    await rightClick($(".media-row img"));
    await press(menu().find((b) => b.textContent === "다른 봇에게 전달")!);
    await press(row("설계자"));
    expect(chips()).toHaveLength(1);
    await send();
    expect(sent[0].text).toContain("![차트](/tmp/chart.png)\n![표](/tmp/table.png)\n[/crew forward]");
  });

  it("leaves it out of the same file's menu in the preview, outside the chat", async () => {
    chats.pm = [say("p1", "pm", "![차트](/tmp/chart.png)")];
    await start();
    await press($(".media-row img"));
    await rightClick($(".img-preview-cell img"));
    expect(menu().map((b) => b.textContent)).toContain("경로 복사");
    expect(menu().map((b) => b.textContent)).not.toContain("다른 봇에게 전달");
  });

  it("leaves it out of the menu of a picture in the reply being written", async () => {
    status = { pm: "working" };
    chats.pm = [say("u1", "user", "차트 그려 줘."), say("p1", "pm", "![차트](/tmp/chart.png)")];
    await start();
    await rightClick($(".media-row img"));
    expect(menu().map((b) => b.textContent)).toContain("답장");
    expect(menu().map((b) => b.textContent)).not.toContain("다른 봇에게 전달");
  });

  it("forwards a forwarded message as where it first came from", () => {
    const carried = { id: "p1", chat: "pm", from: "pm", ts: 5, text: "처음 글" };
    const mine = say("u9", "user", wrapReplies("덧붙인 말", [], [carried])) as never;
    expect(forwardsOf(mine, "arch")).toEqual([carried, { id: "u9", chat: "arch", from: "user", ts: 1000, text: "덧붙인 말" }]);
    const bare = say("u8", "user", wrapReplies("", [], [carried])) as never;
    expect(forwardsOf(bare, "arch")).toEqual([carried]);
  });

  it("keeps what a waiting message forwards while it is edited", () => {
    const carried = { id: "p1", chat: "pm", from: "pm", ts: 5, text: "처음 글" };
    const edit = waitingEdit(wrapReplies("덧붙인 말", [], [carried]), [], ((key: string) => key) as never);
    expect(edit.body).toBe("덧붙인 말");
    expect(edit.forwards).toEqual([carried]);
  });
});
