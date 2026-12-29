/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
// The model list is not under test: a button that picks one stands in.
vi.mock("./ModelPicker", () => ({
  ModelPicker: ({ onModel }: { onModel: (m: string) => void }) => (
    <button type="button" className="pick-model" onClick={() => onModel("opus")}>
      model
    </button>
  ),
}));

import { InfoPane } from "./InfoPane";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const saves: { name: string; model: string }[] = [];

const agent = (name: string): AgentInfo =>
  ({ id: "dev", name, status: "idle", cmd: ["claude"], headless: true, cwd: "", routines: [], model: "sonnet" }) as unknown as AgentInfo;

function mount(a: AgentInfo) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  render(a);
}
function render(a: AgentInfo) {
  act(() =>
    root!.render(
      <InfoPane
        open
        agent={a}
        onReset={() => {}}
        onRemove={() => {}}
        onArchive={() => {}}
        onSetFace={async () => {}}
        onSave={async (f) => {
          saves.push({ name: f.name, model: f.model });
        }}
        onSetCli={async () => true}
      />,
    ),
  );
}

const field = () => host!.querySelector<HTMLInputElement>("#info-name")!;
function type(value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  act(() => {
    set.call(field(), value);
    field().dispatchEvent(new Event("input", { bubbles: true }));
  });
}
function key(k: string) {
  act(() => {
    field().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  });
}
function blur() {
  act(() => {
    field().dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  saves.length = 0;
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  vi.useRealTimers();
});

describe("the bot's name in its info panel", () => {
  it("sends nothing while it is typed, however slowly, and once on Enter", () => {
    mount(agent("디자이너"));
    for (const draft of ["디", "디자", "디자이", "디자이너2"]) {
      type(draft);
      act(() => {
        vi.advanceTimersByTime(1000);
      });
    }
    expect(saves).toEqual([]);
    key("Enter");
    expect(saves).toEqual([{ name: "디자이너2", model: "sonnet" }]);
  });

  it("saves once on leaving the field", () => {
    mount(agent("디자이너"));
    type("새 이름");
    blur();
    expect(saves.map((s) => s.name)).toEqual(["새 이름"]);
  });

  it("drops the draft on Esc, and an empty or unchanged name is not sent", () => {
    mount(agent("디자이너"));
    type("반쯤");
    key("Escape");
    expect(field().value).toBe("디자이너");
    type("   ");
    blur();
    expect(field().value).toBe("디자이너");
    type("디자이너");
    key("Enter");
    expect(saves).toEqual([]);
  });

  it("keeps a half-typed name out of a model saved meanwhile", () => {
    mount(agent("디자이너"));
    type("디자");
    act(() => host!.querySelector<HTMLButtonElement>(".pick-model")!.click());
    expect(saves).toEqual([{ name: "디자이너", model: "opus" }]);
  });
});
