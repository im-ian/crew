/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { ForwardCard, ForwardedTo, ForwardTrail } from "./ForwardCard";

const sent = vi.hoisted(() => ({ items: [] as { id: string; to: string; row: string; ts: number }[] }));
vi.mock("../api", () => ({ api: { forwards: () => Promise.resolve(sent.items) } }));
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

const agents = [
  { id: "pm", name: "PM", status: "idle" },
  { id: "lead", name: "설계자", status: "idle" },
] as AgentInfo[];
let root: Root;
let host: HTMLDivElement;
const went: string[][] = [];

async function show(chat: string, children: ReactNode) {
  const go = (a: string, b: string) => went.push([a, b]);
  await act(async () =>
    root.render(
      <ForwardTrail chat={chat} agents={agents} onOpenOrigin={go} onOpenSent={go}>
        {children}
      </ForwardTrail>,
    ),
  );
}
const press = (selector: string) => act(() => host.querySelector<HTMLButtonElement>(selector)!.click());

beforeEach(() => {
  went.length = 0;
  sent.items = [];
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

describe("forwarded messages", () => {
  it("draws the file apart from the words and goes to the original", async () => {
    const text = "빌드가 깨졌어요.\n\n[log.csv](/tmp/log.csv)";
    await show("lead", <ForwardCard forward={{ id: "r1", chat: "pm", from: "pm", ts: 1_767_000_000_000, text }} />);
    expect(host.querySelector(".forward-card-head")!.textContent).toContain("PM의 메시지");
    expect(host.querySelector(".forward-card-words")!.textContent).not.toContain("log.csv");
    expect(host.querySelector(".forward-card-attached")!.textContent).toContain("log.csv");
    press("button.forward-card-head");
    expect(went).toEqual([["pm", "r1"]]);
  });

  it("says under the original where it went, once for each bot, with its newest line", async () => {
    sent.items = [
      { id: "r1", to: "lead", row: "a", ts: 1 },
      { id: "r1", to: "lead", row: "b", ts: 2 },
      { id: "other", to: "lead", row: "c", ts: 3 },
    ];
    await show("pm", <ForwardedTo id="r1" />);
    expect(host.querySelectorAll(".forwarded-to")).toHaveLength(1);
    expect(host.textContent).toBe("설계자에게 전달했어요.");
    press(".forwarded-to");
    expect(went).toEqual([["lead", "b"]]);
  });
});
