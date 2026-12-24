/**
 * @vitest-environment happy-dom
 */
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { splitReplies, type ReplyTarget } from "../reply";
import type { AgentInfo } from "../types";
import { Composer, type ComposerHandle } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let handle = createRef<ComposerHandle>();
const sent: string[] = [];
const edited: string[] = [];
let takes = true;

const bots = ["a", "b"].map((id) => ({ id, name: id, status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo);

function show(selected: string) {
  act(() =>
    root!.render(
      <Composer
        ref={handle}
        agents={bots}
        selected={selected}
        selectedKind="agent"
        placeholder="메시지"
        onSend={async (raw) => {
          sent.push(raw);
          return takes;
        }}
        onEdit={async (_id, raw) => {
          edited.push(raw);
          return "saved";
        }}
      />,
    ),
  );
}

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  handle = createRef<ComposerHandle>();
  sent.length = 0;
  edited.length = 0;
  takes = true;
  show("a");
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const msg = (n: number): ReplyTarget => ({ id: `${n}-1`, from: "b", who: "비", text: `말 ${n}` });
const box = () => document.querySelector<HTMLElement>(".composer-input")!;
const quotes = () => [...document.querySelectorAll(".reply-draft .reply-quote-text")].map((el) => el.textContent);
const full = () => document.querySelector('[role="alert"]')?.textContent ?? "";

async function reply(...targets: ReplyTarget[]) {
  await act(async () => {
    for (const target of targets) handle.current!.replyTo(target);
  });
}

function type(text: string) {
  act(() => {
    box().textContent = text;
    box().dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function key(name: string) {
  await act(async () => {
    box().dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));
  });
}

describe("several quotes in the composer", () => {
  it("adds each pick after the last, one whole message once", async () => {
    await reply(msg(1), msg(2), msg(1), { ...msg(1), partial: true, text: "말" });
    expect(quotes()).toEqual(["말 1", "말 2", "말"]);
  });

  it("stops at five and says why", async () => {
    await reply(msg(1), msg(2), msg(3), msg(4), msg(5));
    expect(full()).toBe("");
    await reply(msg(6));
    expect(quotes()).toHaveLength(5);
    expect(full()).toContain("5개까지");
    await key("Escape");
    expect(full()).toBe("");
    // Filled again without asking for a sixth: nothing to say.
    await reply(msg(5));
    expect(quotes()).toHaveLength(5);
    expect(full()).toBe("");
  });

  it("takes one off with its own close, and the last with Escape", async () => {
    await reply(msg(1), msg(2), msg(3));
    act(() => document.querySelectorAll<HTMLButtonElement>(".reply-draft .reply-bar-close")[0].click());
    expect(quotes()).toEqual(["말 2", "말 3"]);
    await key("Escape");
    expect(quotes()).toEqual(["말 2"]);
    await key("Escape");
    expect(quotes()).toEqual([]);
  });

  it("adds the explain line once, and none for a quote it could not take", async () => {
    const explain = async (target: ReplyTarget) => {
      await act(async () => {
        handle.current!.replyTo(target);
        handle.current!.appendText("이 부분을 쉽게 설명해 줘.");
      });
    };
    await explain(msg(1));
    await explain(msg(2));
    expect(box().textContent).toBe("이 부분을 쉽게 설명해 줘.");
    await reply(msg(3), msg(4), msg(5));
    type("");
    await explain(msg(6));
    expect(box().textContent).toBe("");
  });

  it("sends them all, and puts them back when the send is refused", async () => {
    takes = false;
    await reply(msg(1), msg(2));
    type("네");
    await key("Enter");
    expect(splitReplies(sent[0]).replies.map((r) => r.snippet)).toEqual(["말 1", "말 2"]);
    expect(splitReplies(sent[0]).body).toBe("네");
    expect(quotes()).toEqual(["말 1", "말 2"]);
    takes = true;
    await key("Enter");
    expect(sent[1]).toBe(sent[0]);
    expect(quotes()).toEqual([]);
  });

  it("keeps each chat's quotes while another is open", async () => {
    await reply(msg(1), msg(2));
    show("b");
    expect(quotes()).toEqual([]);
    await reply(msg(3));
    show("a");
    expect(quotes()).toEqual(["말 1", "말 2"]);
    show("b");
    expect(quotes()).toEqual(["말 3"]);
  });

  it("edits a waiting line with its quotes, then gives back the draft's", async () => {
    await reply(msg(1));
    await act(async () => handle.current!.edit("w1", "고친 말", [msg(2), msg(3)]));
    expect(quotes()).toEqual(["말 2", "말 3"]);
    await reply(msg(4));
    await key("Enter");
    expect(splitReplies(edited[0]).replies.map((r) => r.snippet)).toEqual(["말 2", "말 3", "말 4"]);
    expect(quotes()).toEqual(["말 1"]);
  });
});
