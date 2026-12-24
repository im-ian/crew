/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { FONT_PX, LEADING, TRACKING } from "../fontSize";
import { TypeMetric } from "./TypeMetric";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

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
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

function field(): HTMLInputElement {
  const input = host?.querySelector("input");
  if (!input) throw new Error("no input");
  return input;
}

function typeInto(input: HTMLInputElement, value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  set?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function button(name: string): HTMLButtonElement {
  const found = [...(host?.querySelectorAll("button") ?? [])].find((b) => b.getAttribute("aria-label") === name || b.textContent === name);
  if (!found) throw new Error(`no button ${name}`);
  return found;
}

describe("TypeMetric", () => {
  it("steps by half a pixel and stops at the ends", () => {
    const onCommit = vi.fn();
    mount(
      <TypeMetric
        id="size"
        label="글자 크기"
        value={15}
        spec={FONT_PX}
        unit="px"
        onCommit={onCommit}
      />,
    );
    expect(field().value).toBe("15");
    act(() => button("글자 크기 키우기").click());
    expect(onCommit).toHaveBeenCalledWith(15.5);
    act(() => {
      root?.render(
        <TypeMetric
          id="size"
          label="글자 크기"
          value={24}
          spec={FONT_PX}
          unit="px"
          onCommit={onCommit}
        />,
      );
    });
    expect(button("글자 크기 키우기").disabled).toBe(true);
  });

  it("snaps a draft past the range and drops one that is not a number", () => {
    const onCommit = vi.fn();
    mount(
      <TypeMetric
        id="track"
        label="자간"
        value={0}
        spec={TRACKING}
        unit="em"
        onCommit={onCommit}
      />,
    );
    const input = field();
    act(() => {
      input.focus();
      typeInto(input, "0.2");
      input.blur();
    });
    expect(onCommit).toHaveBeenCalledWith(0.1);

    onCommit.mockClear();
    const again = field();
    act(() => {
      again.focus();
      typeInto(again, "abc");
      again.blur();
    });
    expect(onCommit).not.toHaveBeenCalled();
    expect(field().value).toBe("0");
  });

  it("offers the way back to the default only once the value is not it", () => {
    const onCommit = vi.fn();
    const at = (value: number, resettable: boolean) => (
      <TypeMetric
        id="lead"
        label="줄 간격"
        value={value}
        spec={LEADING}
        unit="배"
        resettable={resettable}
        onCommit={onCommit}
      />
    );
    const reset = () => host?.querySelector<HTMLButtonElement>('[aria-label="기본값으로 되돌리기"]');
    mount(at(1.5, true));
    expect(reset()).toBeNull();
    act(() => root?.render(at(1.8, false)));
    expect(reset()).toBeNull();
    act(() => root?.render(at(1.8, true)));
    expect(reset()?.title).toBe("기본값으로 되돌리기");
    act(() => reset()?.click());
    expect(onCommit).toHaveBeenCalledWith(1.5);
  });

  it("steps with the arrow keys", () => {
    const onCommit = vi.fn();
    mount(<TypeMetric id="track" label="자간" value={0} spec={TRACKING} unit="em" onCommit={onCommit} />);
    act(() => void field().dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true })));
    expect(onCommit).toHaveBeenCalledWith(0.01);
  });
});
