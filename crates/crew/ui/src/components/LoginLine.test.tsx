/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { LoginLine, screenParts } from "./LoginLine";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const calls: { cmd: string; args: unknown }[] = [];
let screen = { cli: "claude", text: "", state: "running" };
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    return cmd === "login_screen" ? screen : null;
  }),
  convertFileSrc: (path: string) => path,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
  calls.length = 0;
});

describe("LoginLine", () => {
  it("offers the login while the CLI is signed out, and not once it is back", () => {
    mount(<LoginLine agent="bot-1" text="Claude 로그인이 필요해요." done={false} id="r1" />);
    expect(document.querySelector(".login-line")?.textContent).toContain("Claude 로그인이 필요해요.");
    expect(document.querySelector(".login-line-go")?.textContent).toBe("로그인");
    act(() => root?.unmount());
    mount(<LoginLine agent="bot-1" text="Claude에 다시 로그인했어요." done id="r1" />);
    expect(document.querySelector(".login-line-go")).toBeNull();
    expect(document.querySelector(".login-line.is-done")).not.toBeNull();
  });

  it("runs the login and types into it", async () => {
    screen = { cli: "claude", text: "Open https://claude.ai/oauth?x=1 to sign in\nPaste code here:", state: "running" };
    mount(<LoginLine agent="bot-1" text="Claude 로그인이 필요해요." done={false} id="r1" />);
    await act(async () => {
      (document.querySelector(".login-line-go") as HTMLButtonElement).click();
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(calls.some((c) => c.cmd === "login_start")).toBe(true);
    expect(document.querySelector(".login-screen a")?.textContent).toBe("https://claude.ai/oauth?x=1");
    const input = document.querySelector(".login-type input") as HTMLInputElement;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => {
      setter.call(input, "abc");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      (document.querySelector(".login-type") as HTMLFormElement).requestSubmit();
    });
    expect(calls).toContainEqual({ cmd: "login_input", args: { agent: "bot-1", data: "abc\r" } });
  });
});

describe("screenParts", () => {
  it("makes the links pressable and keeps the rest as it is", () => {
    expect(screenParts("go to https://a.b/c now")).toEqual([
      { text: "go to ", url: false },
      { text: "https://a.b/c", url: true },
      { text: " now", url: false },
    ]);
    expect(screenParts("")).toEqual([]);
  });
});
