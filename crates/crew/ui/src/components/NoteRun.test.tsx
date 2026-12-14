/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { translate, type Locale } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";

let locale: Locale = "ko";
vi.mock("../LocaleContext", () => {
  const t = (key: any, vars?: any) => translate(locale, key, vars);
  return { useLocale: () => ({ locale, t }), useT: () => t };
});
(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;

const bot = (id: string, name: string) => ({ id, name, cli: "claude", status: "idle" }) as unknown as AgentInfo;
const agents = [bot("me", "애니메이터"), bot("a", "설계자"), bot("b", "개발팀"), bot("c", "Grok")];
const note = (from: string, n: number) =>
  ({ id: "n" + n, role: "system", from, kind: "handoff", text: "보고", ts: 1000 + n }) as ChatMessage;

let root: Root;
let host: HTMLElement;
const onPeek = vi.fn();

async function show(...peers: string[]) {
  const messages = [{ id: "u", role: "user", from: "user", text: "안녕", ts: 900 } as ChatMessage, ...peers.map(note)];
  await act(async () =>
    root.render(
      <ChatThread messages={messages} agents={agents} selected="me" selectedKind="agent" currentAgent={agents[0]} stick={false} onStick={() => {}} onPeek={onPeek} />,
    ),
  );
}
function mount() {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
}
const chips = () => [...host.querySelectorAll<HTMLButtonElement>(".note-run-head")];
// The sentence as read: each word and name, with the gap CSS puts between names.
const sentence = () =>
  [...host.querySelectorAll(".note-run-item")]
    .map((item) => [...item.children].map((el) => (el.matches("button") ? el.querySelector(".who-name")!.textContent : el.textContent)))
    .map((parts) => parts.join("|"));

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  locale = "ko";
  onPeek.mockClear();
});

it("reads as a sentence that ends with the last name's particle", async () => {
  mount();
  await show("a", "a");
  expect(sentence()).toEqual(["설계자|와 대화했어요"]);
  await show("a", "b");
  expect(sentence()).toEqual(["설계자|,", "개발팀|과 대화했어요"]);
  await show("a", "b", "c");
  expect(sentence()).toEqual(["설계자|,", "개발팀|,", "Grok|과 대화했어요"]);
});

it("says it in English, with 'and' before the last name", async () => {
  locale = "en";
  mount();
  await show("a");
  expect(sentence()).toEqual(["Talked with|설계자"]);
  await show("a", "b");
  expect(sentence()).toEqual(["Talked with|설계자", "and|개발팀"]);
  await show("a", "b", "c");
  expect(sentence()).toEqual(["Talked with|설계자|,", "개발팀", "and|Grok"]);
});

it("keeps the count in the tooltip and opens that bot's side chat", async () => {
  mount();
  await show("a", "b", "a");
  const [first] = chips();
  expect(first.title).toBe("설계자 · 메시지 2개");
  expect(first.getAttribute("aria-label")).toBe("설계자, 메시지 2개");
  act(() => first.click());
  expect(onPeek).toHaveBeenCalledWith("a", ["n0", "n2"]);
});

it("keeps the first chip mounted when a second bot joins", async () => {
  mount();
  await show("a");
  const first = chips()[0];
  await show("a", "b");
  expect(chips()[0]).toBe(first);
});
