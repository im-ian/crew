/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, PermsView } from "../types";

const { calls, state } = vi.hoisted(() => ({
  calls: [] as unknown[][],
  state: { view: null as unknown, fail: "", hold: null as Promise<void> | null },
}));

vi.mock("../api", () => ({
  api: {
    getPerms: async (bot: string) => {
      calls.push(["get", bot]);
      return state.view;
    },
    setPerms: async (bot: string, change: Record<string, unknown>) => {
      calls.push(["set", bot, change]);
      if (state.hold) await state.hold;
      if (state.fail) throw new Error(state.fail);
      const v = state.view as PermsView;
      const next = {
        ...v,
        preset: (change.preset as PermsView["preset"]) ?? v.preset,
        archive_on_remove: (change.archiveOnRemove as boolean | undefined) ?? v.archive_on_remove,
        idle_min: (change.idleMin as number | undefined) ?? v.idle_min,
      };
      state.view = next;
      return next;
    },
  },
}));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

import { PermsPane } from "./PermsPane";
import { paneTabsClass } from "./AgentPane";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const lead = { id: "lead", name: "설계자" } as AgentInfo;
const view = (over: Partial<PermsView> = {}): PermsView => ({
  preset: "with_subs",
  saved: false,
  lead: true,
  sub: false,
  archive_on_remove: true,
  idle_min: 30,
  ...over,
});

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<PermsPane open agent={lead} />);
  });
}

const presets = () => [...host!.querySelectorAll<HTMLButtonElement>(".preset")];
const picked = () => presets().filter((p) => p.getAttribute("aria-checked") === "true").map((p) => p.querySelector(".p-name")!.textContent);

beforeEach(() => {
  calls.length = 0;
  state.view = view();
  state.fail = "";
  state.hold = null;
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  document.documentElement.classList.remove("is-web");
});

