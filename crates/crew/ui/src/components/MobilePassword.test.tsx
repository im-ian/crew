/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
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

const calls = vi.hoisted(() => ({ password: [] as [string | null, boolean, boolean][], status: null as unknown }));
vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  return {
    ...real,
    api: {
      ...real.api,
      mobileStatus: vi.fn(async () => calls.status),
      // Like the daemon: a password sets it and turns it on; none turns the saved one on or off.
      mobilePassword: vi.fn(async (password: string | null, on: boolean, drop: boolean) => {
        calls.password.push([password, on, drop]);
        const s = calls.status as MobileStatus;
        const saved = password !== null || !!s.passwordSaved;
        calls.status = { ...s, password: saved && on, passwordSaved: saved, devices: drop ? [] : s.devices };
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

const toggle = () => host!.querySelector<HTMLInputElement>("#mobile-password-on")!;
const form = () => host!.querySelector(".mobile-password-form");
const submit = () => host!.querySelector<HTMLButtonElement>(".mobile-password-form button[type=submit]")!;
const button = (label: string) => [...host!.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);

describe("Settings › Mobile access › connection password", () => {
  beforeEach(() => {
    calls.password = [];
    calls.status = status();
  });

  it("puts access, security and devices in boxes, with switches for access and https", async () => {
    await mount(<MobileSettings active />);
    const titles = [...host!.querySelectorAll(".set-group-title")].map((h) => h.textContent);
    expect(titles).toEqual(["접속", "보안", "기기"]);
    for (const id of ["#mobile-access-on", "#mobile-https-on", "#mobile-password-on"]) {
      const sw = host!.querySelector<HTMLInputElement>(id)!;
      expect(sw.getAttribute("role")).toBe("switch");
      // At the end of its row's head line, beside the name.
      expect(sw.parentElement?.matches(".set-head > .set-ctl")).toBe(true);
    }
    expect(host!.querySelector(".mobile-settings .seg")).toBeNull();
  });

  it("is a switch; on with none set asks for one twice, and can disconnect every phone", async () => {
    await mount(<MobileSettings active />);
    expect(host!.textContent).toContain("연결 비밀번호");
    expect(toggle().getAttribute("role")).toBe("switch");
    expect(toggle().checked).toBe(false);
    expect(form()).toBeNull();
    act(() => toggle().click());
    expect(toggle().checked).toBe(true);
    const [first, again] = host!.querySelectorAll<HTMLInputElement>(".mobile-password-form input[type=password]");
    type(first, "12345");
    expect(host!.textContent).toContain("6자 이상");
    expect(submit().disabled).toBe(true);
    type(first, "open sesame");
    type(again, "open sesamE");
    expect(host!.textContent).toContain("두 비밀번호가 달라요");
    expect(submit().disabled).toBe(true);
    type(again, "open sesame");
    expect(host!.textContent).toContain("연결된 기기 1개 모두 끊기");
    act(() => host!.querySelector<HTMLInputElement>(".mobile-password-drop input")!.click());
    await act(async () => submit().click());
    expect(calls.password).toEqual([["open sesame", true, true]]);
    expect(form()).toBeNull();
    expect(toggle().checked).toBe(true);
    expect(button("비밀번호 바꾸기")).toBeTruthy();
  });

  it("cancelling the first password leaves the switch off", async () => {
    await mount(<MobileSettings active />);
    act(() => toggle().click());
    expect(form()).not.toBeNull();
    act(() => button("취소")!.click());
    expect(form()).toBeNull();
    expect(toggle().checked).toBe(false);
    // Turning the switch back off is a cancel too, and tells the daemon nothing.
    act(() => toggle().click());
    act(() => toggle().click());
    expect(toggle().checked).toBe(false);
    expect(calls.password).toEqual([]);
  });

  it("off keeps the password: changing it shows only when on, and on again uses the saved one", async () => {
    calls.status = status({ password: true, passwordSaved: true });
    await mount(<MobileSettings active />);
    act(() => button("비밀번호 바꾸기")!.click());
    const [first, again] = host!.querySelectorAll<HTMLInputElement>(".mobile-password-form input[type=password]");
    type(first, "battery staple");
    type(again, "battery staple");
    await act(async () => submit().click());
    expect(calls.password).toEqual([["battery staple", true, false]]);

    await act(async () => toggle().click());
    expect(calls.password[calls.password.length - 1]).toEqual([null, false, false]);
    expect(toggle().checked).toBe(false);
    expect(button("비밀번호 바꾸기")).toBeUndefined();
    expect(host!.textContent).toContain("정해 둔 비밀번호를 그대로 써요");

    // On again with phones connected: no password asked, only whether they go.
    act(() => toggle().click());
    expect(host!.querySelectorAll(".mobile-password-form input[type=password]").length).toBe(0);
    expect(host!.textContent).toContain("연결된 기기 1개 모두 끊기");
    await act(async () => submit().click());
    expect(calls.password[calls.password.length - 1]).toEqual([null, true, false]);
    expect(toggle().checked).toBe(true);
  });

  it("on again with no phone connected turns on at once", async () => {
    calls.status = status({ password: false, passwordSaved: true, devices: [] });
    await mount(<MobileSettings active />);
    await act(async () => toggle().click());
    expect(calls.password).toEqual([[null, true, false]]);
    expect(form()).toBeNull();
    expect(toggle().checked).toBe(true);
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

describe("Settings › Mobile access › connected devices", () => {
  it("puts each name over its time in one shrinking block, so a long name never runs under the time", async () => {
    const long = "대호의 아주 아주 긴 이름을 가진 iPad Pro 12.9형 (6세대) Safari";
    calls.status = status({ devices: [{ id: "d1", name: long, created: 1, lastSeen: 1 } as MobileStatus["devices"][number]] });
    await mount(<MobileSettings active />);
    const row = host!.querySelector(".mobile-devices li")!;
    const who = row.querySelector(":scope > .mobile-device-who")!;
    expect(who.querySelector(".mobile-device-name")!.textContent).toBe(long);
    expect(who.querySelector(".mobile-device-name")!.getAttribute("title")).toBe(long);
    expect(who.querySelector("small")).not.toBeNull();
    // Three columns: the name block, the notification switch, Disconnect.
    expect(row.children.length).toBe(3);
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");
    expect(css).toMatch(/\.mobile-devices li \{[^}]*grid-template-columns: minmax\(0, 1fr\) auto auto;/);
    expect(css).toMatch(/\.mobile-device-name \{[^}]*text-overflow: ellipsis;[^}]*white-space: nowrap;/);
    expect(css).toMatch(/\.mobile-device-who \{[^}]*min-width: 0;/);
  });
});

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
