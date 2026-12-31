/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { LoginLine, lineParts } from "./LoginLine";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const calls: { cmd: string; args: unknown }[] = [];
let answer: () => Promise<boolean> = async () => false;
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    return cmd === "login_retry" ? answer() : Promise.resolve(null);
  }),
  convertFileSrc: (path: string) => path,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const LINE = "Claude 로그인이 필요해요. 터미널에서 `claude auth login`으로 로그인해 주세요.";
const copied = vi.fn(async (_text: string) => {});
let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  Object.defineProperty(navigator, "clipboard", { value: { writeText: copied }, configurable: true });
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
  calls.length = 0;
  copied.mockClear();
});

const go = () => document.querySelector<HTMLButtonElement>(".login-line-go");
const note = () => document.querySelector(".login-line-note")?.textContent;
const press = () => act(async () => go()!.click());

describe("LoginLine", () => {
  it("shows the command and one button, and opens no window", async () => {
    mount(<LoginLine agent="bot-1" text={LINE} done={false} id="r1" />);
    expect(document.querySelector(".login-line > span")?.textContent).toBe(LINE.replaceAll("`", ""));
    expect(go()?.textContent).toBe("로그인 후 다시 시도");
    expect(note()).toBe("");
    await press();
    expect(document.querySelector(".modal, [role=dialog]")).toBeNull();
  });

  it("copies the command on a press", async () => {
    mount(<LoginLine agent="bot-1" text={LINE} done={false} id="r1" />);
    await act(async () => document.querySelector<HTMLButtonElement>(".login-cmd")!.click());
    expect(copied).toHaveBeenCalledWith("claude auth login");
    expect(document.querySelector(".login-cmd")?.classList.contains("is-done")).toBe(true);
    expect(calls).toEqual([]);
  });

  it("is off while it looks, and says so when the CLI is still signed out", async () => {
    let tell = (_out: boolean) => {};
    answer = () => new Promise((r) => (tell = r));
    mount(<LoginLine agent="bot-1" text={LINE} done={false} id="r1" />);
    await press();
    expect(go()?.disabled).toBe(true);
    expect(note()).toBe("로그인을 확인하고 있어요.");
    await press();
    expect(calls).toEqual([{ cmd: "login_retry", args: { agent: "bot-1" } }]);
    await act(async () => tell(true));
    expect(go()?.disabled).toBe(false);
    expect(note()).toBe("아직 로그인되어 있지 않아요.");
    answer = async () => false;
    await press();
    expect(note()).toBe("");
  });

  it("stays pressable after an older daemon turns the request away", async () => {
    answer = () => Promise.reject("unknown variant `login_retry`");
    mount(<LoginLine agent="bot-1" text={LINE} done={false} id="r1" />);
    await press();
    expect(note()).toBe("로그인을 확인하지 못했어요. 잠시 뒤 다시 눌러 주세요.");
    expect(go()?.disabled).toBe(false);
  });

  it("has nothing to press once it is over, or in a side chat", () => {
    mount(<LoginLine agent="bot-1" text="Claude 로그인을 확인했어요." done id="r1" />);
    expect(go()).toBeNull();
    expect(document.querySelector(".login-line.is-done")).not.toBeNull();
    act(() => root?.unmount());
    mount(<LoginLine agent={null} text={LINE} done={false} id="r1" />);
    expect(go()).toBeNull();
  });
});

describe("lineParts", () => {
  it("takes the commands out of the words, and leaves an older line as it is", () => {
    expect(lineParts("Run `codex login` in a terminal.")).toEqual([
      { text: "Run ", command: false },
      { text: "codex login", command: true, tail: "" },
      { text: " in a terminal.", command: false },
    ]);
    expect(lineParts(LINE)[1]).toEqual({ text: "claude auth login", command: true, tail: "으로" });
    expect(lineParts("Claude 로그인이 필요해요.")).toEqual([{ text: "Claude 로그인이 필요해요.", command: false }]);
  });
});
