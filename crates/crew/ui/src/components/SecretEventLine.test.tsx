/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { SecretEvent } from "../types";
import { SecretEventLine } from "./SecretEventLine";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});
function line(event: SecretEvent) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(<SecretEventLine event={event} />));
  return host.querySelector(".secret-event");
}

describe("SecretEventLine", () => {
  it("names an account by its site, never by the names the bot uses", () => {
    const el = line({ kind: "saved", names: ["GITHUB_ID", "GITHUB_PW"], site: "github.com", keychain: true, at: 0 });
    expect(el?.textContent).toBe("github.com·저장됨");
    expect(el?.getAttribute("title")).toBe("키체인에도 저장");
  });
  it("names tokens by their names, with where and what was masked in the tooltip", () => {
    const el = line({ kind: "used", names: ["API_KEY"], keychain: false, at: 0, detail: "curl api.example.com", masked: 1 });
    expect(el?.textContent).toBe("API_KEY·사용됨");
    expect(el?.getAttribute("title")).toBe("curl api.example.com · 출력에서 1곳 가림");
  });
  it("marks a failed sign-in", () => {
    const el = line({ kind: "login_failed", names: [], site: "github.com", keychain: false, at: 0 });
    expect(el?.classList.contains("is-fail")).toBe(true);
    expect(el?.textContent).toBe("github.com·로그인 실패");
  });
});
