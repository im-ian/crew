/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;

let root: Root;
let host: HTMLDivElement;
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const bot = { id: "a", name: "개발자", cli: "claude", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
const reply = (text: string): ChatMessage => ({ id: "r1", role: "assistant", from: "a", ts: 3, text });
const PIC = "![a](https://example.com/a.png)";
const PIC2 = "![b](https://example.com/b.png)";

function draw(message: ChatMessage, streaming = false) {
  if (!host?.isConnected) {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  }
  act(() =>
    root.render(
      <ChatThread
        messages={[message]}
        agents={[bot]}
        selected="a"
        selectedKind="agent"
        currentAgent={bot}
        streaming={streaming}
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
        onAnswerChoice={() => {}}
        onApprove={() => {}}
      />,
    ),
  );
}

/** What the reply draws, top to bottom. */
function drawn(): string[] {
  return [...host.querySelectorAll('[data-msg-id="r1"] .channel-msg > :is(.media-row, .bubble-stack)')].map((block) =>
    block.classList.contains("media-row")
      ? `그림 ${block.querySelectorAll("img").length}`
      : [...block.querySelectorAll(".bubble")]
          .map((bubble) => {
            const corner = /stack-(\w+)/.exec(bubble.className)?.[1];
            return bubble.textContent!.trim() + (corner ? ` (${corner})` : "");
          })
          .join(" / "),
  );
}

describe("pictures in a bot's reply", () => {
  it("stand where the reply put them", () => {
    draw(reply(`첫째\n\n둘째\n\n${PIC}\n\n${PIC2}\n\n셋째`));
    expect(drawn()).toEqual(["첫째 (first) / 둘째 (last)", "그림 2", "셋째"]);
  });

  it("go above the words when they open the reply, with the quote above them", () => {
    draw(reply(`[crew reply:u1 from:user]\n물음\n\n${PIC}\n\n설명`));
    expect(drawn()).toEqual(["그림 1", "설명"]);
    const quote = host.querySelector('[data-msg-id="r1"] .reply-quotes')!;
    expect(quote.classList.contains("is-alone")).toBe(true);
    expect(quote.nextElementSibling?.classList.contains("media-row")).toBe(true);
  });

  it("put the rating on the last words, not on a picture", () => {
    draw(reply(`설명\n\n${PIC}`));
    expect(drawn()).toEqual(["설명", "그림 1"]);
    expect(host.querySelectorAll(".bubble-stack .msg-actions")).toHaveLength(1);
  });

  it("stay the same element while the reply goes on under them", () => {
    draw(reply(`첫째\n\n${PIC}`), true);
    const picture = host.querySelector(".msg-media img");
    expect(picture).not.toBeNull();
    expect(drawn()).toEqual(["첫째", "그림 1", ""]);
    draw(reply(`첫째\n\n${PIC}\n\n둘째`), true);
    draw(reply(`첫째\n\n${PIC}\n\n둘째\n\n${PIC2}`), true);
    expect(host.querySelector(".msg-media img")).toBe(picture);
    expect(drawn()).toEqual(["첫째", "그림 1", "둘째", "그림 1", ""]);
  });
});
