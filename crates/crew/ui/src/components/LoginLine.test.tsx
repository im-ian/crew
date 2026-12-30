/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { LoginLine, loginUrl, screenParts } from "./LoginLine";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const calls: { cmd: string; args: unknown }[] = [];
let starting: Promise<void> | null = null;
let screen: { cli: string; text: string; state: string; step?: string } = { cli: "claude", text: "", state: "running" };
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    if (cmd === "login_start") await starting;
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
  starting = null;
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

  async function openLogin(next: typeof screen) {
    screen = next;
    mount(<LoginLine agent="bot-1" text="Claude 로그인이 필요해요." done={false} id="r1" />);
    await act(async () => {
      (document.querySelector(".login-line-go") as HTMLButtonElement).click();
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
  }
  const button = (label: string) =>
    [...document.querySelectorAll<HTMLButtonElement>(".login-dialog button")].find((b) => b.textContent === label);

  it("is drawn outside the chat's line, which would center and shrink its text", async () => {
    await openLogin({ cli: "claude", text: "", state: "running" });
    expect(document.querySelector(".login-dialog")).not.toBeNull();
    expect(document.querySelector(".login-line .login-dialog")).toBeNull();
  });

  it("holds the screen's place and says it is loading until the CLI draws", async () => {
    await openLogin({ cli: "claude", text: "\n  \n", state: "running" });
    expect(document.querySelector(".login-screen.is-empty")?.textContent).toBe("로그인 화면을 불러오고 있어요.");
    expect(button("브라우저에서 로그인 열기")).toBeUndefined();
  });

  it("opens the sign-in page from the main button and keeps the keys", async () => {
    await openLogin({ cli: "claude", text: "visit: https://claude.ai/oauth/authorize?x=1", state: "running" });
    const open = button("브라우저에서 로그인 열기")!;
    expect(open.className).toContain("primary");
    await act(async () => open.click());
    expect(calls).toContainEqual({ cmd: "open_url", args: { url: "https://claude.ai/oauth/authorize?x=1" } });
    await act(async () => button("↓")!.click());
    expect(calls).toContainEqual({ cmd: "login_input", args: { agent: "bot-1", data: "\x1b[B" } });
  });

  it("offers another try after a failure, and Escape closes without cancelling", async () => {
    await openLogin({ cli: "claude", text: "expired", state: "failed" });
    expect(document.querySelector(".login-hint")?.textContent).toBe("로그인하지 못했어요. 다시 시도해 주세요.");
    calls.length = 0;
    await act(async () => button("다시 시도")!.click());
    expect(calls.some((c) => c.cmd === "login_start")).toBe(true);
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    expect(document.querySelector(".login-dialog")).toBeNull();
    expect(calls.some((c) => c.cmd === "login_cancel")).toBe(false);
  });
});

describe("cancelling before the login runs", () => {
  const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))));
  const press = (label: string) =>
    act(async () => {
      [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label)!.click();
    });
  const cancels = () => calls.filter((c) => c.cmd === "login_cancel").length;

  it("closes at once, and stops the login once it has started", async () => {
    let go = () => {};
    starting = new Promise((r) => (go = r));
    screen = { cli: "claude", text: "", state: "none" };
    mount(<LoginLine agent="bot-1" text="x" done={false} id="r1" />);
    await press("로그인");
    await press("취소");
    expect(document.querySelector(".login-dialog")).toBeNull();
    expect(cancels()).toBe(0);
    go();
    await flush();
    expect(cancels()).toBe(1);
  });

  it("leaves the login of a window opened since", async () => {
    let go = () => {};
    starting = new Promise((r) => (go = r));
    screen = { cli: "claude", text: "", state: "none" };
    mount(<LoginLine agent="bot-1" text="x" done={false} id="r1" />);
    await press("로그인");
    await press("취소");
    await press("로그인");
    go();
    await flush();
    expect(document.querySelector(".login-dialog")).not.toBeNull();
    expect(cancels()).toBe(0);
  });

  it("closes and cancels while it checks whether a login is needed", async () => {
    screen = { cli: "claude", text: "", state: "running", step: "checking" };
    mount(<LoginLine agent="bot-1" text="x" done={false} id="r1" />);
    await press("로그인");
    await flush();
    expect(document.querySelector(".login-screen.is-empty")?.textContent).toBe("로그인 화면을 불러오고 있어요.");
    await press("취소");
    expect(document.querySelector(".login-dialog")).toBeNull();
    expect(cancels()).toBe(1);
  });

  it.each([
    ["checking", "", true],
    ["starting", "", false],
    ["open", "https://claude.ai/oauth/authorize?x=1", false],
    ["finishing", "https://claude.ai/oauth/authorize?x=1", true],
    [undefined, "https://claude.ai/oauth/authorize?x=1", false],
  ])("at step %s, takes keys only when the CLI can", async (step, text, off) => {
    screen = { cli: "claude", text, state: "running", step };
    mount(<LoginLine agent="bot-1" text="x" done={false} id="r1" />);
    await press("로그인");
    await flush();
    const keys = [...document.querySelectorAll<HTMLInputElement | HTMLButtonElement>(".login-type input, .login-type button")];
    expect(keys.length).toBe(6);
    expect(keys.every((k) => k.disabled === off)).toBe(true);
    expect(!!document.querySelector(".login-open")).toBe(!!text && !off);
  });

  it("says a login that ran is done, not that it was not needed", async () => {
    screen = { cli: "claude", text: "Login successful.", state: "done" };
    mount(<LoginLine agent="bot-1" text="x" done={false} id="r1" />);
    await press("로그인");
    await flush();
    expect(document.querySelector(".login-hint")?.textContent).toBe("다시 로그인했어요.");
  });

  it("says so when the CLI was signed in already", async () => {
    screen = { cli: "claude", text: "", state: "done" };
    mount(<LoginLine agent="bot-1" text="x" done={false} id="r1" />);
    await press("로그인");
    await flush();
    expect(document.querySelector(".login-hint")?.textContent).toBe("이미 로그인되어 있어요.");
    expect(document.querySelector(".login-screen.is-empty")?.textContent).toBe("멈춘 메시지를 다시 보낼게요.");
  });
});

describe("loginUrl", () => {
  it("takes the sign-in page, not the CLI's own server or a help page", () => {
    const codex =
      "Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to:\n\nhttps://auth.openai.com/oauth/authorize?a=1";
    expect(loginUrl(codex)).toBe("https://auth.openai.com/oauth/authorize?a=1");
    expect(loginUrl("Open https://github.com/login/device.")).toBe("https://github.com/login/device");
    expect(loginUrl("Terms: https://example.com/terms")).toBeNull();
    expect(loginUrl("Loading")).toBeNull();
  });

  it.each([79, 98, 99, 100, 150, 400])("takes Claude's address at %i characters, with the prompt right under it", (n) => {
    const url = "https://claude.example/oauth/authorize?code=true&state=".padEnd(n, "a");
    expect(url.length).toBe(n);
    expect(loginUrl(`Opening browser to sign in…\n${url}\nPaste code here if prompted > `)).toBe(url);
  });

  it("does not offer an address the CLI broke over two lines", () => {
    const head = "https://example.com/oauth?".padEnd(100, "a");
    expect(loginUrl(`${head}\nbbbb`)).toBeNull();
    expect(loginUrl(`${head}\n&state=b (press c to copy)`)).toBeNull();
    expect(loginUrl(`${head}\n\nPaste code:`)).toBe(head);
    // The terminal's own wrapping comes back as one line.
    expect(loginUrl(`${head}bbbb\nPaste code:`)).toBe(`${head}bbbb`);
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
