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
  it("says which id signed in, in one line with nothing to open", () => {
    const el = line({ kind: "login_ok", names: [], site: "github.com", user: "jtf-ian", keychain: false, at: 0 });
    expect(el?.textContent).toBe("github.com·jtf-ian으로 로그인됨");
    expect(host?.querySelector("details")).toBeNull();
  });
  it("opens a failed sign-in to why, in a short line, the site's words in the tooltip", () => {
    const el = line({
      kind: "login_failed", names: [], site: "github.com", user: "jtf-ian", keychain: false, at: 0,
      reason: "wrong_credentials", reason_text: "Incorrect username or password.",
    });
    expect(el?.classList.contains("is-fail")).toBe(true);
    expect(el?.textContent).toBe("github.com·jtf-ian으로 로그인 실패");
    const why = host?.querySelector(".secret-reason");
    expect(why?.textContent).toBe("아이디 또는 비밀번호가 맞지 않아요.");
    expect(why?.getAttribute("title")).toBe("Incorrect username or password.");
  });
  it("opens a use to each run: where, 성공 · 실패 · 진행 중, the command with names for values", () => {
    line({
      kind: "used", names: ["API_KEY"], keychain: false, at: 0,
      uses: [
        { at: 0, how: "curl", target: "curl GET https://api.example.com/v1/me", command: 'curl -H "Authorization: Bearer {{API_KEY}}" https://api.example.com/v1/me', state: "ok", note: "HTTP 200", masked: 1 },
        { at: 0, how: "curl", target: "curl POST https://api.example.com/v1/deploy", state: "failed", note: "HTTP 401", masked: 0 },
        { at: 0, how: "git", target: "git push github.com", state: "running", masked: 0 },
      ],
    });
    const badges = [...(host?.querySelectorAll(".secret-use-badge") ?? [])];
    expect(badges.map((b) => b.textContent)).toEqual(["성공", "실패", "진행 중"]);
    expect(badges[0]?.getAttribute("title")).toBe("HTTP 200 · 출력에서 1곳 가림");
    expect(host?.querySelector(".cmd-pill")?.textContent).toBe("API_KEY");
    expect(host?.textContent).not.toContain("{{");
  });
});
