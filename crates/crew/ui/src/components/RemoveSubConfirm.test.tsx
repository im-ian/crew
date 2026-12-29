/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { ConfirmDialog } from "./ConfirmDialog";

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

function removing(removingSub: { kept: boolean | null } | null) {
  mount(<ConfirmDialog open kind="remove" removingSub={removingSub} onCancel={vi.fn()} onConfirm={vi.fn()} />);
  return {
    title: document.querySelector("h3, h2")?.textContent,
    body: document.querySelector(".modal p, [role=dialog] p")?.textContent ?? document.querySelector("p")?.textContent,
  };
}

describe("the window's confirm for removing a bot", () => {
  it("says a sub bot's chat is kept when its maker keeps them", () => {
    const { title, body } = removing({ kept: true });
    expect(title).toBe("서브 봇을 지울까요?");
    expect(body).toBe("이 서브 봇을 지워요. 30일 동안 보관하고, 그동안 다시 꺼낼 수 있어요.");
    expect(document.querySelector(".confirm-over")?.parentElement).toBe(document.body);
    expect(document.body.textContent).not.toContain("대화가 삭제됩니다");
  });

  it("says the chat goes when its maker keeps none", () => {
    const { body } = removing({ kept: false });
    expect(body).toBe("이 서브 봇과 대화·기억이 함께 지워져요. 만든 봇이 서브 봇의 대화를 보관하지 않게 정해 두었어요.");
  });

  it("says only what is sure while the maker's setting is not known yet", () => {
    const { body } = removing({ kept: null });
    expect(body).toBe("이 서브 봇을 지워요.");
  });

  it("still warns when the sub bot represents this PC on a router", () => {
    mount(
      <ConfirmDialog open kind="remove" removingSub={{ kept: true }} represents={["office"]} onCancel={vi.fn()} onConfirm={vi.fn()} />,
    );
    expect(document.querySelector(".confirm-note")?.textContent).toBe(
      "office 라우터의 대표 봇이라, 라우터의 이름도 바로 풀리고 팀원이 보낸 일은 실패로 돌아가요.",
    );
  });

  it("is as before for any other bot", () => {
    const { title, body } = removing(null);
    expect(title).toBe("봇을 삭제할까요?");
    expect(body).toBe("이 봇과 대화가 삭제돼요.");
  });

  it("means the same as the daemon's words, in English too", () => {
    expect(translate("en", "confirm.removeSub.body")).toBe("The sub bot is removed.");
    expect(translate("en", "confirm.removeSub.bodyKept")).toBe(
      "The sub bot is removed. It is kept for 30 days, and you can bring it back during that time.",
    );
    expect(translate("en", "confirm.removeSub.bodyGone")).toContain("with its chat and memory");
  });
});
