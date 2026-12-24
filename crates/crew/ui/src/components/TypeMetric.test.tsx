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
        preview="가나다"
        previewStyle={{ fontSize: "15px" }}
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
          preview="가나다"
          previewStyle={{}}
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
        preview="가나다"
        previewStyle={{}}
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

  it("returns to the default and shows the sample with this setting", () => {
    const onCommit = vi.fn();
    mount(
      <TypeMetric
        id="lead"
        label="줄 간격"
        value={1.8}
        spec={LEADING}
        unit="×"
        preview={"첫째 줄\n둘째 줄"}
        previewStyle={{ lineHeight: 1.8 }}
        onCommit={onCommit}
      />,
    );
    const sample = host?.querySelector(".type-metric-preview") as HTMLElement;
    expect(sample.textContent).toContain("첫째 줄");
    expect(sample.style.lineHeight).toBe("1.8");
    act(() => button("기본으로").click());
    expect(onCommit).toHaveBeenCalledWith(1.5);
  });

  it("goes back to the PC setting instead of the default, only once changed here", () => {
    const onCommit = vi.fn();
    const onFollow = vi.fn();
    const at = (following: boolean) => (
      <TypeMetric
        id="track"
        label="자간"
        value={0.04}
        spec={TRACKING}
        unit="em"
        preview="가나다"
        previewStyle={{}}
        follow={{ following, onFollow }}
        onCommit={onCommit}
      />
    );
    mount(at(true));
    expect(button("PC 설정 따르기").disabled).toBe(true);
    act(() => root?.render(at(false)));
    act(() => button("PC 설정 따르기").click());
    expect(onFollow).toHaveBeenCalled();
    expect(onCommit).not.toHaveBeenCalled();
  });
});
