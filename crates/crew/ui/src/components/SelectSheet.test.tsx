/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { Select } from "./Select";
import { Seg } from "./Seg";
import { SelectSheet } from "./SelectSheet";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function phone(on: boolean) {
  window.matchMedia = ((query: string) => ({
    matches: on,
    media: query,
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
}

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

const GROUPS = [
  { value: "", label: "없음" },
  { value: "g1", label: "Crew" },
  { value: "g2", label: "Notes" },
];

function click(el: Element | null) {
  act(() => {
    el?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
}

describe("Select", () => {
  it("is the browser's own menu on a computer", () => {
    phone(false);
    const onChange = vi.fn();
    mount(<Select value="g1" options={GROUPS} onChange={onChange} ariaLabel="그룹" />);
    const select = document.querySelector("select");
    expect(select?.value).toBe("g1");
    expect(select?.querySelectorAll("option")).toHaveLength(3);
    expect(document.querySelector(".select-trigger")).toBeNull();
    act(() => {
      if (select) select.value = "g2";
      select?.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(onChange).toHaveBeenCalledWith("g2");
  });

  it("is a button that opens the app's sheet on a phone, and picking a row sets it and shuts the sheet", () => {
    phone(true);
    const onChange = vi.fn();
    mount(<Select value="g1" options={GROUPS} onChange={onChange} ariaLabel="그룹" title="그룹 고르기" />);
    expect(document.querySelector("select")).toBeNull();
    const trigger = document.querySelector<HTMLButtonElement>("button.select-trigger");
    expect(trigger?.textContent).toBe("Crew");
    expect(document.querySelector(".modal")).toBeNull();

    click(trigger);
    const sheet = document.querySelector(".modal.open .dialog.select-sheet");
    expect(sheet).not.toBeNull();
    expect(sheet?.querySelector("h3")?.textContent).toBe("그룹 고르기");
    const rows = [...document.querySelectorAll<HTMLElement>(".select-row")];
    expect(rows.map((r) => r.textContent)).toEqual(["없음", "Crew", "Notes"]);
    // The current value carries the check; the sheet is drawn on the body, over the dialog.
    expect(rows.map((r) => r.getAttribute("aria-selected"))).toEqual(["false", "true", "false"]);
    expect(rows[1].querySelector("svg")).not.toBeNull();
    expect(rows[0].querySelector("svg")).toBeNull();
    expect(sheet?.closest(".modal")?.parentElement).toBe(document.body);

    click(rows[2]);
    expect(onChange).toHaveBeenCalledWith("g2");
    expect(document.querySelector(".modal")).toBeNull();
  });

  it("closes on its own X and on Escape, and Escape goes no further", () => {
    phone(true);
    const behind = vi.fn();
    window.addEventListener("keydown", behind);
    mount(<Select value="g1" options={GROUPS} onChange={() => {}} ariaLabel="그룹" />);
    click(document.querySelector(".select-trigger"));
    expect(document.querySelector(".modal.open")).not.toBeNull();
    click(document.querySelector(".modal .close-btn"));
    expect(document.querySelector(".modal")).toBeNull();

    click(document.querySelector(".select-trigger"));
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    expect(document.querySelector(".modal")).toBeNull();
    expect(behind).not.toHaveBeenCalled();
    window.removeEventListener("keydown", behind);
  });

  it("adds a search field past eight rows and filters by label and hint", () => {
    phone(true);
    const many = Array.from({ length: 12 }, (_, i) => ({
      value: `m${i}`,
      label: `Model ${i}`,
      hint: i === 7 ? "fast-id" : undefined,
    }));
    mount(<Select value="m0" options={many} onChange={() => {}} ariaLabel="모델" />);
    click(document.querySelector(".select-trigger"));
    const input = document.querySelector<HTMLInputElement>("input.select-search");
    expect(input).not.toBeNull();
    const type = (text: string) =>
      act(() => {
        const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
        set?.call(input, text);
        input?.dispatchEvent(new Event("input", { bubbles: true }));
      });
    type("fast");
    expect([...document.querySelectorAll(".select-row")].map((r) => r.textContent)).toEqual(["Model 7fast-id"]);
    type("zzz");
    expect(document.querySelectorAll(".select-row")).toHaveLength(0);
    expect(document.querySelector(".select-empty")?.textContent).toBe("맞는 항목이 없어요");
  });

  it("has no search field for a short list", () => {
    phone(true);
    mount(<Select value="g1" options={GROUPS} onChange={() => {}} ariaLabel="그룹" />);
    click(document.querySelector(".select-trigger"));
    expect(document.querySelector("input.select-search")).toBeNull();
  });
});

describe("SelectSheet with several picks", () => {
  it("toggles rows, checks every pick and stays open", () => {
    const changed: string[] = [];
    const closed = vi.fn();
    mount(
      <SelectSheet
        open
        multi
        title="지역"
        value=""
        picked={["b"]}
        options={[{ value: "a", label: "강남구" }, { value: "b", label: "서초구" }, { value: "c", label: "송파구" }]}
        onChange={(v) => changed.push(v)}
        onClose={closed}
      />,
    );
    const rows = [...document.querySelectorAll<HTMLButtonElement>(".select-row")];
    expect(rows.map((r) => r.getAttribute("aria-selected"))).toEqual(["false", "true", "false"]);
    act(() => rows[2].click());
    expect(changed).toEqual(["c"]);
    expect(closed).not.toHaveBeenCalled();
    expect(document.querySelector(".select-list")?.getAttribute("aria-multiselectable")).toBe("true");
    act(() => [...document.querySelectorAll<HTMLButtonElement>(".select-sheet .actions button")].find((b) => b.textContent === "완료")?.click());
    expect(closed).toHaveBeenCalled();
  });
});

describe("Seg on a phone", () => {
  const four = ["a", "b", "c", "d"].map((v) => ({ value: v, label: v.toUpperCase() }));

  it("keeps a switch of two or a short row of three as buttons", () => {
    phone(true);
    mount(<Seg value="a" options={four.slice(0, 3)} onChange={() => {}} />);
    expect(document.querySelectorAll(".seg button")).toHaveLength(3);
    expect(document.querySelector(".select-trigger")).toBeNull();
  });

  it("opens a sheet from four choices up, with the current one checked", () => {
    phone(true);
    const onChange = vi.fn();
    mount(<Seg value="b" options={four} onChange={onChange} title="모양" />);
    expect(document.querySelector(".seg")).toBeNull();
    const trigger = document.querySelector<HTMLButtonElement>("button.select-trigger");
    expect(trigger?.textContent).toBe("B");
    click(trigger);
    expect(document.querySelector(".dialog.select-sheet h3")?.textContent).toBe("모양");
    // Four rows need no search.
    expect(document.querySelector("input.select-search")).toBeNull();
    const rows = [...document.querySelectorAll<HTMLElement>(".select-row")];
    expect(rows.map((r) => r.getAttribute("aria-selected"))).toEqual(["false", "true", "false", "false"]);
    click(rows[3]);
    expect(onChange).toHaveBeenCalledWith("d");
  });

  it("can be told to stay a row of buttons, or to become a sheet at three", () => {
    phone(true);
    mount(<Seg value="a" options={four} onChange={() => {}} sheet={false} />);
    expect(document.querySelectorAll(".seg button")).toHaveLength(4);
    act(() => root?.render(<Seg value="a" options={four.slice(0, 3)} onChange={() => {}} sheet />));
    expect(document.querySelector(".select-trigger")).not.toBeNull();
  });

  it("is the row of buttons on a computer, whatever the count", () => {
    phone(false);
    mount(<Seg value="a" options={four} onChange={() => {}} />);
    expect(document.querySelectorAll(".seg button")).toHaveLength(4);
    expect(document.querySelector(".select-trigger")).toBeNull();
  });

  it("does not open a sheet for a choice it only shows", () => {
    phone(true);
    mount(<Seg value="a" options={four} onChange={() => {}} disabled />);
    expect(document.querySelector<HTMLButtonElement>(".select-trigger")?.disabled).toBe(true);
  });
});
