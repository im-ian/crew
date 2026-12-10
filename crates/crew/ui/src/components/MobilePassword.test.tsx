/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { MobileStatus } from "../mobileAccess";

const lang = vi.hoisted(() => ({ locale: "ko" as "ko" | "en" }));
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate(lang.locale, key, vars);
  return { useLocale: () => ({ locale: lang.locale, t }), useT: () => t };
});

const calls = vi.hoisted(() => ({ password: [] as [string | null, boolean][], status: null as unknown }));
vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  return {
    ...real,
    api: {
      ...real.api,
      mobileStatus: vi.fn(async () => calls.status),
      mobilePassword: vi.fn(async (password: string | null, drop: boolean) => {
        calls.password.push([password, drop]);
        const s = calls.status as MobileStatus;
        calls.status = { ...s, password: password !== null, devices: drop ? [] : s.devices };
        return calls.status;
      }),
    },
  };
});

vi.mock("../splash", () => ({ splashDone: () => {} }));

import { MobileSettings } from "./MobileSettings";
import { PairGate } from "./PairGate";
import { setPairState } from "../web";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount(node: React.ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root?.render(node));
  await act(async () => {});
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  vi.unstubAllGlobals();
  lang.locale = "ko";
});

function type(el: HTMLInputElement, value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  act(() => {
    set.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const status = (over: Partial<MobileStatus> = {}): MobileStatus => ({
  enabled: true,
  port: 47823,
  urls: ["http://mac.tail.ts.net:47823"],
  tailnet: null,
  tailscale: true,
  devices: [{ id: "d1", name: "iPhone", created: 1, lastSeen: 1 } as MobileStatus["devices"][number]],
  ...over,
});

const segButton = (label: string) =>
  [...host!.querySelectorAll<HTMLElement>(".mobile-password-row button")].find((b) => b.textContent === label)!;

describe("Settings › Mobile access › connection password", () => {
  beforeEach(() => {
    calls.password = [];
    calls.status = status();
  });

  it("turns on through a form that checks the length and the second entry, and can disconnect every phone", async () => {
    await mount(<MobileSettings active />);
    expect(host!.textContent).toContain("연결 비밀번호");
    expect(host!.querySelector(".mobile-password-form")).toBeNull();
    act(() => segButton("켬").click());
    const [first, again] = host!.querySelectorAll<HTMLInputElement>(".mobile-password-form input[type=password]");
    const save = () => host!.querySelector<HTMLButtonElement>(".mobile-password-form button[type=submit]")!;
    type(first, "12345");
    expect(host!.textContent).toContain("6자 이상");
    expect(save().disabled).toBe(true);
    type(first, "open sesame");
    type(again, "open sesamE");
    expect(host!.textContent).toContain("두 비밀번호가 달라요");
    expect(save().disabled).toBe(true);
    type(again, "open sesame");
    expect(host!.textContent).toContain("연결된 기기 1개 모두 끊기");
    act(() => host!.querySelector<HTMLInputElement>(".mobile-password-drop input")!.click());
    await act(async () => save().click());
    expect(calls.password).toEqual([["open sesame", true]]);
    expect(host!.querySelector(".mobile-password-form")).toBeNull();
    expect(host!.textContent).toContain("비밀번호 바꾸기");
  });

  it("keeps the phones by default, changes the password, and turns off at once", async () => {
    calls.status = status({ password: true });
    await mount(<MobileSettings active />);
    const change = [...host!.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "비밀번호 바꾸기")!;
    act(() => change.click());
    const [first, again] = host!.querySelectorAll<HTMLInputElement>(".mobile-password-form input[type=password]");
    type(first, "battery staple");
    type(again, "battery staple");
    await act(async () => host!.querySelector<HTMLButtonElement>(".mobile-password-form button[type=submit]")!.click());
    expect(calls.password).toEqual([["battery staple", false]]);
    await act(async () => segButton("끔").click());
    expect(calls.password[calls.password.length - 1]).toEqual([null, false]);
    expect(host!.textContent).not.toContain("비밀번호 바꾸기");
  });
});

function answer(...replies: Array<{ status: number; body: unknown }>) {
  const sent: Record<string, unknown>[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (String(url) === "/api/pair") sent.push(JSON.parse(String(init?.body)));
      const r = String(url) === "/api/pair" ? replies.shift()! : { status: 401, body: {} };
      return new Response(JSON.stringify(r.body), { status: r.status, headers: { "content-type": "application/json" } });
    }),
  );
  return sent;
}

describe("the phone's connect screen with a password", () => {
  beforeEach(() => setPairState("unknown"));

  it.each(["ko", "en"] as const)("asks for the password after a QR code, keeps the code, and says how long to wait (%s)", async (locale) => {
    lang.locale = locale;
    window.history.replaceState(null, "", "/?pair=123456");
    const sent = answer(
      { status: 401, body: { password: "needed" } },
      { status: 401, body: { password: "wrong", retryAfter: 30 } },
      { status: 429, body: { password: "wait", retryAfter: 120 } },
      { status: 200, body: {} },
    );
    await mount(<PairGate>app</PairGate>);
    expect(window.location.search).toBe("");
    const t = (k: Parameters<typeof translate>[1], v?: Parameters<typeof translate>[2]) => translate(locale, k, v);
    expect(host!.textContent).toContain(t("pair.passwordNote"));
    const input = host!.querySelector<HTMLInputElement>("#pair-password")!;
    expect(input.type).toBe("password");
    const submit = () => act(async () => host!.querySelector<HTMLFormElement>(".pair-card")!.requestSubmit());
    type(input, "nope");
    await submit();
    expect(host!.textContent).toContain(t("pair.passwordWrongWait", { time: t("pair.seconds", { n: "30" }) }));
    await submit();
    expect(host!.textContent).toContain(t("pair.passwordWait", { time: t("pair.minutes", { n: "2" }) }));
    type(host!.querySelector<HTMLInputElement>("#pair-password")!, "open sesame");
    await submit();
    expect(sent.map((b) => [b.code, b.password])).toEqual([
      ["123456", undefined],
      ["123456", "nope"],
      ["123456", "nope"],
      ["123456", "open sesame"],
    ]);
    expect(host!.textContent).toBe("app");
  });
});
