/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { translate } from "../i18n";
import { LocaleProvider } from "../LocaleContext";
import type { AgentInfo } from "../types";
import { InfoPane } from "./InfoPane";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("../LocaleContext", async () => {
  const real = await vi.importActual<typeof import("../LocaleContext")>("../LocaleContext");
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { ...real, useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("./ModelPicker", () => ({
  ModelPicker: () => <button type="button">model</button>,
}));

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const saves: string[] = [];
let removed = 0;

const bot = (over: Partial<AgentInfo> = {}): AgentInfo =>
  ({
    id: "dev",
    name: "구현",
    status: "idle",
    cmd: ["claude"],
    headless: true,
    cwd: "/tmp/app",
    routines: [],
    model: "sonnet",
    ...over,
  }) as AgentInfo;

function mount(agent: AgentInfo) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => {
    root!.render(
      <InfoPane
        open
        agent={agent}
        onReset={() => {}}
        onRemove={() => {
          removed += 1;
        }}
        onSetFace={async () => {}}
        onSave={async (fields) => {
          saves.push(`${fields.name}|${fields.cwd}`);
        }}
        onSetCli={async () => true}
      />,
    );
  });
}

function setValue(el: HTMLInputElement, value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  act(() => {
    set.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const removeBtn = () =>
  [...host!.querySelectorAll<HTMLButtonElement>(".info-actions button")].slice(-1)[0]!;

/** The press that leaves a field: pointer down on delete, then the field blurs, then click. */
function pressRemove() {
  const btn = removeBtn();
  act(() => {
    btn.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true }));
  });
  act(() => {
    host!.querySelector("#info-name")!.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    host!.querySelector("#info-cwd")!.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
  });
  act(() => {
    btn.click();
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  saves.length = 0;
  removed = 0;
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  vi.useRealTimers();
});

describe("delete on the bot info sheet", () => {
  it("asks with the same words as the list menu, after clear-chat", () => {
    mount(bot());
    const labels = [...host!.querySelectorAll(".info-actions button")].map((b) => b.textContent);
    expect(labels).toEqual(["대화 지우기", "봇 삭제"]);
  });

  it("uses the sub bot's menu words", () => {
    mount(bot({ sub: { made_by: "lead" } }));
    expect(removeBtn().textContent).toBe("지금 지우기");
  });

  it("is absent for a bot that lives on another PC", () => {
    mount(bot({ remote: "acme" }));
    const labels = [...host!.querySelectorAll(".info-actions button")].map((b) => b.textContent);
    expect(labels).toEqual(["대화 지우기"]);
  });

  it("does not save a name or folder draft onto the bot the press is removing", () => {
    mount(bot());
    setValue(host!.querySelector("#info-name")!, "새 이름");
    setValue(host!.querySelector("#info-cwd")!, "/tmp/other");
    pressRemove();
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(removed).toBe(1);
    expect(saves).toEqual([]);
  });
});

describe("the info sheet's delete opens the existing confirm", () => {
  vi.setConfig({ testTimeout: 30_000 });

  class Quiet {
    observe() {}
    unobserve() {}
    disconnect() {}
  }

  let asked: [string, Record<string, unknown>][] = [];
  let agents: ReturnType<typeof person>[] = [];
  let rejectSave: ((err: Error) => void) | null = null;

  const person = (id: string, name: string, over: object = {}) => ({
    id,
    name,
    status: "idle",
    cmd: ["claude"],
    cwd: "/tmp",
    routines: [],
    last_ts: 1,
    preview: "",
    ...over,
  });

  beforeEach(() => {
    asked = [];
    rejectSave = null;
    agents = [person("impl", "구현"), person("kid", "조수", { sub: { made_by: "impl" } })];
    localStorage.clear();
    localStorage.setItem("crew.locale", "ko");
    localStorage.setItem("crew.last-chat", "impl");
    window.matchMedia = (() => ({
      matches: false,
      media: "",
      addEventListener() {},
      removeEventListener() {},
    })) as unknown as typeof window.matchMedia;
    for (const name of ["ResizeObserver", "IntersectionObserver"]) {
      if (!(name in globalThis)) (globalThis as Record<string, unknown>)[name] = Quiet;
    }
    mockWindows("main");
    mockIPC((cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>;
      asked.push([cmd, a]);
      switch (cmd) {
        case "daemon_ping":
          return 1;
        case "list_agents":
          return agents;
        case "list_groups":
          return [{ id: "g", name: "Crew", collapsed: false, items: ["agent:impl", "agent:kid"], lead: "impl" }];
        case "get_messages":
        case "get_messages_page":
          return cmd === "get_messages" ? [] : { messages: [], start: 0, total: 0 };
        case "get_read_marks":
          return {};
        case "list_archived_groups":
          return [];
        case "get_notify_prefs":
          return { enabled: false, leadOnly: false };
        case "plan_usage":
          return [];
        case "remote_list":
          return [];
        case "get_sub_cleanup":
          return { lead: true, sub: false, archive_on_remove: true, idle_min: 60 };
        case "set_agent":
          return new Promise<void>((_, reject) => {
            rejectSave = reject;
          });
        case "remove_agent":
          agents = agents.filter((one) => one.id !== a.id);
          return null;
        default:
          return null;
      }
    }, { shouldMockEvents: true });
  });

  afterEach(() => {
    act(() => root?.unmount());
    host?.remove();
    root = undefined;
    host = undefined;
    document.body.innerHTML = "";
  });

  const settle = async (ms = 80) => act(async () => new Promise((done) => setTimeout(done, ms)));

  async function openApp() {
    vi.useRealTimers();
    host = document.createElement("div");
    host.id = "root";
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root!.render(
        <LocaleProvider>
          <App />
        </LocaleProvider>,
      );
    });
    await settle();
  }

  async function openInfo() {
    await act(async () => {
      document.querySelector<HTMLButtonElement>(".who-btn")!.click();
    });
    await settle();
  }

  const removes = () => asked.filter(([cmd]) => cmd === "remove_agent");

  it("opens the confirm, cancels without deleting, and removes that bot once on confirm", async () => {
    await openApp();
    await openInfo();
    const del = [...document.querySelectorAll("button")].find((b) => b.textContent === "봇 삭제");
    expect(del).toBeTruthy();
    await act(async () => {
      del!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
      del!.click();
    });
    await settle();
    expect(document.body.textContent).toContain("봇을 삭제할까요?");
    const cancel = document.querySelector<HTMLButtonElement>(".confirm-over button.ghost")!;
    await act(async () => {
      cancel.click();
    });
    await settle();
    expect(removes()).toEqual([]);
    expect(document.querySelector(".confirm-over")).toBeNull();

    await openInfo();
    const again = [...document.querySelectorAll("button")].find((b) => b.textContent === "봇 삭제")!;
    await act(async () => {
      again.click();
    });
    await settle();
    const ok = document.querySelector<HTMLButtonElement>(".confirm-over button.danger")!;
    await act(async () => {
      ok.click();
    });
    await settle();
    expect(removes()).toEqual([["remove_agent", { id: "impl" }]]);
  });

  it("names a sub bot the way its confirm already does", async () => {
    localStorage.setItem("crew.last-chat", "kid");
    await openApp();
    await openInfo();
    const del = [...document.querySelectorAll("button")].find((b) => b.textContent === "지금 지우기");
    expect(del).toBeTruthy();
    await act(async () => {
      del!.click();
    });
    await settle();
    expect(document.body.textContent).toContain("서브 봇을 지울까요?");
    expect(removes()).toEqual([]);
  });

  it("does not toast when a save lands after the bot was removed", async () => {
    await openApp();
    await openInfo();
    const name = document.querySelector<HTMLInputElement>("#info-name")!;
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      set.call(name, "다른 이름");
      name.dispatchEvent(new Event("input", { bubbles: true }));
      name.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    });
    await settle();
    expect(rejectSave).toBeTruthy();
    const del = [...document.querySelectorAll("button")].find((b) => b.textContent === "봇 삭제")!;
    await act(async () => {
      del.click();
    });
    await settle();
    await act(async () => {
      document.querySelector<HTMLButtonElement>(".confirm-over button.danger")!.click();
    });
    await act(async () => {
      rejectSave!(new Error("없는 봇"));
    });
    await settle();
    expect(document.querySelector("[role=alert]")).toBeNull();
    expect(removes()).toEqual([["remove_agent", { id: "impl" }]]);
  });
});
