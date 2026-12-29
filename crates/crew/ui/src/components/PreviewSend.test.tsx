/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Steer } from "../deliveryPref";
import { translate } from "../i18n";
import { setPreviewSubject } from "../previewNote";
import { withReply } from "../reply";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";
import { MediaPreview } from "./MediaPreview";

vi.mock("../clipboard", () => ({
  writeClipboardImage: vi.fn(async () => {}),
  canWriteClipboardImage: () => true,
}));
vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const PATH = "/Users/me/a.png";
const NOTE = "여기 봐";
const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function device(phone: boolean) {
  window.matchMedia = ((q: string) => ({
    matches: q.includes("hover: none") || q.includes("max-width") ? phone : false,
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as never;
}

function mount(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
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
  setPreviewSubject(null);
});

function Chat({ onSend }: { onSend: (raw: string, steer: Steer) => Promise<boolean> }) {
  const [open, setOpen] = useState(true);
  return (
    <>
      <Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} />
      {open ? (
        <MediaPreview
          shots={[{ src: "/a.png", alt: "a.png", kind: "image", path: PATH }]}
          start={0}
          onClose={() => setOpen(false)}
        />
      ) : null}
    </>
  );
}

function typeNote() {
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  act(() => {
    box.textContent = NOTE;
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function send(phone: boolean) {
  if (phone) {
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    return;
  }
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  });
}

const quoted = withReply(NOTE, [], { ref: PATH }, false);

describe("a picture closes when its note is sent", () => {
  it.each([
    ["phone", true],
    ["desktop", false],
  ] as const)("closes on a %s after the note is taken, and the note still quotes the picture", async (_name, phone) => {
    device(phone);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    typeNote();
    expect(document.querySelector(".img-preview")).not.toBeNull();
    await send(phone);
    expect(onSend).toHaveBeenCalledWith(quoted, false);
    expect(document.querySelector(".img-preview")).toBeNull();
  });

  it.each([
    ["phone", true],
    ["desktop", false],
  ] as const)("stays open on a %s when the send is refused", async (_name, phone) => {
    device(phone);
    const onSend = vi.fn(async () => false);
    mount(<Chat onSend={onSend} />);
    typeNote();
    await send(phone);
    expect(onSend).toHaveBeenCalledWith(quoted, false);
    expect(document.querySelector(".img-preview")).not.toBeNull();
    expect(document.querySelector(".composer-input")?.textContent).toContain(NOTE);
  });

  it("stays open while the note is only typed, including a phone's return", async () => {
    device(true);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    typeNote();
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    await act(async () => {
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".img-preview")).not.toBeNull();
  });

  it("stays open on a desktop when the field only has text", () => {
    device(false);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    typeNote();
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".img-preview")).not.toBeNull();
  });
});