describe("the Permissions tab", () => {
  it("offers the two picks only, each with one line, the lead's marked", async () => {
    await mount();
    expect(calls).toEqual([["get", "lead"]]);
    expect(presets().map((p) => p.querySelector(".p-name")!.textContent)).toEqual(["혼자 일하기", "서브 봇과 함께 일하기"]);
    expect(presets().map((p) => p.querySelector(".p-desc")!.textContent)).toEqual([
      "다른 봇을 만들거나 고치거나 지우지 못해요.",
      "서브 봇은 만들 때마다 카드로 묻고, 만든 서브 봇은 바로 고치고 지워요.",
    ]);
    expect(presets().map((p) => p.querySelector(".p-tag")!.textContent)).toEqual(["일반 봇 기본", "대표 봇 기본"]);
    expect(host!.textContent).not.toContain("모든 봇");
    expect(picked()).toEqual(["서브 봇과 함께 일하기"]);
    expect(presets()[1].classList.contains("on")).toBe(true);
    expect(host!.querySelector(".perms-mismatch")).toBeNull();
    // The clean-up: keeping on, 30 minutes.
    expect(host!.querySelector<HTMLInputElement>(".perms-switch-row .switch")!.checked).toBe(true);
    expect(host!.querySelector<HTMLSelectElement>(".perms-idle select")!.value).toBe("30");
    expect([...host!.querySelectorAll(".perms-idle option")].map((o) => o.textContent)).toEqual(["10분", "30분", "1시간", "2시간"]);
  });

  it("saves a pick at once and shows what was saved", async () => {
    await mount();
    await act(async () => presets()[0].click());
    expect(calls[1]).toEqual(["set", "lead", { preset: "alone" }]);
    expect(picked()).toEqual(["혼자 일하기"]);
    // The one already picked saves nothing.
    await act(async () => presets()[0].click());
    expect(calls).toHaveLength(2);
  });

  it("picks nothing and says so when the saved rights are neither", async () => {
    state.view = view({ preset: null, saved: true });
    await mount();
    expect(picked()).toEqual([]);
    expect(host!.querySelector(".perms-mismatch")?.textContent).toBe("지금 설정이 두 프리셋과 달라요. 하나를 골라 맞춰 주세요.");
    await act(async () => presets()[1].click());
    expect(calls[1]).toEqual(["set", "lead", { preset: "with_subs" }]);
    expect(host!.querySelector(".perms-mismatch")).toBeNull();
  });

  it("says in a whole sentence when a save fails, and keeps the pick it had", async () => {
    await mount();
    state.fail = "daemon is not running";
    await act(async () => presets()[0].click());
    expect(host!.querySelector(".apply-note.is-error")?.textContent).toBe(
      "권한을 저장하지 못했어요. 다시 해 주세요. (daemon is not running)",
    );
    expect(picked()).toEqual(["서브 봇과 함께 일하기"]);
  });

  it("changes the keeping and the rest on their own", async () => {
    state.view = view({ idle_min: 45 });
    await mount();
    // A rest saved some other way is still listed.
    expect([...host!.querySelectorAll(".perms-idle option")].map((o) => o.textContent)).toEqual(["10분", "30분", "45분", "1시간", "2시간"]);
    const sw = host!.querySelector<HTMLInputElement>(".perms-switch-row .switch")!;
    expect(sw.getAttribute("role")).toBe("switch");
    await act(async () => sw.click());
    expect(calls[1]).toEqual(["set", "lead", { archiveOnRemove: false }]);
    const sel = host!.querySelector<HTMLSelectElement>(".perms-idle select")!;
    await act(async () => {
      sel.value = "60";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(calls[2]).toEqual(["set", "lead", { idleMin: 60 }]);
  });

  it("lets a sub bot pick nothing and has no clean-up for it", async () => {
    state.view = view({ preset: "alone", sub: true, lead: false });
    await mount();
    expect(presets().every((p) => p.disabled)).toBe(true);
    expect(host!.querySelector(".perms-sub-note")).not.toBeNull();
    expect(host!.querySelector(".perms-switch-row")).toBeNull();
    expect(host!.querySelector(".perms-mismatch")).toBeNull();
  });

  it("has no clean-up for one that works alone, as it makes no sub bots", async () => {
    state.view = view({ preset: "alone", lead: false });
    await mount();
    expect(host!.querySelector(".perms-switch-row")).toBeNull();
    expect(host!.querySelector(".perms-idle")).toBeNull();
    await act(async () => presets()[1].click());
    expect(host!.querySelector(".perms-switch-row")).not.toBeNull();
  });

  it("can be used again when another bot is shown before a save comes back", async () => {
    await mount();
    let let_go = () => {};
    state.hold = new Promise<void>((done) => (let_go = done));
    await act(async () => presets()[0].click());
    expect(presets().every((p) => p.disabled)).toBe(true);
    const dev = { id: "dev", name: "개발자" } as AgentInfo;
    await act(async () => root?.render(<PermsPane open agent={dev} />));
    await act(async () => let_go());
    expect(calls[calls.length - 1]).toEqual(["get", "dev"]);
    expect(presets().some((p) => p.disabled)).toBe(false);
  });

  it("says so when the rights cannot be read", async () => {
    state.view = Promise.reject(new Error("no daemon"));
    await mount();
    expect(host!.querySelector(".apply-note.is-error")?.textContent).toBe(
      "권한을 불러오지 못했어요. 탭을 다시 열어 주세요. (no daemon)",
    );
  });

  it("works the same on the phone", async () => {
    document.documentElement.classList.add("is-web");
    await mount();
    await act(async () => presets()[0].click());
    expect(calls[1]).toEqual(["set", "lead", { preset: "alone" }]);
    expect(picked()).toEqual(["혼자 일하기"]);
  });
});

describe("the bot info sheet's tabs", () => {
  it("take five columns only with five tabs", () => {
    expect(paneTabsClass(5)).toBe("pane-tabs five");
    expect(paneTabsClass(4)).toBe("pane-tabs");
  });
});
